use std::borrow::Cow;

pub const PAGE_URL: &str = "acde-runtime:/page.js";
pub const LAUNCHER_URL: &str = "acde-runtime:/launcher.js";
pub const WORKER_URL: &str = "acde-runtime:/webworker.js";
#[cfg(feature = "engine-j8")]
pub const J8_URL: &str = "acde-runtime:/j8.js";
#[cfg(feature = "engine-j8")]
pub const J8_WORKER_URL: &str = "acde-runtime:/j8worker.js";
#[cfg(feature = "engine-j8")]
pub const J8_LAUNCHER_URL: &str = "acde-runtime:/j8launcher.js";
#[cfg(feature = "engine-v8")]
pub const WORLD_URL: &str = "acde-runtime:/world.js";

const PAGE: &str = include_str!(concat!(env!("OUT_DIR"), "/page.js"));
const LAUNCHER: &str = include_str!(concat!(env!("OUT_DIR"), "/launcher.js"));
const WORKER: &str = include_str!(concat!(env!("OUT_DIR"), "/webworker.js"));
#[cfg(feature = "engine-j8")]
const J8: &str = include_str!(concat!(env!("OUT_DIR"), "/j8.js"));
#[cfg(feature = "engine-j8")]
const J8_WORKER: &str = include_str!(concat!(env!("OUT_DIR"), "/j8worker.js"));
#[cfg(feature = "engine-j8")]
const J8_LAUNCHER: &str = include_str!(concat!(env!("OUT_DIR"), "/j8launcher.js"));
#[cfg(feature = "engine-v8")]
const WORLD: &str = include_str!(concat!(env!("OUT_DIR"), "/world.js"));

fn file_name(url: &str) -> Option<&'static str> {
    match url {
        PAGE_URL => Some("page.js"),
        LAUNCHER_URL => Some("launcher.js"),
        WORKER_URL => Some("webworker.js"),
        #[cfg(feature = "engine-j8")]
        J8_URL => Some("j8.js"),
        #[cfg(feature = "engine-j8")]
        J8_WORKER_URL => Some("j8worker.js"),
        #[cfg(feature = "engine-j8")]
        J8_LAUNCHER_URL => Some("j8launcher.js"),
        #[cfg(feature = "engine-v8")]
        WORLD_URL => Some("world.js"),
        _ => None,
    }
}

fn embedded(name: &str) -> &'static str {
    match name {
        "page.js" => PAGE,
        "webworker.js" => WORKER,
        #[cfg(feature = "engine-j8")]
        "j8.js" => J8,
        #[cfg(feature = "engine-j8")]
        "j8worker.js" => J8_WORKER,
        #[cfg(feature = "engine-j8")]
        "j8launcher.js" => J8_LAUNCHER,
        #[cfg(feature = "engine-v8")]
        "world.js" => WORLD,
        _ => LAUNCHER,
    }
}

#[cfg(any(debug_assertions, feature = "engine-j8"))]
fn from_dir(name: &str) -> Option<String> {
    let dir = std::env::var_os("ACDEV_JS_DIR")?;
    let path = std::path::Path::new(&dir).join(name);
    match std::fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(e) => {
            log::warn!("ACDEV_JS_DIR: {}: {e}; using the built-in {name}", path.display());
            None
        }
    }
}

#[cfg(not(any(debug_assertions, feature = "engine-j8")))]
fn from_dir(_: &str) -> Option<String> {
    None
}

pub fn source(url: &str) -> Option<Cow<'static, str>> {
    let name = file_name(url)?;
    Some(from_dir(name).map_or(Cow::Borrowed(embedded(name)), Cow::Owned))
}

pub fn is_bundle(url: &str) -> bool {
    file_name(url).is_some()
}
