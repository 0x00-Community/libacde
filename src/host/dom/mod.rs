use std::cell::RefCell;
use std::path::PathBuf;

use crate::render::Dom;

pub(crate) mod natives;

use crate::host::bind::{self, IntoJs};
use crate::host::binding::{Error, ErrorKind, Value};
use crate::host::modules::Loader;

const ORIGIN: &str = "http://acde.local";

thread_local! {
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

thread_local! {
    static ASSETS: RefCell<Assets> = RefCell::default();
}

pub fn resources() -> Vec<crate::render::Resource> {
    ASSETS.with(|a| a.borrow().0.clone())
}

pub fn adopt_resources(resources: Vec<crate::render::Resource>) {
    ASSETS.with(|a| *a.borrow_mut() = Assets(resources));
}

fn asset_file(url: &str) -> Option<PathBuf> {
    ASSETS.with(|a| a.borrow().file(url, false))
}

#[cfg(feature = "engine-j8")]
pub(crate) fn read_asset_in(resources: &[crate::render::Resource], url: &str) -> Option<Vec<u8>> {
    std::fs::read(Assets(resources.to_vec()).file(url, false)?).ok()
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

pub fn create_document<'s>(scope: &mut v8::PinScope<'s, '_>, args: v8::FunctionCallbackArguments<'s>, mut rv: v8::ReturnValue) {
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
    let tasks = crate::host::rt::current().sender();
    let reported = crate::runtime::dev_mode();
    let loader = crate::render::Loader::new(move |load| {
        if reported || !load.served {
            _ = tasks.send(crate::host::rt::Msg::Task(Box::new(move |scope| start_load(scope, load))));
        }
    });
    let options =
        crate::render::Options { base_url: Some(format!("{ORIGIN}/")), resources: Some(resources), dark, name, loader: Some(loader), ..Default::default() };
    if let Err(e) = open_document(width, height, scale, &options) {
        return bind::throw_error(scope, &e);
    }
    rv.set(object(scope).into());
}

pub(crate) fn open_document(width: u32, height: u32, scale: f32, options: &crate::render::Options) -> Result<(), String> {
    let document = crate::render::Document::new(width, height, scale, options).map_err(|e| format!("createDocument: {e}"))?;
    let dom = document.dom();
    DOC.with(|d| *d.borrow_mut() = Some((document, dom)));
    Ok(())
}

#[cfg(feature = "engine-j8")]
pub(crate) fn close_document() {
    let doc = DOC.with(|d| d.borrow_mut().take());
    drop(doc);
}

#[derive(Default)]
struct Loads {
    callback: Option<v8::Global<v8::Function>>,
    pending: bind::Slab<crate::render::Load>,
}

thread_local! {
    static LOADS: RefCell<Loads> = RefCell::default();
}

fn start_load(scope: &mut v8::PinScope, load: crate::render::Load) {
    let Some(callback) = LOADS.with(|l| l.borrow().callback.clone()) else { return };
    let (url, destination, cors) = (load.url.clone(), load.destination, load.cors);
    if load.served {
        let args = [(-1.0_f64).js(scope), url.js(scope), destination.js(scope), cors.js(scope), true.js(scope), load.cached.js(scope)];
        bind::call(scope, callback, &args);
        return;
    }
    let id = LOADS.with(|l| l.borrow_mut().pending.add(load));
    let args = [id.js(scope), url.js(scope), destination.js(scope), cors.js(scope)];
    if bind::call(scope, callback, &args).is_none() {
        let failed = LOADS.with(|l| l.borrow_mut().pending.remove(&id));
        drop(failed);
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

thread_local! {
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
    crate::methods!(scope, obj,
        "wantAnimationEvents" => want_animation_events,
        "setLoader" => set_loader,
        "loaded" => loaded,
    );
    obj
}

fn with_document_v8(scope: &mut v8::PinScope, rv: &mut v8::ReturnValue, f: impl FnOnce(&Dom) -> Result<(), crate::render::Error>) {
    match with_document(|dom| f(dom).map(Value::from).map_err(Error::from)) {
        Ok(value) => rv.set(crate::host::binding::v8::to_v8(scope, value)),
        Err(error) => crate::host::binding::v8::throw(scope, &error),
    }
}

fn want_animation_events(scope: &mut v8::PinScope, _: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let tasks = crate::host::rt::current().sender();
    with_document_v8(scope, &mut rv, |dom| {
        dom.wake_on_animation_events(Box::new(move || {
            _ = tasks.send(crate::host::rt::Msg::Task(Box::new(|_| crate::host::webnative::request_frame_now())));
        }))
    });
}

fn set_loader(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let callback = v8::Local::<v8::Function>::try_from(args.get(0)).ok().map(|f| v8::Global::new(scope, f));
    with_document_v8(scope, &mut rv, |_| {
        LOADS.with(|l| l.borrow_mut().callback = callback);
        Ok(())
    });
}

fn loaded(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let id = bind::arg_f64(scope, &args, 0) as u32;
    let (bytes, opaque) = (bind::bytes(args.get(1)), bind::arg_bool(scope, &args, 2));
    with_document_v8(scope, &mut rv, |_| {
        finish_load(id, bytes, opaque);
        Ok(())
    });
}

#[cfg(test)]
#[path = "../tests/assets.rs"]
mod tests;
