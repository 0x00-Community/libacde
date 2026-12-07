use std::io::{BufRead, BufReader};
use std::num::NonZeroUsize;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

j8::runtime! {
    NapiCheck {}
}

const CHECK: &str = include_str!("check.js");
const DEADLINE: Duration = Duration::from_secs(60);
const NO_BUS: &str = "unix:path=/nonexistent/napi-check-bus";

struct Bus(Option<Child>);

impl Bus {
    fn private() -> Self {
        let spawned = Command::new("dbus-daemon").args(["--session", "--nofork", "--print-address=1"]).stdout(Stdio::piped()).spawn();
        let Ok(mut child) = spawned else { return Self::with_address(None, NO_BUS) };
        let mut address = String::new();
        let read = child.stdout.take().map(|out| BufReader::new(out).read_line(&mut address));
        match read {
            Some(Ok(n)) if n > 0 => Self::with_address(Some(child), address.trim()),
            _ => {
                _ = child.kill();
                Self::with_address(None, NO_BUS)
            }
        }
    }

    fn with_address(child: Option<Child>, address: &str) -> Self {
        unsafe { std::env::set_var("DBUS_SESSION_BUS_ADDRESS", address) };
        Self(child)
    }

    fn up(&self) -> bool {
        self.0.is_some()
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        if let Some(child) = self.0.as_mut() {
            _ = child.kill();
            _ = child.wait();
        }
    }
}

fn check() -> Value {
    let platform = NapiCheck::platform(j8::platform::DefaultPlatform::default());
    let text = j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
        let rt = NapiCheck::runtime(set, j8::executor::Executor::default()).expect("j8 runtime");
        let opened = rt.enter(|a| {
            let exports = acde::napi::open(a)?;
            a.set_named(a.context.global.into(), "acde_native", exports)
        });
        assert!(opened.is_ok(), "open: {}", rt.exception_text());
        assert!(rt.eval(CHECK, "check.js").is_ok(), "check.js: {}", rt.exception_text());
        let started = Instant::now();
        loop {
            let results = rt.eval("globalThis.results ?? ''", "results").expect("results");
            let text = rt.text(&results);
            if !text.is_empty() {
                return text;
            }
            assert!(started.elapsed() < DEADLINE, "check.js did not finish in {DEADLINE:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

fn failure(r: &Value, name: &str) -> (String, String) {
    let entry = &r[name];
    assert_eq!(entry["ok"], false, "{name} should fail: {entry}");
    (entry["code"].as_str().unwrap_or_default().to_owned(), entry["error"].as_str().unwrap_or_default().to_owned())
}

fn reply_code(r: &Value, name: &str) -> String {
    let (status, error) = failure(r, name);
    assert_eq!(status, "GenericFailure", "{name}");
    let reply: Value = serde_json::from_str(&error).unwrap_or_else(|e| panic!("{name}: {e}: {error}"));
    reply["code"].as_str().unwrap_or_default().to_owned()
}

fn ok(r: &Value, name: &str) -> Value {
    let entry = &r[name];
    assert_eq!(entry["ok"], true, "{name} should succeed: {entry}");
    entry["value"].clone()
}

#[test]
fn the_built_in_module_runs_on_j8() {
    let bus = cfg!(target_os = "linux").then(Bus::private);
    let r = check();
    assert!(r.get("failed").is_none(), "{r}");
    let classes: &[&str] =
        if bus.is_some() { &["Accessibility", "Appearance", "DesktopBus", "DevTools", "Finder", "Greetd", "Voice"] } else { &["DevTools", "Finder"] };
    assert_eq!(r["exports"], json!(classes));
    assert!(classes.iter().all(|c| r["kinds"][c] == "function"), "{}", r["kinds"]);

    assert_eq!(reply_code(&r, "Finder.locate"), "http_error");
    assert_eq!(reply_code(&r, "Finder.admit"), "http_error");
    assert_eq!(failure(&r, "Finder.locate(42)").0, "StringExpected");
    assert_eq!(ok(&r, "Finder.call"), json!({ "probe": true }));

    ok(&r, "DevTools.open");
    assert_eq!(ok(&r, "DevTools.targets"), json!("<undefined>"));
    assert_eq!(ok(&r, "DevTools.reloading"), json!("<undefined>"));

    let Some(bus) = bus else { return };
    let greetd = std::env::var_os("GREETD_SOCK").is_some();
    assert_eq!(ok(&r, "Greetd.available"), json!(greetd));
    assert_eq!(ok(&r, "Greetd.users"), json!(true));
    if !greetd {
        assert_eq!(reply_code(&r, "Greetd.login"), "greetd_unavailable");
    }

    assert_eq!(ok(&r, "Voice.stop"), json!(false));

    if bus.up() {
        assert_eq!(ok(&r, "DesktopBus.open"), json!(["org.freedesktop.FileManager1", "org.dopame.Acde"]));
        assert_eq!(ok(&r, "DesktopBus.send"), json!("<undefined>"));
        assert_eq!(r["DesktopBus.handled"], json!([{ "kind": "open", "uris": ["file:///tmp/napi-check"], "app": "napi.check" }]));
        ok(&r, "Appearance.open");
        assert_eq!(reply_code(&r, "Appearance.dark"), "portal_failed");
        ok(&r, "Accessibility.open");
    } else {
        assert_eq!(reply_code(&r, "DesktopBus.open"), "bus_unavailable");
        assert_eq!(reply_code(&r, "DesktopBus.send"), "bus_unavailable");
        assert_eq!(reply_code(&r, "Appearance.open"), "portal_unavailable");
        assert_eq!(reply_code(&r, "Accessibility.open"), "a11y_unavailable");
    }
}

#[test]
fn creates_a_string_from_exact_utf16_code_units() {
    use j8::napi::{Env, Handle, Status};

    const UNITS: [u16; 5] = [0x4e2d, 0, 0xd83d, 0xde00, 0xd800];
    unsafe extern "C" {
        fn napi_create_string_utf16(env: *mut std::ffi::c_void, input: *const u16, len: usize, result: *mut Handle) -> Status;
    }

    unsafe extern "C" fn register(env: *mut Env<'_>, _: Handle) -> Handle {
        let mut result = Handle(None);
        let status = unsafe { napi_create_string_utf16(env.cast(), UNITS.as_ptr(), UNITS.len(), &mut result) };
        if status == Status::Ok { result } else { Handle(None) }
    }

    let platform = NapiCheck::platform(j8::platform::DefaultPlatform::default());
    j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
        let runtime = NapiCheck::runtime(set, j8::executor::Executor::default()).unwrap();
        runtime.enter(|a| {
            let value = Env::open(a, register).unwrap().as_string().expect("native registration returned a string");
            assert_eq!(value.utf16_len(), UNITS.len());
            assert!(value.encode_utf16().eq(UNITS));
        });
    });
}
