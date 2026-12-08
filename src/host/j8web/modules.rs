use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use j8::frame::{Error, ErrorKind, JsObject, Platform, Pool, Scope, Task, Value};
use j8::platform::DefaultPlatform;

use crate::runtime::time_zone::LocalZone;

#[derive(Default)]
pub(super) struct Sources {
    resources: Vec<crate::render::Resource>,
    inline: HashMap<String, String>,
    aliases: crate::host::modules::UrlAliases,
}

impl Sources {
    pub(super) fn of(resources: Vec<crate::render::Resource>) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self { resources, ..Self::default() }))
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Arc<Mutex<Sources>>>> = const { RefCell::new(None) };
}

fn with_sources<R>(sources: &Mutex<Sources>, f: impl FnOnce(&mut Sources) -> R) -> R {
    f(&mut sources.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

fn with_current<R>(f: impl FnOnce(&mut Sources) -> R) -> Option<R> {
    CURRENT.with(|c| c.borrow().as_ref().map(|sources| with_sources(sources, f)))
}


pub(super) fn adopt(sources: Arc<Mutex<Sources>>) {
    CURRENT.with(|c| *c.borrow_mut() = Some(sources));
}

pub(super) fn set_resources(resources: Vec<crate::render::Resource>) {
    _ = with_current(|s| s.resources = resources);
}

pub(super) fn define(url: String, source: String) {
    _ = with_current(|s| s.inline.insert(url, source));
}

pub(super) fn add_url_alias(from: &str, to: &str, origin: &str) -> Result<(), String> {
    with_current(|s| s.aliases.add(from, to, origin)).unwrap_or_else(|| Err(String::from("alias: no page")))
}

pub(super) fn url_alias(url: &str) -> Option<String> {
    with_current(|s| s.aliases.find(url)).flatten()
}

pub(super) fn url_aliases() -> Vec<(String, String)> {
    with_current(|s| s.aliases.list()).unwrap_or_default()
}

pub(super) fn clear() {
    let sources = CURRENT.with(|c| c.borrow_mut().take());
    drop(sources);
}

fn resolve(referrer: &str, specifier: &str) -> Option<url::Url> {
    url::Url::parse(specifier).ok().or_else(|| url::Url::parse(referrer).ok()?.join(specifier).ok())
}

fn source(sources: &Mutex<Sources>, url: &url::Url) -> Option<String> {
    let key = url.as_str();
    with_sources(sources, |s| {
        s.inline.get(key).cloned().or_else(|| crate::host::dom::read_asset_in(&s.resources, key).map(|b| String::from_utf8_lossy(&b).into_owned()))
    })
}

fn refused<'s>(a: &mut Scope<'s, '_>, name: &str, reason: &str) -> Error {
    let error = a.error(ErrorKind::Error, reason);
    let (code, status) = crate::host::modules::refusal(reason);
    for (field, text) in [("name", "AcdeError"), ("code", code), ("module", name)] {
        let text = a.string(text);
        if let Err(error) = a.set_named(error.into(), field, text.into()) {
            return error;
        }
    }
    if let Err(error) = a.set_named(error.into(), "status", Value::Number(f64::from(status))) {
        return error;
    }
    a.throw_value(error.into())
}

fn acde(a: &mut Scope<'_, '_>, url: &str, name: &str) -> Result<(String, String), Error> {
    let native = j8::Glue::natives(a);
    let modules = a.get_named(native.into(), "modules")?;
    let module = if modules.as_object().is_some() { a.get_named(modules, url)? } else { Value::Undefined };
    if let Some(reason) = module.as_string() {
        return Err(refused(a, name, &reason));
    }
    if module.as_object().is_none() {
        return Err(refused(a, name, &format!("libacde: '{url}' is not given to this page (the capabilities in its manifest)")));
    }
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || name.starts_with(|c: char| c.is_ascii_digit()) {
        return Err(a.throw(ErrorKind::Type, &format!("{url} is not a module name")));
    }
    let key = serde_json::to_string(url).expect("module URL string");
    let native = j8::NATIVE;
    let source = format!(
        "const e = globalThis.{native}.modules[{key}];\nexport default e.default;\nexport const {name} = e.{name};\n"
    );
    Ok((url.to_owned(), source))
}

pub(super) struct WebPlatform {
    inner: DefaultPlatform,
    sources: Arc<Mutex<Sources>>,
    zone: LocalZone,
}

impl WebPlatform {
    pub(super) fn new(sources: Arc<Mutex<Sources>>) -> Self {
        Self { inner: DefaultPlatform::default(), sources, zone: LocalZone::new() }
    }
}

impl Pool for WebPlatform {
    fn threads(&self) -> usize {
        self.inner.threads()
    }

    fn run(&self, jobs: Vec<Task<'_>>) {
        self.inner.run(jobs);
    }
}

impl Platform for WebPlatform {
    fn locale(&self) -> Option<String> {
        Some(crate::host::languages::formats())
    }

    fn time_zone(&self) -> Option<String> {
        Some(self.zone.get())
    }

    fn now(&self) -> Duration {
        self.inner.now()
    }

    fn wall_clock(&self) -> Duration {
        self.inner.wall_clock()
    }

    fn load_module(&self, a: &mut Scope<'_, '_>, referrer: &str, specifier: &str) -> Result<(String, String), j8::frame::Error> {
        if let Some(module) = crate::host::inspector::j8side::editable_module(a, specifier) {
            return Ok(module);
        }
        if let Some(name) = specifier.strip_prefix("acde:") {
            return acde(a, specifier, name);
        }
        let url = resolve(referrer, specifier).ok_or_else(|| a.module_not_found(referrer, specifier))?;
        let aliased = with_sources(&self.sources, |s| s.aliases.find(url.as_str()));
        let url = match aliased {
            Some(mapped) => url::Url::parse(&mapped).map_err(|_| a.module_not_found(referrer, specifier))?,
            None => url,
        };
        let text = source(&self.sources, &url).ok_or_else(|| a.module_not_found(referrer, specifier))?;
        crate::host::inspector::j8side::script(url.as_str(), &text);
        let compiled = crate::host::inspector::j8side::prepare(url.as_str(), &text).unwrap_or(text);
        Ok((url.into(), compiled))
    }

    fn print(&self, line: &str) {
        log::info!(target: "js", "{line}");
    }

    fn unhandled_rejection<'scope>(&self, scope: &mut Scope<'scope, '_>, promise: JsObject<'scope>, reason: Value<'scope>) {
        super::tasks::rejected(scope, promise, reason);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use j8::frame::{ScriptKind, Source};
    use std::num::NonZeroUsize;

    static TZ: Mutex<()> = Mutex::new(());

    fn tz_held() -> std::sync::MutexGuard<'static, ()> {
        TZ.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[test]
    fn module_refusal_preserves_the_error_and_does_not_cache_denial_after_grant() {
        let platform = WebPlatform::new(Sources::of(Vec::new()));
        j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
            let runtime = set.spawn(j8::executor::Executor::default(), &j8::builtins::Builtins);
            runtime.enter(|a| {
                let native = j8::Glue::natives(a);
                let modules = a.object();
                a.set_named(native.into(), "modules", modules.into()).unwrap();
            });
            let text = r#"
const modules = globalThis.__j8_native.modules;
const tryImport = () => import('acde:sample').catch(e => [e.name, e.code, e.status, e.module]);
const denied = await tryImport();
modules['acde:sample'] = {default: 42, sample: 42};
const granted = (await tryImport()).default;
modules['acde:sample'] = 'sample: the service that provided it is no longer running';
const gone = await tryImport();
globalThis.checked = JSON.stringify([denied, granted, gone]);
"#;
            runtime.eval(&Source { text, file: "http://acde.local/refused.mjs" }, ScriptKind::Module).unwrap();
            runtime.run().unwrap();
            let verified = runtime.eval(&Source {
                text: r#"checked === '[["AcdeError","forbidden",403,"sample"],42,["AcdeError","service_not_running",503,"sample"]]'"#,
                file: "verify.js",
            }, ScriptKind::Classic);
            let verified = verified.expect("the checks ran");
            assert!(runtime.enter(|a| matches!(a.local(&verified).kind(), j8::frame::ValueKind::Bool(true))));
        });
    }

    #[test]
    fn an_app_scheme_alias_resolves_to_an_es_module_in_its_page() {
        let sources = Sources::of(Vec::new());
        with_sources(&sources, |sources| {
            sources.aliases.add("editor://views/", "http://acde.local/views/", "http://acde.local").unwrap();
            sources.inline.insert("http://acde.local/views/main.mjs".into(), "export default 42;".into());
        });
        let platform = WebPlatform::new(sources);
        j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
            let runtime = set.spawn(j8::executor::Executor::default(), &j8::builtins::Builtins);
            let script = Source {
                file: "http://acde.local/index.mjs",
                text: "import answer from 'EDITOR://views/main.mjs'; globalThis.answer = answer;",
            };
            runtime.eval(&script, ScriptKind::Module).expect("the aliased module loaded");
            let answer = runtime.eval(&Source { text: "answer", file: "result.js" }, ScriptKind::Classic).unwrap();
            assert_eq!(runtime.enter(|a| a.local(&answer).as_number()), Some(42.0));
        });
    }

    #[test]
    fn a_page_takes_the_time_zone_of_tz() {
        let _tz = tz_held();
        let before = std::env::var("TZ").ok();
        unsafe { std::env::set_var("TZ", "Asia/Shanghai") };
        let shanghai = page_zone();
        unsafe { std::env::set_var("TZ", ":/usr/share/zoneinfo/America/New_York") };
        let new_york = page_zone();
        match before {
            Some(tz) => unsafe { std::env::set_var("TZ", tz) },
            None => unsafe { std::env::remove_var("TZ") },
        }
        assert_eq!(shanghai.as_deref(), Some("-480 12 Asia/Shanghai"));
        assert_eq!(new_york.as_deref(), Some("300 23 America/New_York"));
    }

    #[test]
    fn a_page_started_without_tz_takes_the_zone_etc_localtime_links_to() {
        let _tz = tz_held();
        let before = std::env::var("TZ").ok();
        unsafe { std::env::remove_var("TZ") };
        let system = crate::runtime::time_zone::local_zone();
        let seen = page_zone();
        if let Some(tz) = before {
            unsafe { std::env::set_var("TZ", tz) };
        }
        let zone = jiff::tz::db().get(&system).unwrap_or(jiff::tz::TimeZone::UTC);
        let at = jiff::Timestamp::from_second(1_767_241_920).unwrap();
        let local = zone.to_datetime(at);
        let name = zone.iana_name().filter(|name| !name.eq_ignore_ascii_case("UTC")).unwrap_or("UTC");
        let offset = -zone.to_offset(at).seconds() / 60;
        assert_eq!(seen, Some(format!("{offset} {} {name}", local.hour())), "the system zone is {system}");
    }

    #[cfg(unix)]
    #[test]
    fn an_open_page_follows_the_zone_its_link_names_within_a_period() {
        let _tz = tz_held();
        let dir = std::env::temp_dir().join(format!("acde-page-zone-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let link = dir.join("localtime");
        std::os::unix::fs::symlink("/usr/share/zoneinfo/Asia/Shanghai", &link).unwrap();
        let before = std::env::var("TZ").ok();
        unsafe { std::env::set_var("TZ", &link) };
        let platform = WebPlatform::new(Sources::of(Vec::new()));
        let seen = j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| {
            let runtime = set.spawn(j8::executor::Executor::default(), &j8::builtins::Builtins);
            let started = zone_in(&runtime);
            std::fs::remove_file(&link).unwrap();
            std::os::unix::fs::symlink("/usr/share/zoneinfo/America/New_York", &link).unwrap();
            std::thread::sleep(crate::runtime::time_zone::FOLLOW_EVERY);
            (started, zone_in(&runtime))
        });
        match before {
            Some(tz) => unsafe { std::env::set_var("TZ", tz) },
            None => unsafe { std::env::remove_var("TZ") },
        }
        _ = std::fs::remove_dir_all(&dir);
        assert_eq!(seen.0.as_deref(), Some("-480 12 Asia/Shanghai"));
        assert_eq!(seen.1.as_deref(), Some("300 23 America/New_York"));
    }

    fn page_zone() -> Option<String> {
        let platform = WebPlatform::new(Sources::of(Vec::new()));
        j8::EventLoopSet::scope(&platform, NonZeroUsize::MIN, |set| zone_in(&set.spawn(j8::executor::Executor::default(), &j8::builtins::Builtins)))
    }

    fn zone_in(runtime: &j8::EventLoop<'_>) -> Option<String> {
        let text = "(() => { const d = new Date(Date.UTC(2026, 0, 1, 4, 32)); \
            return [d.getTimezoneOffset(), d.getHours(), new Intl.DateTimeFormat().resolvedOptions().timeZone].join(' ') })()";
        let value = runtime.eval(&Source { text, file: "zone.js" }, ScriptKind::Classic).expect("the zone was read");
        runtime.enter(|a| {
            let value = a.local(&value);
            a.text_of(value).map(|text| text.to_string()).ok()
        })
    }
}
