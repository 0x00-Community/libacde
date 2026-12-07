use std::borrow::Cow;

pub const APP_BACKEND_URL: &str = "acde-runtime:/j8backend.js";

pub const J8_URL: &str = "acde-runtime:/j8.js";

pub const J8_WORKER_URL: &str = "acde-runtime:/j8worker.js";

pub const J8_LAUNCHER_URL: &str = "acde-runtime:/j8launcher.js";

const APP_BACKEND: &str = include_str!(concat!(env!("OUT_DIR"), "/j8backend.js"));

const J8: &str = include_str!(concat!(env!("OUT_DIR"), "/j8.js"));

const J8_WORKER: &str = include_str!(concat!(env!("OUT_DIR"), "/j8worker.js"));

const J8_LAUNCHER: &str = include_str!(concat!(env!("OUT_DIR"), "/j8launcher.js"));

fn file_name(url: &str) -> Option<&'static str> {
    match url {
        APP_BACKEND_URL => Some("j8backend.js"),

        J8_URL => Some("j8.js"),

        J8_WORKER_URL => Some("j8worker.js"),

        J8_LAUNCHER_URL => Some("j8launcher.js"),

        _ => None,
    }
}

fn embedded(name: &str) -> &'static str {
    match name {
        "j8backend.js" => APP_BACKEND,

        "j8.js" => J8,

        "j8worker.js" => J8_WORKER,

        _ => J8_LAUNCHER,

    }
}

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


pub fn source(url: &str) -> Option<Cow<'static, str>> {
    let name = file_name(url)?;
    Some(from_dir(name).map_or(Cow::Borrowed(embedded(name)), Cow::Owned))
}

pub fn is_bundle(url: &str) -> bool {
    file_name(url).is_some()
}
