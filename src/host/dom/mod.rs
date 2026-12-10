use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::render::Dom;

pub(crate) mod natives;
pub(crate) mod offscreen;
pub(crate) mod surface;

use crate::host::bind;
use crate::host::binding::{Callback, Error, ErrorKind, Value};
use crate::host::modules::Loader;
use crate::host::realm::{self, realm_local};

const ORIGIN: &str = "http://acde.local";

realm_local! {
    static DOC: RefCell<Option<(crate::render::Document, Dom)>> = const { RefCell::new(None) };
}

pub fn with_dom<R>(f: impl FnOnce(&Dom) -> R) -> Option<R> {
    DOC.with(|d| d.borrow().as_ref().map(|(_, dom)| f(dom)))
}

pub fn render_handle() -> Option<crate::render::RenderHandle> {
    DOC.with(|d| d.borrow().as_ref().map(|(document, _)| document.handle()))
}

#[derive(Default)]
struct Assets(Vec<crate::render::Resource>);

impl Assets {
    fn file(&self, url: &str, map: bool) -> Option<PathBuf> {
        let parsed = url::Url::parse(url).ok()?;
        if parsed.origin().ascii_serialization() != ORIGIN {
            return None;
        }
        let path = parsed.path();
        if !map && let Some(file) = crate::render::system_file(path) {
            return Some(file);
        }
        let (name, dirs) = self.0.iter().filter_map(|r| Some((path.strip_prefix(r.prefix.as_str())?, &r.dirs))).min_by_key(|(name, _)| name.len())?;
        if name.ends_with(".map") != map {
            return None;
        }
        crate::render::resource_file(dirs, name)
    }
}

realm_local! {
    static ASSETS: RefCell<Assets> = RefCell::default();
}

pub fn resources() -> Vec<crate::render::Resource> {
    ASSETS.with(|a| a.borrow().0.clone())
}

fn resources_of(given: Option<serde_json::Value>) -> Vec<crate::render::Resource> {
    let list = given.as_ref().and_then(serde_json::Value::as_array).cloned().unwrap_or_default();
    let strings = |v: &serde_json::Value| v.as_array().map(|l| l.iter().filter_map(|d| d.as_str().map(str::to_owned)).collect()).unwrap_or_default();
    list.iter().map(|r| crate::render::Resource { prefix: r["prefix"].as_str().unwrap_or_default().to_owned(), dirs: strings(&r["dirs"]) }).collect()
}

pub fn adopt_resources(resources: Vec<crate::render::Resource>) {
    ASSETS.with(|a| *a.borrow_mut() = Assets(resources));
}

fn asset_file(url: &str) -> Option<PathBuf> {
    ASSETS.with(|a| a.borrow().file(url, false))
}

pub fn read_asset(url: &str) -> Option<Vec<u8>> {
    std::fs::read(asset_file(url)?).ok()
}

pub fn open_asset(url: &str) -> Option<std::fs::File> {
    std::fs::File::open(asset_file(url)?).ok()
}

pub fn read_source_map(url: &str) -> Option<Vec<u8>> {
    std::fs::read(ASSETS.with(|a| a.borrow().file(url, true))?).ok()
}

pub struct WebLoader;

impl Loader for WebLoader {
    fn resolve(&self, specifier: &str, referrer: &str) -> Result<String, String> {
        if referrer.starts_with("file:") {
            return crate::host::sys::FileLoader.resolve(specifier, referrer);
        }
        let base = url::Url::parse(referrer).or_else(|_| url::Url::parse(&format!("{ORIGIN}/"))).map_err(|e| e.to_string())?;
        if !crate::host::modules::url_like(specifier) {
            return Err(format!("libacde: bare module specifier '{specifier}' in {referrer} (pages import URLs)"));
        }
        base.join(specifier).map(String::from).map_err(|e| format!("libacde: {specifier}: {e}"))
    }

    fn load(&self, url: &str) -> Result<String, String> {
        if let Some(source) = crate::host::bundle::source(url) {
            return Ok(source.into_owned());
        }
        if url.starts_with("file:") {
            return crate::host::sys::FileLoader.load(url);
        }
        let file = asset_file(url).ok_or_else(|| format!("libacde: module {url} is not a local file"))?;
        std::fs::read_to_string(&file).map_err(|e| format!("libacde: {}: {e}", file.display()))
    }
}

pub fn create_document<'s>(scope: &mut v8::PinScope<'s, '_>, args: v8::FunctionCallbackArguments<'s>, rv: v8::ReturnValue) {
    realm::enter(realm::v8::here(scope), || create_document_here(scope, args, rv));
}

fn create_document_here<'s>(scope: &mut v8::PinScope<'s, '_>, args: v8::FunctionCallbackArguments<'s>, mut rv: v8::ReturnValue) {
    let width = bind::arg_f64(scope, &args, 0).max(1.0) as u32;
    let height = bind::arg_f64(scope, &args, 1).max(1.0) as u32;
    let scale = bind::arg_f64(scope, &args, 2) as f32;
    let mut resources = Vec::new();
    let mut dark = false;
    if let Ok(options) = v8::Local::<v8::Object>::try_from(args.get(3)) {
        if let Some(Ok(list)) = bind::get(scope, options, "resources").map(v8::Local::<v8::Array>::try_from) {
            for i in 0..list.length() {
                let Some(Ok(entry)) = list.get_index(scope, i).map(v8::Local::<v8::Object>::try_from) else { continue };
                let prefix = bind::get(scope, entry, "prefix").map(|p| p.to_rust_string_lossy(scope)).unwrap_or_default();
                let mut dirs = Vec::new();
                if let Some(Ok(list)) = bind::get(scope, entry, "dirs").map(v8::Local::<v8::Array>::try_from) {
                    for j in 0..list.length() {
                        if let Some(dir) = list.get_index(scope, j) {
                            dirs.push(dir.to_rust_string_lossy(scope));
                        }
                    }
                }
                resources.push(crate::render::Resource { prefix, dirs });
            }
        }
        dark = bind::get(scope, options, "dark").is_some_and(|v| v.is_true());
    }
    ASSETS.with(|a| *a.borrow_mut() = Assets(resources.clone()));
    let name = Some(crate::host::rt::web_name());
    let loader = loader();
    let options =
        crate::render::Options { base_url: Some(format!("{ORIGIN}/")), resources: Some(resources), dark, name, loader: Some(loader), ..Default::default() };
    if let Err(e) = open_document(width, height, scale, &options, frame_waker()) {
        return bind::throw_error(scope, &e);
    }
    rv.set(object(scope).into());
}

pub(crate) fn open_document(width: u32, height: u32, scale: f32, options: &crate::render::Options, wake: Box<dyn Fn() + Send>) -> Result<(), String> {
    let document = crate::render::Document::new(width, height, scale, options).map_err(|e| format!("createDocument: {e}"))?;
    let dom = document.dom();
    dom.wake_page_with(wake).map_err(|e| format!("createDocument: {e}"))?;
    DOC.with(|d| *d.borrow_mut() = Some((document, dom)));
    Ok(())
}

type LoaderSlot = Arc<Mutex<Option<Callback>>>;

#[derive(Default)]
struct Loads {
    callback: LoaderSlot,
    pending: bind::Slab<crate::render::Load>,
}

realm_local! {
    static LOADS: RefCell<Loads> = RefCell::default();
}

fn slot(slot: &LoaderSlot) -> MutexGuard<'_, Option<Callback>> {
    slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn loader() -> crate::render::Loader {
    let callback = LOADS.with(|l| l.borrow().callback.clone());
    let reported = crate::runtime::dev_mode();
    crate::render::Loader::new(move |load| {
        if !reported && load.served {
            return;
        }
        if let Some(callback) = slot(&callback).clone() {
            callback.call_with(move || Some(start_load(load)), || {});
        }
    })
}

fn start_load(load: crate::render::Load) -> Vec<Value> {
    let (url, destination, cors) = (load.url.clone(), load.destination, load.cors);
    if load.served {
        return vec![(-1.0).into(), url.into(), destination.into(), cors.into(), true.into(), load.cached.into()];
    }
    let preload = load.preload;
    let id = LOADS.with(|l| l.borrow_mut().pending.add(load));
    vec![id.into(), url.into(), destination.into(), cors.into(), false.into(), false.into(), preload.into()]
}

crate::host::binding::natives! { pub(crate) LOADER:
    "setLoader" => fn set_loader(args) {
        let callback = args.callback(0);
        with_document(|_| {
            LOADS.with(|l| *slot(&l.borrow().callback) = callback);
            Ok(Value::Undefined)
        })
    }
    "loaded" => fn loaded(args) {
        let (id, bytes, opaque) = (args.f64(0) as u32, args.bytes(1), args.bool(2));
        with_document(|_| {
            finish_load(id, bytes, opaque);
            Ok(Value::Undefined)
        })
    }
}

fn finish_load(id: u32, bytes: Option<Vec<u8>>, opaque: bool) {
    let load = LOADS.with(|l| l.borrow_mut().pending.remove(&id));
    match (load, bytes) {
        (Some(load), Some(bytes)) if opaque => load.finish_opaque(bytes),
        (Some(load), bytes) => load.finish(bytes),
        (None, _) => {}
    }
}

pub fn clear_loads() {
    let loads = LOADS.with(|l| std::mem::take(&mut *l.borrow_mut()));
    drop(loads);
}

realm_local! {
    static PICTURE: RefCell<(u32, Option<(u32, crate::gpu::Scene)>)> = const { RefCell::new((0, None)) };
}

pub(crate) fn keep_picture(scene: crate::gpu::Scene) -> u32 {
    PICTURE.with(|p| {
        let mut p = p.borrow_mut();
        p.0 = p.0.wrapping_add(1).max(1);
        let id = p.0;
        p.1 = Some((id, scene));
        id
    })
}

pub fn take_picture(id: u32) -> Option<crate::gpu::Scene> {
    PICTURE.with(|p| {
        let mut p = p.borrow_mut();
        match p.1.take() {
            Some((kept, scene)) if kept == id => Some(scene),
            other => {
                p.1 = other;
                None
            }
        }
    })
}

pub(crate) fn with_document(f: impl FnOnce(&Dom) -> Result<Value, Error>) -> Result<Value, Error> {
    DOC.with(|d| match d.borrow().as_ref() {
        Some((_, dom)) => f(dom),
        None => Err(Error::new(ErrorKind::Error, "InvalidStateError: no document")),
    })
}

fn object<'s>(scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Object> {
    let obj = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, obj, natives::DOM);
    crate::host::binding::v8::install(scope, obj, LOADER);
    obj
}

fn frame_waker() -> Box<dyn Fn() + Send> {
    let (tasks, id) = (crate::host::rt::current().sender(), realm::current());
    Box::new(move || _ = tasks.send(crate::host::rt::Msg::Task(realm::v8::task(id, |_| crate::host::webnative::request_frame_now()))))
}

#[cfg(test)]
#[path = "../tests/assets.rs"]
mod tests;
