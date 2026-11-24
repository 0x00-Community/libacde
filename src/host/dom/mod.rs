use std::cell::RefCell;
use std::path::PathBuf;

use crate::render::{Dom, NONE};

pub(crate) mod natives;

use crate::host::bind::{self, IntoJs};
use crate::host::modules::Loader;
use natives::{Floats, Id, Ids, ns, pinned, quads};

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
    let document = match crate::render::Document::new(width, height, scale, &options) {
        Ok(document) => document,
        Err(e) => return bind::throw_error(scope, &format!("createDocument: {e}")),
    };
    let dom = document.dom();
    DOC.with(|d| *d.borrow_mut() = Some((document, dom)));
    rv.set(object(scope).into());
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

fn id(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, i: i32) -> u32 {
    let n = bind::arg_f64(scope, args, i);
    if n >= 0.0 && n < NONE as f64 { n as u32 } else { NONE }
}

macro_rules! text {
    ($name:ident = $scope:ident, $args:ident, $i:expr) => {
        let mut buffer = [std::mem::MaybeUninit::<u8>::uninit(); 256];
        let $name = bind::arg_str($scope, &$args, $i, &mut buffer);
    };
}

fn f(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, i: i32) -> f64 {
    bind::arg_f64(scope, args, i)
}

fn arg_bool(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, i: i32) -> bool {
    bind::arg_bool(scope, args, i)
}

fn arg_u32(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, i: i32) -> u32 {
    bind::arg_u32(scope, args, i)
}

fn arg_string(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, i: i32) -> String {
    bind::arg_string(scope, args, i)
}

fn with_bytes<R>(_: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, i: i32, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
    bind::with_bytes(args.get(i), f)
}

fn strings(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, i: i32) -> Option<Vec<String>> {
    bind::strings(scope, args.get(i))
}

impl<'s> IntoJs<'s> for Id {
    fn js(self, scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Value> {
        match self.0 {
            NONE => v8::Integer::new(scope, -1).into(),
            id => v8::Integer::new_from_unsigned(scope, id).into(),
        }
    }
}

impl<'s> IntoJs<'s> for Ids {
    fn js(self, scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Value> {
        bind::uint32_array(scope, &self.0).into()
    }
}

impl<'s> IntoJs<'s> for (crate::render::NodeType, crate::render::Ns, bool, String) {
    fn js(self, scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Value> {
        let items = [
            v8::Integer::new(scope, self.0 as i32).into(),
            v8::Integer::new(scope, self.1 as i32).into(),
            v8::Boolean::new(scope, self.2).into(),
            bind::string(scope, &self.3).into(),
        ];
        v8::Array::new_with_elements(scope, &items).into()
    }
}

impl<'s> IntoJs<'s> for crate::render::FrameTake {
    fn js(self, scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Value> {
        crate::js_object!(scope, {"scrolled" => Ids(self.scrolled), "loaded" => Ids(self.loaded), "animation" => self.animation}).into()
    }
}

impl<'s> IntoJs<'s> for crate::render::AnimationEvents {
    fn js(self, scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Value> {
        let events: Vec<v8::Local<v8::Value>> = self
            .events
            .into_iter()
            .map(|e| {
                crate::js_object!(scope, {
                    "type" => e.kind,
                    "transition" => e.transition,
                    "target" => e.target,
                    "name" => e.name,
                    "elapsedTime" => e.elapsed,
                    "pseudoElement" => e.pseudo,
                })
                .into()
            })
            .collect();
        let events = v8::Array::new_with_elements(scope, &events);
        crate::js_object!(scope, {"animating" => self.animating, "events" => events}).into()
    }
}

impl<'s> IntoJs<'s> for Floats {
    fn js(self, scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Value> {
        bind::float64_array(scope, &self.0).into()
    }
}

impl<'s> IntoJs<'s> for crate::render::Metrics {
    fn js(self, scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Value> {
        crate::js_object!(scope, {
            "offsetLeft" => self.offset_left,
            "offsetTop" => self.offset_top,
            "offsetWidth" => self.offset_width,
            "offsetHeight" => self.offset_height,
            "offsetParent" => Id(self.offset_parent.unwrap_or(NONE)),
            "clientLeft" => self.client_left,
            "clientTop" => self.client_top,
            "clientWidth" => self.client_width,
            "clientHeight" => self.client_height,
            "scrollLeft" => self.scroll_left,
            "scrollTop" => self.scroll_top,
            "scrollWidth" => self.scroll_width,
            "scrollHeight" => self.scroll_height,
        })
        .into()
    }
}

impl<'s> IntoJs<'s> for crate::render::Viewport {
    fn js(self, scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Value> {
        crate::js_object!(scope, {"width" => self.width, "height" => self.height, "scale" => self.scale}).into()
    }
}

thread_local! {
    static PICTURE: RefCell<(u32, Option<(u32, crate::gpu::Scene)>)> = const { RefCell::new((0, None)) };
}

fn keep_picture(scene: crate::gpu::Scene) -> u32 {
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

impl<'s> IntoJs<'s> for crate::render::Capture {
    fn js(self, scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Value> {
        crate::js_object!(scope, {
            "x" => self.x,
            "y" => self.y,
            "width" => self.width,
            "height" => self.height,
            "pixelWidth" => self.pixel_width as f64,
            "pixelHeight" => self.pixel_height as f64,
            "scale" => self.scale,
            "picture" => keep_picture(self.scene),
        })
        .into()
    }
}

impl<'s> IntoJs<'s> for crate::render::Timing {
    fn js(self, scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Value> {
        crate::js_object!(scope, {"count" => self.count as f64, "totalMs" => self.total_ms, "maxMs" => self.max_ms}).into()
    }
}

impl<'s> IntoJs<'s> for crate::render::Stats {
    fn js(self, scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Value> {
        crate::js_object!(scope, {
            "resolve" => self.resolve,
            "frame" => self.frame,
            "frameLocked" => self.frame_locked,
            "resolveMs" => self.resolve_ms,
            "paintMs" => self.paint_ms,
            "damageMs" => self.damage_ms,
            "layersMs" => self.layers_ms,
            "fragmentsRecorded" => self.fragments_recorded as f64,
            "fragmentsReused" => self.fragments_reused as f64,
            "animating" => self.animating,
            "nodes" => self.nodes as f64,
            "images" => self.images as f64,
            "imageBytes" => self.image_bytes,
            "mallocBytes" => self.malloc_bytes,
        })
        .into()
    }
}

impl<'s> IntoJs<'s> for crate::render::CaretPosition {
    fn js(self, scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Value> {
        crate::js_object!(scope, {"node" => Id(self.node), "offset" => self.offset as f64}).into()
    }
}

macro_rules! natives {
    ($($name:literal => fn $f:ident($scope:ident, $args:ident, $dom:ident) $body:block)*) => {
        $(
            #[allow(unused_variables, clippy::redundant_closure_call)]
            fn $f<'s>($scope: &mut v8::PinScope<'s, '_>, $args: v8::FunctionCallbackArguments<'s>, mut rv: v8::ReturnValue) {
                let result = DOC.with(|d| {
                    let d = d.borrow();
                    let (_, $dom) = d.as_ref()?;
                    let result: Result<_, crate::render::Error> = (|| $body)();
                    Some(result)
                });
                match result {
                    Some(Ok(value)) => rv.set(value.js($scope)),
                    Some(Err(e)) => bind::throw_error($scope, &e.to_string()),
                    None => bind::throw_error($scope, "InvalidStateError: no document"),
                }
            }
        )*

        fn object<'s>(scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Object> {
            let obj = v8::Object::new(scope);
            $( bind::method(scope, obj, $name, $f); )*
            obj
        }
    };
}

natives::dom_natives!(natives {
    "wantAnimationEvents" => fn want_animation_events(scope, args, dom) {
        let tasks = crate::host::rt::current().sender();
        dom.wake_on_animation_events(Box::new(move || {
            _ = tasks.send(crate::host::rt::Msg::Task(Box::new(|_| crate::host::webnative::request_frame_now())));
        }))
    }
    "setLoader" => fn set_loader(scope, args, dom) {
        let callback = v8::Local::<v8::Function>::try_from(args.get(0)).ok().map(|f| v8::Global::new(scope, f));
        LOADS.with(|l| l.borrow_mut().callback = callback);
        Ok(())
    }
    "loaded" => fn loaded(scope, args, dom) {
        let id = f(scope, &args, 0) as u32;
        finish_load(id, bind::bytes(args.get(1)), bind::arg_bool(scope, &args, 2));
        Ok(())
    }
});

#[cfg(test)]
#[path = "../tests/assets.rs"]
mod tests;
