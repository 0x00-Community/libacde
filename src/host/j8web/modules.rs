use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use j8::frame::{JsObject, Platform, Pool, Scope, Task, Value};
use j8::platform::DefaultPlatform;

#[derive(Default)]
pub(super) struct Sources {
    resources: Vec<crate::render::Resource>,
    inline: HashMap<String, String>,
}

impl Sources {
    pub(super) fn of(resources: Vec<crate::render::Resource>) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self { resources, inline: HashMap::new() }))
    }
}

thread_local! {
    static CURRENT: RefCell<Option<Arc<Mutex<Sources>>>> = const { RefCell::new(None) };
}

fn with_sources<R>(sources: &Mutex<Sources>, f: impl FnOnce(&mut Sources) -> R) -> R {
    f(&mut sources.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

fn with_current(f: impl FnOnce(&mut Sources)) {
    if let Some(sources) = CURRENT.with(|c| c.borrow().clone()) {
        with_sources(&sources, f);
    }
}

pub(super) fn adopt(sources: Arc<Mutex<Sources>>) {
    CURRENT.with(|c| *c.borrow_mut() = Some(sources));
}

pub(super) fn set_resources(resources: Vec<crate::render::Resource>) {
    with_current(|s| s.resources = resources);
}

pub(super) fn define(url: String, source: String) {
    with_current(|s| _ = s.inline.insert(url, source));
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

fn acde(url: &str, name: &str) -> Option<(String, String)> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || name.starts_with(|c: char| c.is_ascii_digit()) {
        log::warn!(target: "js", "j8: {url} is not a module name");
        return None;
    }
    let key = serde_json::to_string(url).ok()?;
    let refused = serde_json::to_string(&format!("libacde: '{url}' is not given to this page (the capabilities in its manifest)")).ok()?;
    let native = j8::NATIVE;
    let source = format!(
        "const e = globalThis.{native}.modules?.[{key}];\nif (!e) throw new TypeError({refused});\nexport default e.default;\nexport const {name} = e.{name};\n"
    );
    Some((url.to_owned(), source))
}

pub(super) struct WebPlatform {
    inner: DefaultPlatform,
    sources: Arc<Mutex<Sources>>,
}

impl WebPlatform {
    pub(super) fn new(sources: Arc<Mutex<Sources>>) -> Self {
        Self { inner: DefaultPlatform::default(), sources }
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

    fn now(&self) -> Duration {
        self.inner.now()
    }

    fn wall_clock(&self) -> Duration {
        self.inner.wall_clock()
    }

    fn load_module(&self, referrer: &str, specifier: &str) -> Option<(String, String)> {
        if let Some(name) = specifier.strip_prefix("acde:") {
            return acde(specifier, name);
        }
        let url = resolve(referrer, specifier)?;
        let text = source(&self.sources, &url).or_else(|| {
            log::warn!(target: "js", "j8: module {url} (from {referrer}) is not a file of this app");
            None
        })?;
        crate::host::inspector::j8side::script(url.as_str(), &text);
        Some((url.into(), text))
    }

    fn print(&self, line: &str) {
        log::info!(target: "js", "{line}");
    }

    fn unhandled_rejection<'scope>(&self, scope: &mut Scope<'scope, '_>, promise: JsObject<'scope>, reason: Value<'scope>) {
        super::tasks::rejected(scope, promise, reason);
    }
}
