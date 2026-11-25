use std::path::{Path, PathBuf};
use std::rc::Rc;

use serde_json::Value;

use crate::host::bind;
use crate::host::binding::{self, Error, ErrorKind};
use crate::host::modules::Loader;
use crate::host::rt;

pub struct FileLoader;

const CONDITIONS: [&str; 4] = ["acde", "import", "module", "default"];

const BUILTINS: &[&str] = &[
    "assert",
    "buffer",
    "child_process",
    "crypto",
    "events",
    "fs",
    "http",
    "https",
    "module",
    "net",
    "os",
    "path",
    "process",
    "stream",
    "timers",
    "tls",
    "url",
    "util",
    "vm",
    "worker_threads",
    "zlib",
    "sqlite",
];

impl FileLoader {
    fn package(name: &str, subpath: &str, from: &Path) -> Result<PathBuf, String> {
        let mut dir = Some(from);
        while let Some(d) = dir {
            let root = d.join("node_modules").join(name);
            let manifest = root.join("package.json");
            if manifest.is_file() {
                let text = std::fs::read_to_string(&manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
                let json: Value = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", manifest.display()))?;
                if let Some(exports) = json.get("exports") {
                    let key = if subpath.is_empty() { ".".to_owned() } else { format!("./{subpath}") };
                    if let Some(target) = Self::exports(exports, &key) {
                        return Ok(root.join(target.trim_start_matches("./")));
                    }
                    return Err(format!("libacde: {name} does not export {key}"));
                }
                if subpath.is_empty() {
                    let main = json.get("module").or_else(|| json.get("main")).and_then(Value::as_str).unwrap_or("index.js");
                    return Self::file(&root.join(main));
                }
                return Self::file(&root.join(subpath));
            }
            dir = d.parent();
        }
        Err(format!("libacde: cannot find package {name} from {}", from.display()))
    }

    fn exports(exports: &Value, key: &str) -> Option<String> {
        let map = match exports {
            Value::Object(entries) if entries.keys().any(|k| k.starts_with('.')) => entries,
            _ => return if key == "." { Self::target(exports) } else { None },
        };
        if let Some(value) = map.get(key) {
            return Self::target(value);
        }
        let (head, tail, value) = map
            .iter()
            .filter_map(|(pattern, value)| {
                let (head, tail) = pattern.split_once('*')?;
                (key.starts_with(head) && key.ends_with(tail) && key.len() >= head.len() + tail.len()).then_some((head, tail, value))
            })
            .max_by_key(|(head, _, _)| head.len())?;
        let star = &key[head.len()..key.len() - tail.len()];
        Self::target(value).map(|t| t.replace('*', star))
    }

    fn target(value: &Value) -> Option<String> {
        match value {
            Value::String(s) => Some(s.clone()),
            Value::Array(items) => items.iter().find_map(Self::target),
            Value::Object(conditions) => CONDITIONS.iter().find_map(|c| conditions.get(*c)).and_then(Self::target),
            _ => None,
        }
    }

    fn file(path: &Path) -> Result<PathBuf, String> {
        if path.is_file() {
            return Ok(path.to_owned());
        }
        for ext in ["js", "mjs"] {
            let with = PathBuf::from(format!("{}.{ext}", path.display()));
            if with.is_file() {
                return Ok(with);
            }
        }
        let index = path.join("index.js");
        if index.is_file() {
            return Ok(index);
        }
        Err(format!("libacde: no module at {}", path.display()))
    }

    fn url(path: &Path) -> Result<String, String> {
        let real = std::fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))?;
        url::Url::from_file_path(&real).map(String::from).map_err(|_| format!("libacde: {} is not absolute", real.display()))
    }
}

impl Loader for FileLoader {
    fn resolve(&self, specifier: &str, referrer: &str) -> Result<String, String> {
        let bare = specifier.strip_prefix("node:").unwrap_or(specifier);
        if specifier.starts_with("node:") || BUILTINS.contains(&bare.split('/').next().unwrap_or("")) {
            return Err(format!("libacde: '{specifier}' is Node's; acde has no Node (services get what they need from ServiceContext)"));
        }
        let base = url::Url::parse(referrer).map_err(|e| format!("libacde: referrer {referrer}: {e}"))?;
        if specifier.starts_with("./") || specifier.starts_with("../") || specifier.starts_with('/') {
            let url = base.join(specifier).map_err(|e| format!("libacde: {specifier}: {e}"))?;
            let path = url.to_file_path().map_err(|_| format!("libacde: {url} is not a file"))?;
            return Self::url(&Self::file(&path)?);
        }
        if let Ok(url) = url::Url::parse(specifier) {
            return Ok(url.into());
        }
        let parts: Vec<&str> = specifier.splitn(if specifier.starts_with('@') { 3 } else { 2 }, '/').collect();
        let (name, subpath) = match specifier.starts_with('@') {
            true if parts.len() >= 2 => (format!("{}/{}", parts[0], parts[1]), parts.get(2).copied().unwrap_or("")),
            _ => (parts[0].to_owned(), parts.get(1).copied().unwrap_or("")),
        };
        let from = base.to_file_path().map_err(|_| format!("libacde: cannot import {specifier} from {referrer}"))?;
        let from = from.parent().unwrap_or(Path::new("/"));
        Self::url(&Self::package(&name, subpath, from)?)
    }

    fn load(&self, url: &str) -> Result<String, String> {
        if let Some(source) = crate::host::bundle::source(url) {
            return Ok(source.into_owned());
        }
        let path = url::Url::parse(url).ok().and_then(|u| u.to_file_path().ok()).ok_or_else(|| format!("libacde: {url} is not a file"))?;
        std::fs::read_to_string(&path).map_err(|e| format!("libacde: {}: {e}", path.display()))
    }
}

fn launcher<'s>(scope: &mut v8::PinScope<'s, '_>, argv: &[String]) -> v8::Local<'s, v8::Object> {
    let obj = object(scope, argv);
    crate::methods!(scope, obj,
        "unlendRoot" => crate::host::web::unlend_root,
        "pickFolder" => crate::host::picker::pick_folder,
        "pickFiles" => crate::host::picker::pick_files,
        "pickSave" => crate::host::picker::pick_save,
        "lendPaths" => crate::host::web::lend_paths,
    );
    #[cfg(unix)]
    bind::method(scope, obj, "adoptLent", crate::host::web::adopt_lent);
    obj
}

thread_local! {
    static PLATFORM: std::cell::RefCell<Option<crate::host::platform::Shared>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn adopt(platform: crate::host::platform::Shared) {
    PLATFORM.with(|p| *p.borrow_mut() = Some(platform));
}

#[cfg(windows)]
pub(crate) fn platform() -> Result<crate::host::platform::Shared, Error> {
    PLATFORM.with(|p| p.borrow().clone()).ok_or_else(|| Error::new(ErrorKind::Error, "sys: no platform on this thread"))
}

pub fn object<'s>(scope: &mut v8::PinScope<'s, '_>, argv: &[String]) -> v8::Local<'s, v8::Object> {
    adopt(rt::current().platform());
    let obj = v8::Object::new(scope);
    binding::v8::install(scope, obj, SYS);
    bind::method(scope, obj, "exit", exit);
    bind::method(scope, obj, "spawnWeb", crate::host::web::spawn_web);
    #[cfg(target_os = "linux")]
    crate::methods!(scope, obj,
        "openOffice" => crate::host::web::open_office,
        "restoreBluetooth" => crate::host::web::restore_bluetooth,
        "startDevices" => crate::host::web::start_devices,
        "watchRemovable" => crate::host::web::watch_removable,
        "closeOffice" => crate::host::web::close_office,
    );
    #[cfg(unix)]
    binding::v8::install(scope, obj, UNIX);
    bind::method(scope, obj, "spawn", crate::host::child::spawn);
    #[cfg(windows)]
    bind::method(scope, obj, "spawnBackend", crate::host::backends::spawn);
    #[cfg(windows)]
    bind::method(scope, obj, "stopBackend", crate::host::backends::stop);
    #[cfg(windows)]
    binding::v8::install(scope, obj, WINDOWS);
    bind::method(scope, obj, "write", crate::host::child::write);
    bind::method(scope, obj, "endInput", crate::host::child::end_input);
    binding::v8::set_values(scope, obj, values(argv));
    obj
}

fn values(argv: &[String]) -> binding::Values {
    let platform = match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "win32",
        os => os,
    };
    vec![("argv", argv.to_vec().into()), ("platform", platform.into()), ("pid", std::process::id().into())]
}

fn exit(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let code = args.get(0).int32_value(scope).unwrap_or(0);
    rt::current().exit(code);
    scope.terminate_execution();
}

const DEV: &str = "ACDE_DEV";
const DEBUG_DIR: &str = "ACDE_DEBUG_DIR";

fn dev_value(dev: bool, given: Option<String>) -> Option<String> {
    dev.then(|| given.filter(|v| !v.is_empty()).unwrap_or_else(|| "guest".into()))
}

fn env_fields() -> binding::Value {
    let mut fields = Vec::new();
    for (key, value) in std::env::vars_os() {
        let (Some(key), Some(value)) = (key.to_str(), value.to_str()) else { continue };
        if key == DEV || (key == DEBUG_DIR && crate::runtime::managed() && !crate::runtime::dev_mode()) {
            continue;
        }
        fields.push((key.to_owned(), value.into()));
    }
    if let Some(dev) = dev_value(crate::runtime::dev_mode(), std::env::var(DEV).ok()) {
        fields.push((DEV.to_owned(), dev.into()));
    }
    binding::Value::Fields(fields)
}

fn io_code(e: &std::io::Error) -> &'static str {
    match e.kind() {
        std::io::ErrorKind::NotFound => "ENOENT",
        std::io::ErrorKind::PermissionDenied => "EACCES",
        std::io::ErrorKind::AlreadyExists => "EEXIST",
        std::io::ErrorKind::DirectoryNotEmpty => "ENOTEMPTY",
        std::io::ErrorKind::NotADirectory => "ENOTDIR",
        std::io::ErrorKind::IsADirectory => "EISDIR",
        _ => "EIO",
    }
}

fn at_path<T: Into<binding::Value>>(path: &str, f: impl FnOnce(&Path) -> std::io::Result<T>) -> Result<binding::Value, Error> {
    f(Path::new(path)).map(Into::into).map_err(|e| {
        let code = io_code(&e);
        Error::failure(format!("{code}: {path}: {e}"), None, code)
    })
}

fn stat_of(path: &str) -> binding::Value {
    let Ok(meta) = std::fs::metadata(path) else { return binding::Value::Null };
    let link = std::fs::symlink_metadata(path).map(|m| m.file_type().is_symlink()).unwrap_or(false);
    let mode = cfg_select! {
        unix => {{
            use std::os::unix::fs::PermissionsExt;
            meta.permissions().mode()
        }}
        _ => if meta.permissions().readonly() { 0o444 } else { 0o666 },
    };
    let mtime = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs_f64() * 1000.0).unwrap_or(0.0);
    binding::Value::Object(vec![
        ("isFile", meta.is_file().into()),
        ("isDirectory", meta.is_dir().into()),
        ("isSymbolicLink", link.into()),
        ("size", meta.len().into()),
        ("mtimeMs", mtime.into()),
        ("mode", mode.into()),
    ])
}

fn remove_path(path: &Path, recursive: bool) -> std::io::Result<()> {
    let result = match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => match recursive {
            true => std::fs::remove_dir_all(path),
            false => std::fs::remove_dir(path),
        },
        Ok(_) => std::fs::remove_file(path),
        Err(e) => Err(e),
    };
    match result {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    cfg_select! {
        unix => {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
        }
        _ => {
            let mut permissions = std::fs::metadata(path)?.permissions();
            permissions.set_readonly(mode & 0o200 == 0);
            std::fs::set_permissions(path, permissions)
        }
    }
}

fn write_given(args: &mut dyn binding::Args, path: &str) -> std::io::Result<()> {
    let mut written = None;
    args.with_bytes(1, &mut |data| written = Some(std::fs::write(path, data)));
    match written {
        Some(written) => written,
        None => std::fs::write(path, args.string(1)),
    }
}

#[cfg(windows)]
fn kill_process(raw: f64, signal: &str) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, TerminateProcess};
    let raw = raw as i64;
    let test = signal == "0";
    let pid = u32::try_from(raw.unsigned_abs()).unwrap_or(0);
    let access = if test { PROCESS_QUERY_LIMITED_INFORMATION } else { PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE };
    let handle = if pid == 0 || raw == -1 { std::ptr::null_mut() } else { unsafe { OpenProcess(access, 0, pid) } };
    if handle.is_null() {
        return false;
    }
    let mut code = 0;
    let alive = unsafe { GetExitCodeProcess(handle, &mut code) } != 0 && code == STILL_ACTIVE as u32;
    let sent = alive && (test || unsafe { TerminateProcess(handle, 1) } != 0);
    unsafe { CloseHandle(handle) };
    sent
}

#[cfg(unix)]
fn kill_process(raw: f64, signal: &str) -> bool {
    use rustix::process::{Pid, Signal, kill_process, kill_process_group, test_kill_process, test_kill_process_group};
    let raw = raw as i32;
    let signal = match signal {
        "" | "SIGTERM" => Some(Signal::TERM),
        "SIGKILL" => Some(Signal::KILL),
        "SIGINT" => Some(Signal::INT),
        "SIGHUP" => Some(Signal::HUP),
        "0" => None,
        other => Some(other.parse().ok().and_then(Signal::from_named_raw).unwrap_or(Signal::TERM)),
    };
    let target = raw.checked_abs().and_then(Pid::from_raw).filter(|_| raw != -1);
    match (target, signal) {
        (None, _) => false,
        (Some(pid), Some(signal)) if raw > 0 => kill_process(pid, signal).is_ok(),
        (Some(pid), None) if raw > 0 => test_kill_process(pid).is_ok(),
        (Some(group), Some(signal)) => kill_process_group(group, signal).is_ok(),
        (Some(group), None) => test_kill_process_group(group).is_ok(),
    }
}

fn run_argv(argv: &[String], timeout: f64) -> Result<binding::Value, Error> {
    let Some((program, rest)) = argv.split_first() else {
        return Err(Error::new(ErrorKind::Type, "run: empty argv"));
    };
    let child = std::process::Command::new(program)
        .args(rest)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn();
    let (status, stdout, stderr) = match child {
        Ok(child) => wait_output(child, timeout),
        Err(e) => (None, String::new(), e.to_string()),
    };
    Ok(binding::Value::Object(vec![("status", status.into()), ("stdout", stdout.into()), ("stderr", stderr.into())]))
}

binding::natives! { SYS:
    "env" => fn env(args) { Ok(env_fields()) }
    "proxyEnv" => fn proxy_env(args) {
        Ok(binding::Value::Fields(crate::runtime::backend_proxy_variables().into_iter().map(|(key, value)| (key, value.into())).collect()))
    }
    "cwd" => fn cwd(args) {
        Ok(std::env::current_dir().map(|d| d.display().to_string()).unwrap_or_else(|_| "/".into()).into())
    }
    "homedir" => fn homedir(args) {
        Ok(std::env::home_dir().map_or_else(|| "/".into(), |h| h.to_string_lossy().into_owned()).into())
    }
    "languages" => fn languages(args) { Ok(crate::host::languages::preferred().into()) }
    "readFile" => fn read_file(args) { at_path(&args.string(0), |path| std::fs::read(path)) }
    "readText" => fn read_text(args) {
        at_path(&args.string(0), |path| std::fs::read(path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()))
    }
    "writeFile" => fn write_file(args) {
        let path = args.string(0);
        at_path(&path, |_| write_given(args, &path))
    }
    "exists" => fn exists(args) { Ok(Path::new(&args.string(0)).exists().into()) }
    "stat" => fn stat(args) { Ok(stat_of(&args.string(0))) }
    "readDir" => fn read_dir(args) {
        at_path(&args.string(0), |path| {
            let mut names: Vec<String> = std::fs::read_dir(path)?.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            names.sort();
            Ok(names)
        })
    }
    "mkdir" => fn mkdir(args) {
        let recursive = args.is_undefined(1) || args.bool(1);
        at_path(&args.string(0), |path| match recursive {
            true => std::fs::create_dir_all(path),
            false => std::fs::create_dir(path),
        })
    }
    "rename" => fn rename(args) {
        let to = args.string(1);
        at_path(&args.string(0), |path| std::fs::rename(path, &to))
    }
    "remove" => fn remove(args) {
        let recursive = args.bool(1);
        at_path(&args.string(0), |path| remove_path(path, recursive))
    }
    "chmod" => fn chmod(args) {
        let mode = args.f64(1) as u32;
        at_path(&args.string(0), |path| set_mode(path, mode))
    }
    "realpath" => fn realpath(args) {
        at_path(&args.string(0), |path| std::fs::canonicalize(path).map(|real| real.display().to_string()))
    }
    "stdout" => fn stdout(args) {
        use std::io::Write;
        let text = args.string(0);
        _ = std::io::stdout().write_all(text.as_bytes());
        _ = std::io::stdout().flush();
        Ok(binding::Value::Undefined)
    }
    "stderr" => fn stderr(args) {
        use std::io::Write;
        let text = args.string(0);
        _ = std::io::stderr().write_all(text.as_bytes());
        Ok(binding::Value::Undefined)
    }
    "kill" => fn kill(args) {
        let raw = args.f64(0);
        Ok(kill_process(raw, &args.string(1)).into())
    }
    "run" => fn run(args) {
        let Some(argv) = args.strings(0) else {
            return Err(Error::new(ErrorKind::Type, "run: argv is not an array of strings"));
        };
        let timeout = args.f64(1);
        run_argv(&argv, timeout)
    }
    "onSignal" => fn on_signal(args) {
        let Some(callback) = args.callback(0) else {
            return Err(Error::new(ErrorKind::Type, "onSignal: not a function"));
        };
        signals::listen(callback);
        Ok(binding::Value::Undefined)
    }
}

#[cfg(unix)]
binding::natives! { UNIX:
    "getuid" => fn getuid(args) { Ok(rustix::process::getuid().as_raw().into()) }
}

#[cfg(windows)]
binding::natives! { WINDOWS:
    "contentType" => fn content_type(args) {
        let extension = args.string(0);
        Ok(platform()?.content_type(&extension).into())
    }
}

fn wait_output(mut child: std::process::Child, timeout_ms: f64) -> (Option<i32>, String, String) {
    use std::io::Read;
    let (mut out, mut err) = (child.stdout.take(), child.stderr.take());
    let reader = std::thread::spawn(move || {
        let (mut o, mut e) = (Vec::new(), Vec::new());
        if let Some(out) = out.as_mut() {
            _ = out.read_to_end(&mut o);
        }
        if let Some(err) = err.as_mut() {
            _ = err.read_to_end(&mut e);
        }
        (o, e)
    });
    let deadline = (timeout_ms > 0.0).then(|| std::time::Instant::now() + std::time::Duration::from_secs_f64(timeout_ms / 1000.0));
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) if deadline.is_some_and(|d| std::time::Instant::now() > d) => {
                _ = child.kill();
                _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(5)),
            Err(_) => break None,
        }
    };
    let (o, e) = reader.join().unwrap_or_default();
    (status, String::from_utf8_lossy(&o).into_owned(), String::from_utf8_lossy(&e).into_owned())
}
#[cfg(unix)]
mod signals {
    use std::sync::atomic::{AtomicBool, Ordering};

    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    use signal_hook::iterator::Signals;

    use crate::host::binding::Callback;

    static LISTENING: AtomicBool = AtomicBool::new(false);

    pub fn listen(callback: Callback) {
        if LISTENING.swap(true, Ordering::AcqRel) {
            return;
        }
        let Ok(mut signals) = Signals::new([SIGINT, SIGTERM, SIGHUP]) else {
            return;
        };
        _ = std::thread::Builder::new().name("acde-signals".into()).spawn(move || {
            for signal in signals.forever() {
                let name = match signal {
                    SIGINT => "SIGINT",
                    SIGHUP => "SIGHUP",
                    _ => "SIGTERM",
                };
                crate::host::inspector::release_pauses();
                callback.call(vec![name.into()]);
            }
        });
    }
}

#[cfg(windows)]
mod signals {
    use std::sync::Mutex;

    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT, SetConsoleCtrlHandler};

    use crate::host::binding::Callback;

    static LISTENER: Mutex<Option<Callback>> = Mutex::new(None);

    pub fn listen(callback: Callback) {
        let mut listener = LISTENER.lock().unwrap_or_else(|e| e.into_inner());
        if listener.is_some() {
            return;
        }
        *listener = Some(callback);
        unsafe { SetConsoleCtrlHandler(Some(handler), 1) };
    }

    unsafe extern "system" fn handler(event: u32) -> i32 {
        let name = match event {
            CTRL_C_EVENT => "SIGINT",
            CTRL_BREAK_EVENT => "SIGBREAK",
            CTRL_CLOSE_EVENT => "SIGHUP",
            _ => return 0,
        };
        let Some(callback) = LISTENER.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
            return 0;
        };
        crate::host::inspector::release_pauses();
        i32::from(callback.call(vec![name.into()]))
    }
}

pub enum Entry {
    Script(String),
    Broker,
}

pub fn start(entry: Entry, args: &[String], platform: crate::host::platform::Shared) -> i32 {
    let (url, globals) = match entry {
        Entry::Script(file) => match std::fs::canonicalize(&file) {
            Ok(path) => (url::Url::from_file_path(path).map(String::from).unwrap_or_default(), true),
            Err(e) => {
                log::error!("{file}: {e}");
                return 1;
            }
        },
        Entry::Broker => (crate::host::bundle::LAUNCHER_URL.to_owned(), false),
    };
    let mut runtime = rt::Runtime::new(None, "broker", platform);
    crate::host::modules::set_loader(Rc::new(FileLoader));
    runtime.task(|scope| {
        let mut fields: Vec<(&str, v8::Local<v8::Value>)> = vec![("host", crate::host::host::object(scope).into()), ("sys", launcher(scope, args).into())];
        let napi = crate::host::napi::exports(scope);
        let native = crate::host::rt::current().platform().exports(scope, napi);
        fields.push(("native", native));
        if !globals {
            let natives = bind::object(scope, &fields);
            return boot_module(scope, &url, natives.into());
        }
        let global = scope.get_current_context().global(scope);
        for (name, value) in fields {
            bind::set(scope, global, &format!("acde_{name}"), value);
        }
        crate::host::modules::import(scope, &url);
    });
    runtime.run_until(|| false)
}

pub fn boot_module(scope: &mut v8::PinScope, url: &str, natives: v8::Local<v8::Value>) {
    let Some(promise) = crate::host::modules::import(scope, url) else { return };
    let boot = v8::Function::builder(boot_entry).data(natives).build(scope);
    if let Some(boot) = boot {
        promise.then(scope, boot);
    }
}

fn boot_entry<'s>(scope: &mut v8::PinScope<'s, '_>, args: v8::FunctionCallbackArguments<'s>, mut rv: v8::ReturnValue) {
    let Ok(namespace) = v8::Local::<v8::Object>::try_from(args.get(0)) else { return };
    let entry = bind::get(scope, namespace, "default");
    let Some(Ok(entry)) = entry.map(v8::Local::<v8::Function>::try_from) else {
        return bind::throw_type_error(scope, "libacde: the bundle has no default export function");
    };
    if let Some(result) = bind::call(scope, entry, &[args.data()]) {
        rv.set(result);
    }
}

#[cfg(test)]
mod dev_tests {
    use super::dev_value;

    #[test]
    fn pages_see_acde_dev_only_in_dev_mode() {
        assert_eq!(dev_value(false, Some("1".into())), None);
        assert_eq!(dev_value(true, Some("1".into())), Some("1".into()));
        assert_eq!(dev_value(true, None), Some("guest".into()));
        assert_eq!(dev_value(true, Some(String::new())), Some("guest".into()));
    }
}
