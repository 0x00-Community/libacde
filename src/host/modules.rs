use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use crate::host::bind;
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

fn builtin<'s>(scope: &mut v8::PinScope<'s, '_>, url: &str) -> Option<v8::Local<'s, v8::Object>> {
    MAP.with(|m| m.borrow().builtins.get(url).map(|g| v8::Local::new(scope, g)))
}

fn target(specifier: &str, referrer: &str) -> Result<String, String> {
    match specifier.starts_with(SCHEME) {
        true if MAP.with(|m| m.borrow().builtins.contains_key(specifier)) => Ok(specifier.to_owned()),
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
    Some(v8::undefined(scope).into())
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

fn compile<'s>(scope: &mut v8::PinScope<'s, '_>, url: &str, source: &[u8]) -> Option<v8::Local<'s, v8::Module>> {
    if let Some(module) = cached(scope, url) {
        return Some(module);
    }
    let started = Instant::now();
    let name = v8::String::new(scope, url)?;
    let text = crate::host::inspector::module_text(url, source);
    let text = v8::String::new_from_utf8(scope, &text, v8::NewStringType::Normal)?;
    let origin = v8::ScriptOrigin::new(scope, name.into(), 0, 0, false, -1, None, false, false, true, None);
    let mut source = v8::script_compiler::Source::new(text, Some(&origin));
    let module = v8::script_compiler::compile_module(scope, &mut source)?;
    log::debug!(target: "perf::script", "{} module {url} bytes={} ms={:.3}", crate::host::rt::web_name(), text.length(), crate::log::since_ms(started));
    remember(scope, url, module);
    Some(module)
}

fn compile_given<'s>(scope: &mut v8::PinScope<'s, '_>, url: &str, given: v8::Local<'s, v8::Value>) -> Option<v8::Local<'s, v8::Module>> {
    match bind::with_bytes(given, |bytes| compile(scope, url, bytes.strip_prefix(BOM).unwrap_or(bytes))) {
        Some(module) => module,
        None => thrown(scope, Err(format!("libacde: module {url}: the module source is not UTF-8 bytes"))),
    }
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
            compile_given(scope, url, given)?
        }
        false => match loader().and_then(|loader| loader.load(url)) {
            Ok(source) => compile(scope, url, source.as_bytes())?,
            // no local file: a page's own origin may have it from its app's backend, which the page's JS asks
            Err(error) if url.starts_with("http:") || url.starts_with("https:") => match served_source(scope, url)? {
                Some(given) => compile_given(scope, url, given)?,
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
    evaluate(scope, |tc| compile_graph(tc, &url))
}

pub fn run<'s>(scope: &mut v8::PinScope<'s, '_>, url: &str, source: &str) -> Option<v8::Local<'s, v8::Promise>> {
    evaluate(scope, |tc| {
        let module = compile(tc, url, source.as_bytes())?;
        imports(tc, module, url)?;
        Some(module)
    })
}

fn evaluate<'s>(
    scope: &mut v8::PinScope<'s, '_>,
    compiled: impl for<'t> FnOnce(&mut v8::PinScope<'t, '_>) -> Option<v8::Local<'t, v8::Module>>,
) -> Option<v8::Local<'s, v8::Promise>> {
    let outcome = {
        v8::tc_scope!(let tc, scope);
        let done = compiled(tc).and_then(|module| {
            let evaluation = link(tc, module)?;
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
