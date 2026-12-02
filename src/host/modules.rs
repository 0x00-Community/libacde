use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crate::host::bind;
use crate::host::code_cache::{self, Key, Kind, Payload, Store};
use crate::host::realm::{self, realm_local};

pub trait Loader {
    fn resolve(&self, specifier: &str, referrer: &str) -> Result<String, String>;
    fn load(&self, url: &str) -> Result<String, String>;
}

#[derive(Default)]
struct Map {
    loader: Option<Rc<dyn Loader>>,
    by_url: HashMap<String, v8::Global<v8::Module>>,
    by_hash: HashMap<i32, Vec<(v8::Global<v8::Module>, String)>>,
    builtins: HashMap<String, v8::Global<v8::Object>>,
    refused: HashMap<String, String>,
    module_bytes: Option<v8::Global<v8::Function>>,
    owed: Vec<Owed>,
}

enum Unbound {
    Module(v8::Global<v8::UnboundModuleScript>),
    Classic(v8::Global<v8::UnboundScript>),
}

struct Owed {
    store: Arc<Store>,
    key: Key,
    url: String,
    unbound: Unbound,
}

realm_local! {
    static MAP: RefCell<Map> = RefCell::new(Map::default());
    static IMPORT_MAP: RefCell<ImportMap> = RefCell::new(ImportMap::default());
}

type Specifiers = Vec<(String, String)>;

thread_local! {
    /// URL prefixes a page serves from its own origin (`acde:window` `alias`): page-wide, so every realm of the page
    /// (the page's and its isolated worlds') loads them the same way.
    static URL_ALIASES: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
}

/// The schemes an alias may not take over: the web's own and the runtime's.
const UNALIASED: [&str; 9] = ["http", "https", "ws", "wss", "file", "data", "blob", "javascript", "acde"];

/// Makes URLs that start with `from` (`<scheme>://…`, a scheme of the app's own) load from `to` + the rest, `to` being a
/// URL of the page's origin `origin`. An alias for the same `from` replaces the earlier one.
pub fn add_url_alias(from: &str, to: &str, origin: &str) -> Result<(), String> {
    let scheme = from.split_once("://").map(|(scheme, _)| scheme.to_ascii_lowercase());
    let Some(scheme) = scheme
        .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c)) && s.starts_with(|c: char| c.is_ascii_alphabetic()))
    else {
        return Err(format!("alias: {from} does not start with <scheme>://"));
    };
    if UNALIASED.contains(&scheme.as_str()) {
        return Err(format!("alias: {scheme}: URLs are not the app's own to alias"));
    }
    if !to.starts_with(&format!("{origin}/")) {
        return Err(format!("alias: {to} is not a URL of this page's origin ({origin})"));
    }
    URL_ALIASES.with(|a| {
        let mut a = a.borrow_mut();
        a.retain(|(f, _)| f != from);
        a.push((from.to_owned(), to.to_owned()));
    });
    Ok(())
}

/// The page's aliases, `(from, to)`, as added.
pub fn url_aliases() -> Vec<(String, String)> {
    URL_ALIASES.with(|a| a.borrow().clone())
}

/// The URL `url` loads from under the page's aliases (the longest `from` it starts with), or None.
pub fn url_alias(url: &str) -> Option<String> {
    URL_ALIASES.with(|a| {
        a.borrow()
            .iter()
            .filter(|(from, _)| url.len() >= from.len() && url.is_char_boundary(from.len()) && url[..from.len()].eq_ignore_ascii_case(from))
            .max_by_key(|(from, _)| from.len())
            .map(|(from, to)| format!("{to}{}", &url[from.len()..]))
    })
}

#[derive(Default)]
struct ImportMap {
    imports: Specifiers,
    scopes: Vec<(String, Specifiers)>,
}

impl ImportMap {
    fn lookup(&self, key: &str, referrer: &str) -> Option<String> {
        let mut scopes: Vec<&(String, Specifiers)> = self.scopes.iter().filter(|(prefix, _)| referrer.starts_with(prefix.as_str())).collect();
        scopes.sort_by_key(|(prefix, _)| std::cmp::Reverse(prefix.len()));
        scopes.into_iter().map(|(_, map)| map).chain(std::iter::once(&self.imports)).find_map(|map| Self::find(map, key))
    }

    fn find(map: &Specifiers, key: &str) -> Option<String> {
        if let Some((_, to)) = map.iter().find(|(from, _)| from == key) {
            return Some(to.clone());
        }
        map.iter()
            .filter(|(from, to)| from.ends_with('/') && to.ends_with('/') && key.starts_with(from.as_str()))
            .max_by_key(|(from, _)| from.len())
            .map(|(from, to)| format!("{to}{}", &key[from.len()..]))
    }
}

pub fn add_import_map(imports: Specifiers, scopes: Vec<(String, Specifiers)>) {
    IMPORT_MAP.with(|m| {
        let mut m = m.borrow_mut();
        for (from, to) in imports {
            if !m.imports.iter().any(|(f, _)| *f == from) {
                m.imports.push((from, to));
            }
        }
        for (prefix, map) in scopes {
            match m.scopes.iter_mut().find(|(p, _)| *p == prefix) {
                Some((_, existing)) => existing.extend(map.into_iter().filter(|(f, _)| !existing.iter().any(|(e, _)| e == f)).collect::<Vec<_>>()),
                None => m.scopes.push((prefix, map)),
            }
        }
    });
}

pub fn url_like(specifier: &str) -> bool {
    specifier.starts_with("./") || specifier.starts_with("../") || specifier.starts_with('/') || url::Url::parse(specifier).is_ok()
}

fn mapped(loader: &dyn Loader, specifier: &str, referrer: &str) -> Result<String, String> {
    let key = if url_like(specifier) { loader.resolve(specifier, referrer)? } else { specifier.to_owned() };
    let url = match IMPORT_MAP.with(|m| m.borrow().lookup(&key, referrer)) {
        Some(found) => found,
        None if url_like(specifier) => key,
        None => loader.resolve(specifier, referrer)?,
    };
    Ok(url_alias(&url).unwrap_or(url))
}

pub fn set_loader(loader: Rc<dyn Loader>) {
    MAP.with(|m| m.borrow_mut().loader = Some(loader));
}

fn loader() -> Result<Rc<dyn Loader>, String> {
    MAP.with(|m| m.borrow().loader.clone()).ok_or_else(|| "libacde: no module loader in this isolate".to_owned())
}

pub const SCHEME: &str = "acde:";

const BOM: &[u8] = b"\xEF\xBB\xBF";

pub fn load_source_map(url: &str) -> Option<String> {
    loader().ok()?.load(url).ok()
}

pub fn define(scope: &mut v8::PinScope, url: &str, exports: v8::Local<v8::Object>) {
    let exports = v8::Global::new(scope, exports);
    MAP.with(|m| {
        let mut m = m.borrow_mut();
        m.by_url.remove(url);
        m.builtins.insert(url.to_owned(), exports);
    });
}

pub fn refuse(url: &str, reason: &str) {
    MAP.with(|m| {
        let mut m = m.borrow_mut();
        m.by_url.remove(url);
        m.builtins.remove(url);
        m.refused.insert(url.to_owned(), reason.to_owned());
    });
}

pub fn has_builtin(url: &str) -> bool {
    MAP.with(|m| m.borrow().builtins.contains_key(url))
}

fn builtin<'s>(scope: &mut v8::PinScope<'s, '_>, url: &str) -> Option<v8::Local<'s, v8::Object>> {
    MAP.with(|m| m.borrow().builtins.get(url).map(|g| v8::Local::new(scope, g)))
}

fn target(specifier: &str, referrer: &str) -> Result<String, String> {
    match specifier.starts_with(SCHEME) {
        true if has_builtin(specifier) => Ok(specifier.to_owned()),
        true => Err(MAP
            .with(|m| m.borrow().refused.get(specifier).cloned())
            .unwrap_or_else(|| format!("libacde: '{specifier}' is not given to {referrer} (the capabilities in its manifest)"))),
        false => mapped(&*loader()?, specifier, referrer),
    }
}

fn names<'s>(scope: &mut v8::PinScope<'s, '_>, exports: v8::Local<'s, v8::Object>) -> Vec<v8::Local<'s, v8::String>> {
    let Some(keys) = exports.get_own_property_names(scope, Default::default()) else {
        return Vec::new();
    };
    (0..keys.length()).filter_map(|i| keys.get_index(scope, i)?.to_string(scope)).collect()
}

fn synthetic<'s>(scope: &mut v8::PinScope<'s, '_>, url: &str, exports: v8::Local<'s, v8::Object>) -> Option<v8::Local<'s, v8::Module>> {
    let names = names(scope, exports);
    let name = v8::String::new(scope, url)?;
    let module = v8::Module::create_synthetic_module(scope, name, &names, evaluate_builtin);
    remember(scope, url, module);
    Some(module)
}

fn evaluate_builtin<'s>(context: v8::Local<'s, v8::Context>, module: v8::Local<v8::Module>) -> Option<v8::Local<'s, v8::Value>> {
    v8::callback_scope!(unsafe scope, context);
    let exports = realm::enter(realm::v8::of(context), || {
        let url = url_of(scope, module)?;
        builtin(scope, &url)
    })?;
    for name in names(scope, exports) {
        let value = exports.get(scope, name.into())?;
        module.set_synthetic_module_export(scope, name, value)?;
    }
    let resolver = v8::PromiseResolver::new(scope)?;
    let undefined = v8::undefined(scope);
    resolver.resolve(scope, undefined.into())?;
    Some(resolver.get_promise(scope).into())
}

fn remember(scope: &mut v8::PinScope, url: &str, module: v8::Local<v8::Module>) {
    let global = v8::Global::new(scope, module);
    MAP.with(|m| {
        let mut m = m.borrow_mut();
        m.by_url.insert(url.to_owned(), global.clone());
        m.by_hash.entry(module.get_identity_hash().get()).or_default().push((global, url.to_owned()));
    });
}

fn url_of(scope: &mut v8::PinScope, module: v8::Local<v8::Module>) -> Option<String> {
    let hash = module.get_identity_hash().get();
    MAP.with(|m| {
        let m = m.borrow();
        m.by_hash.get(&hash)?.iter().find(|(g, _)| v8::Local::new(scope, g) == module).map(|(_, url)| url.clone())
    })
}

fn cached<'s>(scope: &mut v8::PinScope<'s, '_>, url: &str) -> Option<v8::Local<'s, v8::Module>> {
    MAP.with(|m| m.borrow().by_url.get(url).map(|g| v8::Local::new(scope, g)))
}

fn engine() -> &'static str {
    static TAG: OnceLock<String> = OnceLock::new();
    TAG.get_or_init(|| format!("v8 {} {:08x}", v8::V8::get_version(), v8::script_compiler::cached_data_version_tag()))
}

struct Lookup {
    store: Arc<Store>,
    key: Key,
    payload: Option<Payload>,
    ms: f64,
}

fn lookup(kind: Kind, url: &str, text: &[u8]) -> Option<Lookup> {
    if text.len() < code_cache::MIN_SOURCE || url.starts_with("blob:") || url.starts_with("data:") {
        return None;
    }
    let store = code_cache::current()?;
    let started = Instant::now();
    let key = Key::new(kind, url, engine(), text);
    let payload = store.read(&key);
    Some(Lookup { store, key, payload, ms: crate::log::since_ms(started) })
}

const CONSUME: v8::script_compiler::CompileOptions = v8::script_compiler::CompileOptions::ConsumeCodeCache;
const NO_OPTIONS: v8::script_compiler::CompileOptions = v8::script_compiler::CompileOptions::NoCompileOptions;

fn source_of(
    text: v8::Local<v8::String>,
    origin: &v8::ScriptOrigin,
    lookup: Option<&Lookup>,
) -> (v8::script_compiler::Source, v8::script_compiler::CompileOptions) {
    match lookup.and_then(|lookup| lookup.payload.as_ref()) {
        Some(payload) => {
            let data = v8::script_compiler::CachedData::new(payload.bytes());
            (v8::script_compiler::Source::new_with_cached_data(text, Some(origin), data), CONSUME)
        }
        None => (v8::script_compiler::Source::new(text, Some(origin)), NO_OPTIONS),
    }
}

fn settled(
    scope: &mut v8::PinScope,
    lookup: Option<Lookup>,
    source: &v8::script_compiler::Source,
    url: &str,
    unbound: impl FnOnce(&mut v8::PinScope) -> Unbound,
) -> &'static str {
    let Some(Lookup { store, key, payload, .. }) = lookup else { return "off" };
    let rejected = source.get_cached_data().is_none_or(|data| data.rejected());
    let state = match (payload.is_some(), rejected) {
        (true, false) => return "hit",
        (true, true) => {
            store.reject(&key);
            "rejected"
        }
        (false, _) => "miss",
    };
    let owed = Owed { store, key, url: url.to_owned(), unbound: unbound(scope) };
    let first = MAP.with(|m| {
        let mut m = m.borrow_mut();
        m.owed.push(owed);
        m.owed.len() == 1
    });
    if first {
        crate::host::rt::current().delay(Duration::ZERO, |scope| produce_owed(scope));
    }
    state
}

pub fn produce_owed(scope: &mut v8::PinScope) {
    let owed = MAP.with(|m| std::mem::take(&mut m.borrow_mut().owed));
    for Owed { store, key, url, unbound } in owed {
        let started = Instant::now();
        let data = match unbound {
            Unbound::Module(unbound) => v8::Local::new(scope, unbound).create_code_cache(),
            Unbound::Classic(unbound) => v8::Local::new(scope, unbound).create_code_cache(),
        };
        let Some(data) = data else { continue };
        let bytes = data.to_vec();
        log::debug!(target: "perf::script", "{} cached {url} bytes={} ms={:.3}", crate::host::rt::web_name(), bytes.len(), crate::log::since_ms(started));
        store.write(&key, bytes);
    }
}

fn compile<'s>(scope: &mut v8::PinScope<'s, '_>, url: &str, source: &[u8], cacheable: bool) -> Option<v8::Local<'s, v8::Module>> {
    if let Some(module) = cached(scope, url) {
        return Some(module);
    }
    let started = Instant::now();
    let name = v8::String::new(scope, url)?;
    let text = crate::host::inspector::module_text(scope, url, source);
    let lookup = if cacheable { lookup(Kind::Module, url, &text) } else { None };
    let text = v8::String::new_from_utf8(scope, &text, v8::NewStringType::Normal)?;
    let origin = v8::ScriptOrigin::new(scope, name.into(), 0, 0, false, -1, None, false, false, true, None);
    let (mut source, options) = source_of(text, &origin, lookup.as_ref());
    let module = v8::script_compiler::compile_module2(scope, &mut source, options, v8::script_compiler::NoCacheReason::NoReason)?;
    let cache_ms = lookup.as_ref().map_or(0.0, |lookup| lookup.ms);
    let cache = settled(scope, lookup, &source, url, |scope| Unbound::Module(v8::Global::new(scope, module.get_unbound_module_script(scope))));
    let ms = crate::log::since_ms(started);
    log::debug!(target: "perf::script", "{} module {url} bytes={} cache={cache} cache_ms={cache_ms:.3} ms={ms:.3}", crate::host::rt::web_name(), text.length());
    remember(scope, url, module);
    Some(module)
}

fn compile_given<'s>(scope: &mut v8::PinScope<'s, '_>, url: &str, given: v8::Local<'s, v8::Value>, cacheable: bool) -> Option<v8::Local<'s, v8::Module>> {
    match bind::with_bytes(given, |bytes| compile(scope, url, bytes.strip_prefix(BOM).unwrap_or(bytes), cacheable)) {
        Some(module) => module,
        None => thrown(scope, Err(format!("libacde: module {url}: the module source is not UTF-8 bytes"))),
    }
}

pub fn compile_classic<'s>(scope: &mut v8::PinScope<'s, '_>, source: &[u8], url: &str) -> Option<v8::Local<'s, v8::Script>> {
    let started = Instant::now();
    let source = source.strip_prefix(BOM).unwrap_or(source);
    let lookup = lookup(Kind::Classic, url, source);
    let name = bind::string(scope, url);
    let text = v8::String::new_from_utf8(scope, source, v8::NewStringType::Normal)?;
    let origin = v8::ScriptOrigin::new(scope, name.into(), 0, 0, false, -1, None, false, false, false, None);
    let (mut compiled, options) = source_of(text, &origin, lookup.as_ref());
    let script = v8::script_compiler::compile(scope, &mut compiled, options, v8::script_compiler::NoCacheReason::NoReason)?;
    let cache = settled(scope, lookup, &compiled, url, |scope| Unbound::Classic(v8::Global::new(scope, script.get_unbound_script(scope))));
    log::debug!(target: "perf::script", "{} script {url} bytes={} cache={cache} ms={:.3}", crate::host::rt::web_name(), text.length(), crate::log::since_ms(started));
    Some(script)
}

fn compile_graph<'s>(scope: &mut v8::PinScope<'s, '_>, url: &str) -> Option<v8::Local<'s, v8::Module>> {
    if let Some(module) = cached(scope, url) {
        return Some(module);
    }
    if let Some(exports) = builtin(scope, url) {
        return synthetic(scope, url, exports);
    }
    let module = match url.starts_with("blob:") || url.starts_with("data:") {
        true => {
            let given = inline_source(scope, url)?;
            compile_given(scope, url, given, false)?
        }
        false => match loader().and_then(|loader| loader.load(url)) {
            Ok(source) => compile(scope, url, source.as_bytes(), true)?,
            // no local file: a page's own origin may have it from its app's backend, which the page's JS asks
            Err(error) if url.starts_with("http:") || url.starts_with("https:") || crate::host::schemes::is_app_url(url) => match served_source(scope, url)? {
                Some(given) => compile_given(scope, url, given, true)?,
                None => return thrown(scope, Err(error)),
            },
            Err(error) => return thrown(scope, Err(error)),
        },
    };
    imports(scope, module, url)?;
    Some(module)
}

fn imports(scope: &mut v8::PinScope, module: v8::Local<v8::Module>, url: &str) -> Option<()> {
    let requests = module.get_module_requests();
    for i in 0..requests.length() {
        let request = requests.get(scope, i)?;
        let request = v8::Local::<v8::ModuleRequest>::try_from(request).ok()?;
        let specifier = request.get_specifier().to_rust_string_lossy(scope);
        let target = refused(scope, &specifier, target(&specifier, url))?;
        compile_graph(scope, &target)?;
    }
    Some(())
}

fn resolve_callback<'s>(
    context: v8::Local<'s, v8::Context>,
    specifier: v8::Local<'s, v8::String>,
    _attributes: v8::Local<'s, v8::FixedArray>,
    referrer: v8::Local<'s, v8::Module>,
) -> Option<v8::Local<'s, v8::Module>> {
    v8::callback_scope!(unsafe scope, context);
    realm::enter(realm::v8::of(context), || {
        let specifier = specifier.to_rust_string_lossy(scope);
        let referrer = url_of(scope, referrer).unwrap_or_default();
        let target = refused(scope, &specifier, target(&specifier, &referrer))?;
        let module = cached(scope, &target);
        thrown(scope, module.ok_or_else(|| format!("libacde: module {target} was not loaded")))
    })
}

pub fn set_module_bytes(function: Option<v8::Global<v8::Function>>) {
    MAP.with(|m| m.borrow_mut().module_bytes = function);
}

fn inline_source<'s>(scope: &mut v8::PinScope<'s, '_>, url: &str) -> Option<v8::Local<'s, v8::Value>> {
    let Some(function) = MAP.with(|m| m.borrow().module_bytes.clone()) else {
        return thrown(scope, Err(format!("libacde: module {url}: this page reads no blob: or data: modules")));
    };
    let function = v8::Local::new(scope, function);
    let receiver = v8::undefined(scope).into();
    let arg = v8::String::new(scope, url)?.into();
    let source = function.call(scope, receiver, &[arg])?;
    if source.is_null_or_undefined() {
        return thrown(scope, Err(format!("libacde: module {url}: no such blob: or data: URL")));
    }
    Some(source)
}

/// The UTF-8 bytes the realm's module bytes function gives for `url`: `Some(None)` when it has none (or there is no such
/// function), `None` when it threw (the exception stays pending).
fn served_source<'s>(scope: &mut v8::PinScope<'s, '_>, url: &str) -> Option<Option<v8::Local<'s, v8::Value>>> {
    let Some(function) = MAP.with(|m| m.borrow().module_bytes.clone()) else { return Some(None) };
    let function = v8::Local::new(scope, function);
    let receiver = v8::undefined(scope).into();
    let arg = v8::String::new(scope, url)?.into();
    let source = function.call(scope, receiver, &[arg])?;
    Some((!source.is_null_or_undefined()).then_some(source))
}

fn thrown<T>(scope: &mut v8::PinScope, result: Result<T, String>) -> Option<T> {
    result.map_err(|e| crate::host::bind::throw_type_error(scope, &e)).ok()
}

fn refused<T>(scope: &mut v8::PinScope, specifier: &str, result: Result<T, String>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(message) => {
            let error = import_error(scope, specifier, &message);
            scope.throw_exception(error);
            None
        }
    }
}

pub(crate) fn refusal(message: &str) -> (&'static str, u32) {
    if message.contains("no longer running") { ("service_not_running", 503) } else { ("forbidden", 403) }
}

fn import_error<'s>(scope: &mut v8::PinScope<'s, '_>, specifier: &str, message: &str) -> v8::Local<'s, v8::Value> {
    let text = crate::host::bind::string(scope, message);
    let Some(module) = specifier.strip_prefix(SCHEME) else { return v8::Exception::type_error(scope, text) };
    let error = v8::Exception::error(scope, text);
    let Ok(object) = v8::Local::<v8::Object>::try_from(error) else { return error };
    let (code, status) = refusal(message);
    let fields = [("name", "AcdeError"), ("code", code), ("module", module)];
    for (key, value) in fields {
        let value = crate::host::bind::string(scope, value);
        crate::host::bind::set(scope, object, key, value.into());
    }
    let status = v8::Integer::new_from_unsigned(scope, status);
    crate::host::bind::set(scope, object, "status", status.into());
    error
}

fn link<'s>(scope: &mut v8::PinScope<'s, '_>, module: v8::Local<'s, v8::Module>) -> Option<v8::Local<'s, v8::Value>> {
    if module.get_status() == v8::ModuleStatus::Uninstantiated {
        module.instantiate_module(scope, resolve_callback)?;
    }
    module.evaluate(scope)
}

fn namespace_after<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    module: v8::Local<'s, v8::Module>,
    evaluation: v8::Local<'s, v8::Value>,
) -> Option<v8::Local<'s, v8::Promise>> {
    let namespace = module.get_module_namespace();
    let Ok(evaluation) = v8::Local::<v8::Promise>::try_from(evaluation) else {
        let resolver = v8::PromiseResolver::new(scope)?;
        resolver.resolve(scope, namespace);
        return Some(resolver.get_promise(scope));
    };
    let give = v8::Function::builder(|_: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue| {
        rv.set(args.data());
    })
    .data(namespace)
    .build(scope)?;
    evaluation.then(scope, give)
}

pub fn import<'s>(scope: &mut v8::PinScope<'s, '_>, url: &str) -> Option<v8::Local<'s, v8::Promise>> {
    let url = url_alias(url).unwrap_or_else(|| url.to_owned());
    evaluate(scope, &url, |tc| compile_graph(tc, &url))
}

pub fn run<'s>(scope: &mut v8::PinScope<'s, '_>, url: &str, source: &str) -> Option<v8::Local<'s, v8::Promise>> {
    evaluate(scope, url, |tc| {
        let module = compile(tc, url, source.as_bytes(), false)?;
        imports(tc, module, url)?;
        Some(module)
    })
}

fn evaluate<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    url: &str,
    compiled: impl for<'t> FnOnce(&mut v8::PinScope<'t, '_>) -> Option<v8::Local<'t, v8::Module>>,
) -> Option<v8::Local<'s, v8::Promise>> {
    let outcome = {
        v8::tc_scope!(let tc, scope);
        let done = compiled(tc).and_then(|module| {
            let started = Instant::now();
            let evaluation = link(tc, module)?;
            log::debug!(target: "perf::script", "{} evaluated {url} ms={:.3}", crate::host::rt::web_name(), crate::log::since_ms(started));
            Some((v8::Global::new(tc, module), v8::Global::new(tc, evaluation)))
        });
        match done {
            Some(done) => Ok(done),
            None => Err(tc.exception().map(|e| v8::Global::new(tc, e))),
        }
    };
    match outcome {
        Ok((module, evaluation)) => {
            let (module, evaluation) = (v8::Local::new(scope, module), v8::Local::new(scope, evaluation));
            namespace_after(scope, module, evaluation)
        }
        Err(exception) => {
            let exception = match exception {
                Some(e) => v8::Local::new(scope, e),
                None => v8::undefined(scope).into(),
            };
            let resolver = v8::PromiseResolver::new(scope)?;
            resolver.reject(scope, exception);
            Some(resolver.get_promise(scope))
        }
    }
}

pub fn dynamic_import<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    _options: v8::Local<'s, v8::Data>,
    resource: v8::Local<'s, v8::Value>,
    specifier: v8::Local<'s, v8::String>,
    _attributes: v8::Local<'s, v8::FixedArray>,
) -> Option<v8::Local<'s, v8::Promise>> {
    let specifier = specifier.to_rust_string_lossy(scope);
    let referrer = resource.to_rust_string_lossy(scope);
    realm::enter(realm::v8::here(scope), || match target(&specifier, &referrer) {
        Ok(url) => import(scope, &url),
        Err(e) => {
            let resolver = v8::PromiseResolver::new(scope)?;
            let error = import_error(scope, &specifier, &e);
            resolver.reject(scope, error);
            Some(resolver.get_promise(scope))
        }
    })
}

pub extern "C" fn import_meta(context: v8::Local<v8::Context>, module: v8::Local<v8::Module>, meta: v8::Local<v8::Object>) {
    v8::callback_scope!(unsafe scope, context);
    if let Some(url) = realm::enter(realm::v8::of(context), || url_of(scope, module)) {
        let key = v8::String::new(scope, "url").unwrap();
        let value = v8::String::new(scope, &url).unwrap();
        meta.create_data_property(scope, key.into(), value.into());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_refused_acde_module_is_forbidden_unless_its_service_stopped() {
        assert_eq!(super::refusal("libacde: 'acde:network' is not given to page.js (the capabilities in its manifest)"), ("forbidden", 403));
        assert_eq!(super::refusal("acde:desks: the service that provided it is no longer running"), ("service_not_running", 503));
    }

    #[test]
    fn an_alias_serves_an_app_scheme_from_the_page_origin_and_refuses_the_web_schemes() {
        let origin = "http://acde.local";
        let page = "http://acde.local/__acde_electron/protocol/vscode-file/~";
        super::add_url_alias("vscode-file://", page, origin).unwrap();
        assert_eq!(
            super::url_alias("vscode-file://vscode-app/out/a.js").as_deref(),
            Some("http://acde.local/__acde_electron/protocol/vscode-file/~vscode-app/out/a.js")
        );
        assert_eq!(super::url_alias("VSCODE-FILE://vscode-app/x").as_deref(), Some("http://acde.local/__acde_electron/protocol/vscode-file/~vscode-app/x"));
        super::add_url_alias("vscode-file://vscode-app/special/", "http://acde.local/special/", origin).unwrap();
        assert_eq!(super::url_alias("vscode-file://vscode-app/special/b.js").as_deref(), Some("http://acde.local/special/b.js"), "the longest prefix wins");
        assert_eq!(super::url_alias("http://acde.local/a.js"), None);
        for from in ["http://", "https://x/", "file:///", "acde://", "blob:", "nothing", "1x://"] {
            assert!(super::add_url_alias(from, page, origin).is_err(), "{from}");
        }
        assert!(super::add_url_alias("app://", "https://example.com/", origin).is_err(), "only to the page's own origin");
    }
}

#[cfg(test)]
mod code_cache_tests {
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::Ordering;

    use super::*;

    pub(super) const URL: &str = "http://acde.local/app.js";
    const SCRIPT_URL: &str = "http://acde.local/classic.js";

    pub(super) struct Scratch(PathBuf);

    impl Scratch {
        pub(super) fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("acde-code-cache-v8-{name}-{}", std::process::id()));
            _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }

        pub(super) fn store(&self) -> Arc<Store> {
            Store::open(self.0.clone(), code_cache::BOUND).expect("a private cache folder")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub(super) struct Memory(pub(super) String);

    impl Loader for Memory {
        fn resolve(&self, specifier: &str, referrer: &str) -> Result<String, String> {
            url::Url::parse(referrer).and_then(|base| base.join(specifier)).map(String::from).map_err(|e| e.to_string())
        }

        fn load(&self, url: &str) -> Result<String, String> {
            if url == URL { Ok(self.0.clone()) } else { Err(format!("no {url}")) }
        }
    }

    pub(super) fn source(answer: u32) -> String {
        let padding: String = (0..80).map(|i| format!("export function f{i}(n) {{ return n * {i} }}\n")).collect();
        format!("{padding}export const answer = (() => {{ let s = 0; for (const n of [1, 2, {answer}]) s += f1(n); return s }})();\n")
    }

    pub(super) fn engine_runs<T: Send + 'static>(work: impl FnOnce(&mut crate::host::rt::Runtime) -> T + Send + 'static) -> T {
        std::thread::spawn(move || {
            let mut runtime = crate::host::rt::Runtime::new(None, "code-cache", Arc::new(crate::host::platform::Headless));
            let out = work(&mut runtime);
            runtime.run_until(|| MAP.with(|m| m.borrow().owed.is_empty()));
            code_cache::flush();
            out
        })
        .join()
        .expect("the engine thread")
    }

    fn imported(store: &Arc<Store>, text: String) -> f64 {
        let store = store.clone();
        engine_runs(move |runtime| {
            code_cache::use_store(Some(store));
            set_loader(Rc::new(Memory(text)));
            runtime.task(|scope| {
                let promise = import(scope, URL).expect("a promise");
                scope.perform_microtask_checkpoint();
                assert_eq!(promise.state(), v8::PromiseState::Fulfilled, "the module ran");
                let namespace = v8::Local::<v8::Object>::try_from(promise.result(scope)).expect("its namespace");
                let key = bind::string(scope, "answer");
                namespace.get(scope, key.into()).and_then(|v| v.number_value(scope)).expect("answer")
            })
        })
    }

    fn counts(store: &Store) -> [u64; 4] {
        let stats = store.stats();
        [&stats.hits, &stats.misses, &stats.rejected, &stats.written].map(|n| n.load(Ordering::Relaxed))
    }

    fn file(scratch: &Scratch, kind: Kind, url: &str, text: &str) -> PathBuf {
        scratch.0.join(Key::new(kind, url, engine(), text.as_bytes()).file_name())
    }

    #[test]
    fn the_second_load_of_a_module_compiles_from_the_cache() {
        let scratch = Scratch::new("hit");
        let store = scratch.store();
        assert_eq!(imported(&store, source(3)), 6.0);
        assert_eq!(counts(&store), [0, 1, 0, 1], "a miss, then its code is written");
        assert!(file(&scratch, Kind::Module, URL, &source(3)).exists());
        assert_eq!(imported(&store, source(3)), 6.0);
        assert_eq!(counts(&store), [1, 1, 0, 1], "a hit, nothing written again");
    }

    #[test]
    fn an_edited_source_misses_and_replaces_the_entry() {
        let scratch = Scratch::new("edited");
        let store = scratch.store();
        assert_eq!(imported(&store, source(3)), 6.0);
        assert_eq!(source(3).len(), source(4).len(), "V8 itself would take the old code for a source of the same length");
        assert_eq!(imported(&store, source(4)), 7.0, "the edited source runs, not the cached old one");
        assert_eq!(counts(&store), [0, 2, 0, 2]);
        assert_eq!(imported(&store, source(4)), 7.0);
        assert_eq!(counts(&store), [1, 2, 0, 2]);
    }

    #[test]
    fn a_damaged_entry_is_dropped_and_the_page_still_runs() {
        let scratch = Scratch::new("damaged");
        let store = scratch.store();
        imported(&store, source(3));
        let path = file(&scratch, Kind::Module, URL, &source(3));
        let mut bytes = std::fs::read(&path).unwrap();
        let middle = bytes.len() - 64;
        bytes[middle] ^= 0xff;
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(imported(&store, source(3)), 6.0);
        assert_eq!(counts(&store), [0, 1, 1, 2], "rejected by its checksum, compiled from source and written anew");
        std::fs::write(&path, &bytes[..bytes.len() / 2]).unwrap();
        assert_eq!(imported(&store, source(3)), 6.0, "a partial file");
        assert_eq!(counts(&store), [0, 1, 2, 3]);
        assert_eq!(imported(&store, source(3)), 6.0);
        assert_eq!(counts(&store), [1, 1, 2, 3]);
    }

    #[test]
    fn code_the_engine_rejects_is_dropped_and_made_anew() {
        let scratch = Scratch::new("rejected");
        let store = scratch.store();
        imported(&store, source(3));
        let other = format!("{}\nexport const more = 1;\n", source(3));
        let cached = store.read(&Key::new(Kind::Module, URL, engine(), source(3).as_bytes())).expect("the first entry");
        store.write(&Key::new(Kind::Module, URL, engine(), other.as_bytes()), cached.bytes().to_vec());
        code_cache::flush();
        let before = counts(&store);
        assert_eq!(imported(&store, other.clone()), 6.0);
        let after = counts(&store);
        assert_eq!(
            [after[0] - before[0], after[2] - before[2], after[3] - before[3]],
            [1, 1, 1],
            "read past our checks, refused by V8 (another source's code): dropped and made anew"
        );
        assert_eq!(imported(&store, other), 6.0);
        assert_eq!(counts(&store)[0] - after[0], 1, "then a hit");
    }

    fn ran_classic(store: &Arc<Store>, text: &'static str) -> f64 {
        let store = store.clone();
        engine_runs(move |runtime| {
            code_cache::use_store(Some(store));
            runtime.task(|scope| {
                let script = compile_classic(scope, text.as_bytes(), SCRIPT_URL).expect("compiled");
                script.run(scope).and_then(|v| v.number_value(scope)).expect("a number")
            })
        })
    }

    #[test]
    fn a_classic_script_from_a_url_is_cached_too_and_inline_or_small_code_is_not() {
        static CLASSIC: std::sync::LazyLock<&'static str> = std::sync::LazyLock::new(|| {
            let padding: String = (0..80).map(|i| format!("function g{i}(n) {{ return n + {i} }}\n")).collect();
            Box::leak(format!("\u{feff}{padding}g1(41)\n").into_boxed_str())
        });
        let scratch = Scratch::new("classic");
        let store = scratch.store();
        assert_eq!(ran_classic(&store, &CLASSIC), 42.0);
        assert_eq!(ran_classic(&store, &CLASSIC), 42.0);
        assert_eq!(counts(&store), [1, 1, 0, 1]);
        assert!(file(&scratch, Kind::Classic, SCRIPT_URL, CLASSIC.trim_start_matches('\u{feff}')).exists(), "keyed by the text without its BOM");
        assert_eq!(ran_classic(&store, "40 + 2"), 42.0);
        let store_inline = store.clone();
        let inline = engine_runs(move |runtime| {
            code_cache::use_store(Some(store_inline));
            runtime.task(|scope| {
                let promise = run(scope, "http://acde.local/#inline-0", &source(3)).expect("a promise");
                scope.perform_microtask_checkpoint();
                promise.state() == v8::PromiseState::Fulfilled
            })
        });
        assert!(inline);
        assert_eq!(counts(&store), [1, 1, 0, 1], "a small script and an inline module leave the cache alone");
    }
}

#[cfg(test)]
mod live_edit_tests {
    use std::rc::Rc;
    use std::sync::Arc;

    use super::code_cache_tests::{Memory, Scratch, URL, engine_runs, source};
    use super::*;

    fn edited_f1(store: &Arc<Store>, text: String, edit: bool) -> f64 {
        let store = store.clone();
        engine_runs(move |runtime| {
            code_cache::use_store(Some(store));
            set_loader(Rc::new(Memory(text.clone())));
            let value = runtime.task(|scope| {
                crate::host::inspector::attach(scope, "live-edit");
                let promise = import(scope, URL).expect("a promise");
                scope.perform_microtask_checkpoint();
                let namespace = v8::Local::<v8::Object>::try_from(promise.result(scope)).expect("its namespace");
                if edit {
                    produce_owed(scope);
                    let changed = text.replace("f1(n) { return n * 1 }", "f1(n) { return n * 100 }");
                    crate::host::inspector::live_edit(scope, URL, &changed).expect("the edit applies");
                }
                let key = bind::string(scope, "f1");
                let f1 = v8::Local::<v8::Function>::try_from(namespace.get(scope, key.into()).unwrap()).unwrap();
                let two = v8::Number::new(scope, 2.0).into();
                let receiver = v8::undefined(scope).into();
                f1.call(scope, receiver, &[two]).and_then(|v| v.number_value(scope)).unwrap()
            });
            crate::host::inspector::stop();
            value
        })
    }

    #[test]
    fn live_edit_finds_a_module_compiled_before_the_debugger_was_on_and_one_from_the_cache() {
        let scratch = Scratch::new("live-edit");
        let store = scratch.store();
        assert_eq!(edited_f1(&store, source(3), true), 200.0, "compiled from source, edited");
        assert_eq!(edited_f1(&store, source(3), false), 2.0, "the cache holds the code as it was before the edit");
        assert_eq!(edited_f1(&store, source(3), true), 200.0, "deserialized from the cache, edited");
        assert_eq!(store.stats().hits.load(std::sync::atomic::Ordering::Relaxed), 2);
    }
}

#[cfg(test)]
mod live_edit_behavior {
    use std::rc::Rc;

    use super::code_cache_tests::{Memory, URL, engine_runs};
    use super::*;

    const ORIGINAL: &str = r#"
export let calls = 0;
export function make(start) {
    let captured = start;
    return function handler(step) {
        calls++;
        captured += step;
        return captured + 1;
    };
}
globalThis.savedHandler = make(10);
globalThis.registeredHandler = globalThis.savedHandler;
globalThis.editSession = {};
"#;

    #[test]
    fn editing_a_module_updates_a_registered_closure_without_resetting_state() {
        engine_runs(|runtime| {
            set_loader(Rc::new(Memory(ORIGINAL.to_owned())));
            runtime.task(|scope| {
                crate::host::inspector::attach(scope, "closure-live-edit");
                let promise = import(scope, URL).expect("an import promise");
                scope.perform_microtask_checkpoint();
                assert_eq!(promise.state(), v8::PromiseState::Fulfilled);
                let namespace = v8::Local::<v8::Object>::try_from(promise.result(scope)).unwrap();
                let evaluate = |scope: &mut v8::PinScope, js| bind::run_script(scope, js, "assert.js").and_then(|value| value.number_value(scope)).unwrap();
                assert_eq!(evaluate(scope, "globalThis.savedHandler(2)"), 13.0);
                let make_key = bind::string(scope, "make");
                let script = namespace.get(scope, make_key.into()).unwrap();
                let make = v8::Local::<v8::Function>::try_from(script).unwrap();
                let script_id = make.script_id();

                let broken = ORIGINAL.replace("captured + 1;", "captured + ;");
                assert!(crate::host::inspector::live_edit(scope, URL, &broken).unwrap_err().contains("compile error"));
                assert_eq!(evaluate(scope, "globalThis.savedHandler(2)"), 15.0);

                let update = ORIGINAL.replace("captured + 1;", "captured + 100;");
                crate::host::inspector::live_edit(scope, URL, &update).expect("an edit inside the existing closure applies");
                assert_eq!(evaluate(scope, "globalThis.registeredHandler(2)"), 116.0);
                assert_eq!(evaluate(scope, "Number(globalThis.registeredHandler === globalThis.savedHandler)"), 1.0);
                assert_eq!(make.script_id(), script_id);
                let key = bind::string(scope, "calls");
                assert_eq!(namespace.get(scope, key.into()).unwrap().number_value(scope), Some(3.0));

                let top_level = update.replace("calls = 0;", "calls = 42;");
                assert!(crate::host::inspector::live_edit(scope, URL, &top_level).is_err());
                assert_eq!(evaluate(scope, "globalThis.savedHandler(1)"), 117.0);
            });
            crate::host::inspector::stop();
        });
    }

    #[test]
    fn live_edit_keeps_import_meta_in_previously_registered_expression_and_async_functions() {
        const MODULE: &str = r#"
export const url = import.meta.url;
const inner = (factor) => (n) => ({answer: factor * n, meta: import.meta});
export const registered = inner(2);
export async function later(n) {
    await Promise.resolve();
    return n + 1;
}
globalThis.sameModule = (n) => registered(n).meta === import.meta;
globalThis.getAnswer = (n) => registered(n).answer;
"#;
        engine_runs(|runtime| {
            use crate::host::inspector::{attach, live_edit, stop};

            set_loader(Rc::new(Memory(MODULE.to_owned())));
            runtime.task(|scope| {
                attach(scope, "meta-live-edit");
                let promise = import(scope, URL).unwrap();
                scope.perform_microtask_checkpoint();
                assert_eq!(promise.state(), v8::PromiseState::Fulfilled);
                let namespace = v8::Local::<v8::Object>::try_from(promise.result(scope)).unwrap();
                let value = |scope: &mut v8::PinScope, js| bind::run_script(scope, js, "assert.js").unwrap().number_value(scope).unwrap();
                assert_eq!(value(scope, "globalThis.getAnswer(3)"), 6.0);
                let update = MODULE
                    .replace("factor * n,", "factor * n + 10,")
                    .replace("return n + 1;", "const imported = await import('./app.js'); return n + 20 + Number(imported.url === import.meta.url);");
                live_edit(scope, URL, &update).expect("replace the arrow and async function bodies");
                assert_eq!(value(scope, "globalThis.getAnswer(3)"), 16.0);
                assert_eq!(value(scope, "Number(globalThis.sameModule(3))"), 1.0);
                let key = bind::string(scope, "later");
                let function = v8::Local::<v8::Function>::try_from(namespace.get(scope, key.into()).unwrap()).unwrap();
                let receiver = v8::undefined(scope).into();
                let three = v8::Number::new(scope, 3.0).into();
                let later = v8::Local::<v8::Promise>::try_from(function.call(scope, receiver, &[three]).unwrap()).unwrap();
                scope.perform_microtask_checkpoint();
                assert_eq!(later.result(scope).number_value(scope), Some(24.0));
                live_edit(scope, URL, MODULE).expect("restore the same bodies on the same session");
                assert_eq!(value(scope, "globalThis.getAnswer(3)"), 6.0);
            });
            stop();
        });
    }

    #[test]
    fn live_edit_over_cdp_keeps_the_module_and_pauses_in_the_new_code() {
        use std::sync::mpsc::{Receiver, channel};
        use std::time::Instant;

        use serde_json::{Value, json};

        fn next(rx: &Receiver<Value>, wanted: impl Fn(&Value) -> bool) -> Option<Value> {
            let deadline = Instant::now() + Duration::from_secs(4);
            loop {
                let event = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).ok()?;
                if wanted(&event) {
                    return Some(event);
                }
            }
        }

        engine_runs(|runtime| {
            use crate::host::inspector::{attach, dispatch_posted, remote, stop};

            set_loader(Rc::new(Memory(ORIGINAL.to_owned())));
            let script_id = runtime.task(|scope| {
                attach(scope, "cdp-live-edit");
                let promise = import(scope, URL).unwrap();
                scope.perform_microtask_checkpoint();
                assert_eq!(promise.state(), v8::PromiseState::Fulfilled);
                let namespace = v8::Local::<v8::Object>::try_from(promise.result(scope)).unwrap();
                let key = bind::string(scope, "make");
                let make = v8::Local::<v8::Function>::try_from(namespace.get(scope, key.into()).unwrap()).unwrap();
                make.script_id().to_string()
            });
            let remote = remote().unwrap();
            let (tx, rx) = channel::<Value>();
            let session = remote.connect(Arc::new(move |text| _ = tx.send(serde_json::from_str(&text).unwrap())));
            let request = |id, method, params| json!({ "id": id, "method": method, "params": params }).to_string();
            let send = |runtime: &mut crate::host::rt::Runtime, id, method, params| {
                remote.send(session, request(id, method, params));
                runtime.task(dispatch_posted);
                next(&rx, |event| event["id"] == id).expect("a CDP reply")
            };
            send(runtime, 1, "Debugger.enable", json!({}));
            let update = ORIGINAL.replace("captured + 1;", "captured + 200;");
            let edit = "Debugger.setScriptSource";
            let get = "Debugger.getScriptSource";
            let preview = send(runtime, 2, edit, json!({"scriptId": script_id, "scriptSource": update, "dryRun": true}));
            assert_eq!(preview["result"]["status"], "Ok", "{preview}");
            let original = send(runtime, 3, get, json!({"scriptId": script_id}));
            assert_eq!(original["result"]["scriptSource"], ORIGINAL, "{original}");
            let applied = send(runtime, 4, edit, json!({"scriptId": script_id, "scriptSource": update}));
            assert_eq!(applied["result"]["status"], "Ok", "{applied}");
            let read = send(runtime, 5, get, json!({"scriptId": script_id}));
            assert_eq!(read["result"]["scriptSource"], update);
            let line = update.lines().position(|line| line.contains("return captured")).unwrap();
            let breakpoint = send(runtime, 6, "Debugger.setBreakpointByUrl", json!({"url": URL, "lineNumber": line}));
            assert!(breakpoint["result"]["breakpointId"].is_string(), "{breakpoint}");

            let driving = remote.clone();
            let paused_script_id = script_id.clone();
            let driver = std::thread::spawn(move || {
                let result = (|| {
                    let pause = next(&rx, |event| event["method"] == "Debugger.paused")?;
                    let frame = &pause["params"]["callFrames"][0];
                    let expression = json!({"id":7, "method":"Debugger.evaluateOnCallFrame",
                        "params":{"callFrameId":frame["callFrameId"],"expression":"captured"}});
                    driving.send(session, expression.to_string());
                    let value = next(&rx, |event| event["id"] == 7)?["result"]["result"]["value"].clone();
                    driving.send(
                        session,
                        json!({"id":8,"method":"Debugger.setScriptSource",
                        "params":{"scriptId":paused_script_id,"scriptSource":ORIGINAL}})
                        .to_string(),
                    );
                    let blocked = next(&rx, |event| event["id"] == 8)?["result"]["status"].clone();
                    Some((frame["location"].clone(), value, blocked))
                })();
                driving.disconnect(session);
                result
            });
            let value = runtime.task(|scope| bind::run_script(scope, "globalThis.registeredHandler(2)", "assert.js").and_then(|v| v.number_value(scope)));
            let (location, captured, blocked) = driver.join().unwrap().expect("breakpoint in the edited function stopped and responded");
            assert_eq!(value, Some(212.0));
            assert_eq!(captured, 12);
            assert_eq!(blocked, "BlockedByActiveFunction");
            assert_eq!(location["lineNumber"], line);
            assert_ne!(location["scriptId"], script_id);
            stop();
        });
    }
}

#[cfg(test)]
mod cdp_compat {
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Instant;

    use serde_json::{Value, json};

    use super::code_cache_tests::{Memory, URL, engine_runs};
    use super::*;

    fn next(rx: &Receiver<Value>, time: Duration, wanted: impl Fn(&Value) -> bool) -> Option<Value> {
        let deadline = Instant::now() + time;
        loop {
            let event = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).ok()?;
            if wanted(&event) {
                return Some(event);
            }
        }
    }

    fn probe(source: &str, prepare: &str, replacement: &str, call: &str, breakpoint: bool, remove: bool) -> Value {
        let source = source.to_owned();
        let prepare = prepare.to_owned();
        let replacement = replacement.to_owned();
        let call = call.to_owned();
        engine_runs(move |runtime| {
            use crate::host::inspector::{attach, dispatch_posted, remote, stop};
            set_loader(Rc::new(Memory(source.clone())));
            let script_id = runtime.task(|scope| {
                attach(scope, "cdp-compat");
                let promise = import(scope, URL).unwrap();
                scope.perform_microtask_checkpoint();
                assert_eq!(promise.state(), v8::PromiseState::Fulfilled);
                assert!(bind::run_script(scope, &prepare, "prepare.js").is_some());
                let namespace = v8::Local::<v8::Object>::try_from(promise.result(scope)).unwrap();
                let key = bind::string(scope, "entry");
                let entry = v8::Local::<v8::Function>::try_from(namespace.get(scope, key.into()).unwrap()).unwrap();
                entry.script_id().to_string()
            });
            let remote = remote().unwrap();
            let (tx, rx) = channel::<Value>();
            let session = remote.connect(Arc::new(move |text| _ = tx.send(serde_json::from_str(&text).unwrap())));
            let send = |runtime: &mut crate::host::rt::Runtime, id, method, params| {
                remote.send(session, json!({"id":id,"method":method,"params":params}).to_string());
                runtime.task(dispatch_posted);
                next(&rx, Duration::from_secs(2), |event| event["id"] == id).expect("a CDP reply")
            };
            send(runtime, 1, "Debugger.enable", json!({}));
            let breakpoint_id = if breakpoint {
                let line = source.lines().position(|line| line.contains("return n")).unwrap();
                let result = send(runtime, 2, "Debugger.setBreakpoint", json!({"location":{"scriptId":script_id,"lineNumber":line}}));
                let id = result["result"]["breakpointId"].as_str().expect("a breakpoint").to_owned();
                Some(id)
            } else {
                None
            };
            let update = if replacement.is_empty() {
                Value::Null
            } else {
                send(runtime, 3, "Debugger.setScriptSource", json!({"scriptId":script_id,"scriptSource":replacement}))
            };
            if remove && let Some(id) = &breakpoint_id {
                send(runtime, 4, "Debugger.removeBreakpoint", json!({"breakpointId":id}));
            }
            let driving = remote.clone();
            let driver = breakpoint.then(|| {
                std::thread::spawn(move || {
                    let wait = if remove { Duration::from_millis(250) } else { Duration::from_secs(4) };
                    let pause = next(&rx, wait, |event| event["method"] == "Debugger.paused");
                    driving.disconnect(session);
                    pause.map(|pause| pause["params"]["callFrames"][0]["location"].clone())
                })
            });
            let output = runtime.task(|scope| bind::run_script(scope, &call, "call.js").unwrap().to_rust_string_lossy(scope));
            let location = driver.and_then(|driver| driver.join().unwrap());
            remote.disconnect(session);
            stop();
            json!({"update":update,"result":output,"location":location,"originalScript":script_id})
        })
    }

    #[test]
    fn script_id_breakpoints_follow_edits_and_can_be_removed() {
        let source = "export function entry(n) {\n  return n + 1;\n}\nglobalThis.entry = entry;\n";
        let update = source.replace("n + 1", "n + 100");
        let kept = probe(source, "", &update, "entry(2)", true, false);
        assert_eq!(kept["update"]["result"]["status"], "Ok", "{kept}");
        assert_eq!(kept["result"], "102", "{kept}");
        assert_eq!(kept["location"]["lineNumber"], 1, "{kept}");
        assert_ne!(kept["location"]["scriptId"], kept["originalScript"], "{kept}");

        let removed = probe(source, "", &update, "entry(2)", true, true);
        assert_eq!(removed["update"]["result"]["status"], "Ok", "{removed}");
        assert_eq!(removed["result"], "102", "{removed}");
        assert!(removed["location"].is_null(), "{removed}");
    }

    #[test]
    fn a_line_only_breakpoint_stops_in_the_module_before_an_edit() {
        let source = "export function entry(n) { return n + 1; }\nglobalThis.entry = entry;\n";
        let kept = probe(source, "", "", "entry(2)", true, false);
        assert_eq!(kept["result"], "3", "{kept}");
        assert_eq!(kept["location"]["scriptId"], kept["originalScript"], "{kept}");
        assert_eq!(kept["location"]["lineNumber"], 0, "{kept}");
        let removed = probe(source, "", "", "entry(2)", true, true);
        assert_eq!(removed["result"], "3", "{removed}");
        assert!(removed["location"].is_null(), "{removed}");
    }

    #[test]
    fn a_generator_can_be_edited_until_a_reachable_iterator_exists() {
        let generator = "export function* entry(n) {\n  yield n;\n  yield n + 1;\n}\nglobalThis.entry = entry;\n\
                         globalThis.other = function*() { yield 0 };\n";
        let update = generator.replace("n + 1", "n + 100");
        for (prepare, call, status, expected) in [
            ("", "[...entry(2)].join(',')", "Ok", "2,102"),
            ("globalThis.iterator = entry(2)", "[...iterator].join(',')", "BlockedByActiveGenerator", "2,3"),
            ("globalThis.iterator = entry(2); iterator.next()", "[...iterator].join(',')", "BlockedByActiveGenerator", "3"),
            ("globalThis.iterator = entry(2); iterator.return()", "[...entry(2)].join(',')", "Ok", "2,102"),
            ("globalThis.iterator = other(); iterator.next()", "[...entry(2)].join(',')", "Ok", "2,102"),
        ] {
            let actual = probe(generator, prepare, &update, call, false, false);
            assert_eq!(actual["update"]["result"]["status"], status, "{actual}");
            assert_eq!(actual["result"], expected, "{actual}");
        }
    }

    #[test]
    fn adding_an_inner_function_does_not_rebind_existing_callbacks() {
        let source = "export function entry(n) { return n + 1; }\nexport function keep(n) { return n + 9; }\nObject.assign(globalThis, { entry, keep });\n";
        let edit = source.replace("return n + 1;", "const twice = x => x * 2; return twice(n) + 1;");
        let actual = probe(source, "globalThis.before = keep", &edit, "[entry(2), keep(2), Number(before === keep)].join(',')", false, false);
        assert_eq!(actual["update"]["result"]["status"], "Ok", "{actual}");
        assert_eq!(actual["result"], "5,11,1", "{actual}");
    }

    #[test]
    fn edited_generator_methods_keep_their_super_receiver() {
        let source = "const base = { get value(){return this.stored}, set value(n){this.stored=n}, mult(n){return this.stored*n} };\n\
                      const target = { __proto__: base, stored:2, *run(n){ super.value=super.value+1; yield super.mult(n); } };\n\
                      export const entry=target.run; globalThis.entry=target.run.bind(target);\n";
        let edit = source.replace("yield super.mult(n);", "yield super.mult(n) + 100;");
        let actual = probe(source, "", &edit, "[...entry(2)].join(',')", false, false);
        assert_eq!(actual["update"]["result"]["status"], "Ok", "{actual}");
        assert_eq!(actual["result"], "106", "{actual}");
    }

    #[test]
    fn mapped_typescript_breakpoints_pause_and_remove_in_original_and_edited_code() {
        use std::cell::Cell;
        use std::sync::Mutex;

        use base64::Engine;
        use serde_json::{Value, json};

        const BEFORE: &str = include_str!("../../tests/fixtures/live-edit/before/app.js");
        const AFTER: &str = include_str!("../../tests/fixtures/live-edit/after/app.js");
        const BEFORE_MAP: &str = include_str!("../../tests/fixtures/live-edit/before/app.js.map");
        const AFTER_MAP: &str = include_str!("../../tests/fixtures/live-edit/after/app.js.map");

        struct Bundle {
            edited: Rc<Cell<bool>>,
        }

        impl Loader for Bundle {
            fn resolve(&self, specifier: &str, referrer: &str) -> Result<String, String> {
                Memory(String::new()).resolve(specifier, referrer)
            }

            fn load(&self, url: &str) -> Result<String, String> {
                match (url, self.edited.get()) {
                    (URL, true) => Ok(AFTER.into()),
                    (URL, false) => Ok(BEFORE.into()),
                    ("http://acde.local/app.js.map", true) => Ok(AFTER_MAP.into()),
                    ("http://acde.local/app.js.map", false) => Ok(BEFORE_MAP.into()),
                    _ => Err(format!("no {url}")),
                }
            }
        }

        engine_runs(|runtime| {
            use crate::host::inspector::{attach, dispatch_posted, remote, stop};

            let edited = Rc::new(Cell::new(false));
            set_loader(Rc::new(Bundle { edited: edited.clone() }));
            runtime.task(|scope| {
                attach(scope, "mapped-live-edit");
                let promise = import(scope, URL).unwrap();
                scope.perform_microtask_checkpoint();
                assert_eq!(promise.state(), v8::PromiseState::Fulfilled);
            });
            let remote = remote().unwrap();
            let scripts = Arc::new(Mutex::new(Vec::<Value>::new()));
            let parsed = scripts.clone();
            let (tx, rx) = channel::<Value>();
            let rx = Arc::new(Mutex::new(rx));
            let session = remote.connect(Arc::new(move |text| {
                let event: Value = serde_json::from_str(&text).unwrap();
                if event["method"] == "Debugger.scriptParsed" && event["params"]["url"] == URL {
                    parsed.lock().unwrap().push(event["params"].clone());
                }
                _ = tx.send(event);
            }));
            let id = Cell::new(0);
            let send = |runtime: &mut crate::host::rt::Runtime, method, params| {
                let request = id.get() + 1;
                id.set(request);
                remote.send(session, json!({"id":request,"method":method,"params":params}).to_string());
                runtime.task(dispatch_posted);
                next(&rx.lock().unwrap(), Duration::from_secs(4), |event| event["id"] == request).unwrap()
            };
            let run = |runtime: &mut crate::host::rt::Runtime| {
                runtime.task(|scope| bind::run_script(scope, "liveEntry({count: 2})", "assert.js").unwrap().number_value(scope).unwrap())
            };
            send(runtime, "Debugger.enable", json!({}));

            let original = scripts.lock().unwrap().last().unwrap().clone();
            for (which, expected) in [(0, 3.0), (1, 102.0)] {
                if which == 1 {
                    edited.set(true);
                    let edit = send(runtime, "Debugger.setScriptSource", json!({"scriptId":original["scriptId"],"scriptSource":AFTER}));
                    assert_eq!(edit["result"]["status"], "Ok", "{edit}");
                    assert_eq!(run(runtime), expected, "run the replacement and compile its eval script in the same module session");
                }

                let parsed = scripts.lock().unwrap().last().unwrap().clone();
                let script_id = parsed["scriptId"].as_str().unwrap();
                let advertised = parsed["sourceMapURL"].as_str().expect("V8 reported a source map");
                let map = if let Some(encoded) = advertised.strip_prefix("data:application/json;base64,") {
                    sourcemap::SourceMap::from_slice(&base64::engine::general_purpose::STANDARD.decode(encoded).unwrap()).unwrap()
                } else {
                    assert_eq!(advertised, "app.js.map");
                    sourcemap::SourceMap::from_slice((if which == 0 { BEFORE_MAP } else { AFTER_MAP }).as_bytes()).unwrap()
                };
                let locations = send(runtime, "Debugger.getPossibleBreakpoints", json!({"start":{"scriptId":script_id,"lineNumber":0,"columnNumber":0}}));
                let authored = |location: &Value| {
                    map.lookup_token(location["lineNumber"].as_u64()? as u32, location["columnNumber"].as_u64()? as u32)
                        .filter(|token| token.get_source().is_some_and(|url| url.ends_with("source.ts")))
                };
                let location = locations["result"]["locations"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|location| location.get("type").is_none() && authored(location).is_some_and(|token| token.get_src_line() == 2))
                    .unwrap_or_else(|| {
                        let tokens =
                            map.tokens().map(|t| (t.get_dst_line(), t.get_dst_col(), t.get_src_line(), t.get_src_col(), t.get_source())).collect::<Vec<_>>();
                        panic!("the authored TypeScript calculation is breakable: {locations} {tokens:?}");
                    });
                let token = authored(location).unwrap();
                let requested = (token.get_src_line(), token.get_src_col());
                assert!(map.tokens().any(|token| (token.get_src_line(), token.get_src_col()) == (2, 32)));
                let contents = token.get_source_view().unwrap().source();
                assert!(contents.contains(if which == 0 { "count + 1;" } else { "count + 100;" }), "{contents}");
                let breakpoint = send(
                    runtime,
                    "Debugger.setBreakpoint",
                    json!({"location":{
                        "scriptId":script_id,"lineNumber":location["lineNumber"],"columnNumber":location["columnNumber"]
                    }}),
                );
                let breakpoint_id = breakpoint["result"]["breakpointId"].as_str().expect("a raw breakpoint for the mapped TS location").to_owned();

                let driving = remote.clone();
                let events = rx.clone();
                let driver = std::thread::spawn(move || {
                    let pause = next(&events.lock().unwrap(), Duration::from_secs(3), |event| event["method"] == "Debugger.paused");
                    if pause.is_some() {
                        driving.send(session, r#"{"id":100,"method":"Debugger.resume","params":{}}"#.to_owned());
                    } else {
                        driving.disconnect(session);
                    }
                    pause
                });
                assert_eq!(run(runtime), expected);
                let pause =
                    driver.join().unwrap().unwrap_or_else(|| panic!("the mapped breakpoint actually paused execution for revision {which}: {breakpoint}"));
                let location = &pause["params"]["callFrames"][0]["location"];
                let actual = scripts.lock().unwrap().iter().find(|script| script["scriptId"] == location["scriptId"]).cloned().unwrap();
                assert_eq!(actual["sourceMapURL"], advertised);
                let token = authored(location).unwrap();
                assert_eq!((token.get_src_line(), token.get_src_col()), requested);
                send(runtime, "Debugger.removeBreakpoint", json!({"breakpointId":breakpoint_id}));

                let driving = remote.clone();
                let events = rx.clone();
                let driver = std::thread::spawn(move || {
                    let pause = next(&events.lock().unwrap(), Duration::from_millis(150), |event| event["method"] == "Debugger.paused");
                    if pause.is_some() {
                        driving.disconnect(session);
                    }
                    pause
                });
                assert_eq!(run(runtime), expected);
                assert!(driver.join().unwrap().is_none(), "the removed mapped breakpoint no longer pauses");
            }
            remote.disconnect(session);
            runtime.task(dispatch_posted);
            stop();
        });
    }
}
