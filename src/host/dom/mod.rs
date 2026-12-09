use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::render::Dom;

pub(crate) mod natives;
pub(crate) mod offscreen;
mod package;
pub(crate) mod surface;

pub(crate) use package::{adopt_package, found as package_found, package, served as package_served};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Allowance {
    pub(crate) system: bool,
    pub(crate) most: u64,
}

impl Allowance {
    pub(crate) fn here() -> Self {
        Self { system: serves_system_files(), most: read_budget() }
    }
}

pub(crate) fn read_budget() -> u64 {
    crate::host::j8web::heap_mb().map_or(crate::render::MAX_READ, |mb| u64::try_from(mb).unwrap_or(u64::MAX).saturating_mul(1 << 20))
}

use crate::host::binding::{Callback, Error, ErrorKind, Input, Slab, Value};
use crate::host::realm::realm_local;

pub(crate) const ORIGIN: &str = "http://acde.local";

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
struct Assets {
    roots: Vec<crate::render::Resource>,
    system: crate::render::SystemFiles,
}

impl Assets {
    fn new(roots: Vec<crate::render::Resource>) -> Self {
        Self { roots, system: crate::render::SystemFiles::of_host() }
    }

    fn file(&self, url: &str, map: bool, system: bool) -> Option<PathBuf> {
        let parsed = url::Url::parse(url).ok()?;
        if parsed.origin().ascii_serialization() != ORIGIN {
            return None;
        }
        let path = parsed.path();
        if !map
            && system
            && let Some(file) = self.system.file(path)
        {
            return Some(file);
        }
        let (name, dirs) = self.roots.iter().filter_map(|r| Some((path.strip_prefix(r.prefix.as_str())?, &r.dirs))).min_by_key(|(name, _)| name.len())?;
        let file = crate::render::resource_file(dirs, name)?;
        let source_map = file.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("map"));
        (source_map == map).then_some(file)
    }

    fn read(&self, url: &str, allowed: Allowance) -> Option<Vec<u8>> {
        crate::render::read_capped(&self.file(url, false, allowed.system)?, allowed.most)
    }
}

realm_local! {
    static ASSETS: RefCell<Assets> = RefCell::default();
}

pub fn resources() -> Vec<crate::render::Resource> {
    ASSETS.with(|a| a.borrow().roots.clone())
}

pub fn adopt_resources(resources: Vec<crate::render::Resource>) {
    ASSETS.with(|a| *a.borrow_mut() = Assets::new(resources));
}

pub(crate) fn abroad() -> bool {
    crate::host::origin::held().is_some_and(|held| crate::host::origin::read(&held).origin() != &crate::host::origin::Origin::home())
}

fn serves_system_files() -> bool {
    crate::host::origin::is_app_owned()
}

fn system_files() -> Option<crate::render::SystemFiles> {
    serves_system_files().then(|| ASSETS.with(|a| a.borrow().system.clone()))
}

fn asset_file(url: &str) -> Option<PathBuf> {
    let system = serves_system_files();
    ASSETS.with(|a| a.borrow().file(url, false, system))
}

pub(crate) fn read_asset_in(resources: &[crate::render::Resource], url: &str) -> Option<Vec<u8>> {
    Assets::new(resources.to_vec()).read(url, Allowance::here())
}

pub fn read_asset(url: &str) -> Option<Vec<u8>> {
    let allowed = Allowance::here();
    ASSETS.with(|a| a.borrow().read(url, allowed))
}

pub fn open_asset(url: &str) -> Option<std::fs::File> {
    std::fs::File::open(asset_file(url)?).ok()
}

pub fn read_source_map(url: &str) -> Option<Vec<u8>> {
    crate::render::read_capped(&ASSETS.with(|a| a.borrow().file(url, true, false))?, read_budget())
}


pub(crate) fn open_document(width: u32, height: u32, scale: f32, options: &crate::render::Options, wake: Box<dyn Fn() + Send>) -> Result<(), String> {
    let options = crate::render::Options { abroad: options.abroad || abroad(), ..options.clone() };
    let document = crate::render::Document::new(width, height, scale, &options).map_err(|e| format!("createDocument: {e}"))?;
    document.serve_system_files(system_files());
    let dom = document.dom();
    dom.wake_page_with(wake).map_err(|e| format!("createDocument: {e}"))?;
    DOC.with(|d| *d.borrow_mut() = Some((document, dom)));
    Ok(())
}

pub(crate) fn close_document() {
    let doc = DOC.with(|d| d.borrow_mut().take());
    drop(doc);
}

type LoaderSlot = Arc<Mutex<Option<Callback>>>;

#[derive(Default)]
struct Loads {
    callback: LoaderSlot,
    pending: Slab<crate::render::Load>,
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
        let id = args.f64(0) as u32;
        let arrived = match args.input(1) {
            Input::Number(handle) if handle.fract() == 0.0 && (0.0..=u32::MAX as f64).contains(&handle) => Arrived::Sealed(handle as u32),
            _ => Arrived::Given(args.bytes(1), args.bool(2)),
        };
        with_document(|_| {
            finish_load(id, arrived);
            Ok(Value::Undefined)
        })
    }
}

enum Arrived {
    Given(Option<Vec<u8>>, bool),
    Sealed(u32),
}

fn finish_load(id: u32, arrived: Arrived) {
    let load = LOADS.with(|l| l.borrow_mut().pending.remove(&id));
    match (load, arrived) {
        (Some(load), Arrived::Sealed(handle)) => match crate::host::sealed::take(handle, crate::runtime::FetchDestination::asked(load.destination)) {
            Some(sealed) => match sealed.body.whole() {
                Some(body) => load.finish_opaque(body),
                None => load.finish(None),
            },
            None => load.finish(None),
        },
        (Some(load), Arrived::Given(Some(bytes), true)) => load.finish_opaque(bytes),
        (Some(load), Arrived::Given(bytes, _)) => load.finish(bytes),
        (None, Arrived::Sealed(handle)) => drop(crate::host::sealed::take(handle, crate::runtime::FetchDestination::Empty)),
        (None, Arrived::Given(..)) => {}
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

#[cfg(test)]
#[path = "../tests/assets.rs"]
mod tests;

#[cfg(test)]
mod base_url_tests;
