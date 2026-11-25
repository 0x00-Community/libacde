use std::cell::{Cell, RefCell};
use std::sync::Arc;

use crate::host::bind::Slab;
use crate::host::binding::{Args, Error, ErrorKind, Value};

#[cfg_attr(feature = "engine-j8", path = "j8.rs")]
#[cfg_attr(not(feature = "engine-j8"), path = "v8.rs")]
mod engine;
mod window;

const MAX_DEPTH: u32 = 8;

thread_local! {
    static FRAMES: RefCell<Slab<engine::Running>> = RefCell::default();
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

fn enter(depth: u32) {
    DEPTH.set(depth);
}

fn failed(message: impl std::fmt::Display) -> Error {
    Error::new(ErrorKind::Error, format!("iframes.open: {message}"))
}

fn described(mut init: serde_json::Map<String, serde_json::Value>, name: &str, (width, height, scale): (u32, u32, f64)) -> String {
    let resources: Vec<_> = crate::host::dom::resources().into_iter().map(|r| serde_json::json!({ "prefix": r.prefix, "dirs": r.dirs })).collect();
    init.extend([
        ("kind".to_owned(), "frame".into()),
        ("name".to_owned(), name.into()),
        ("width".to_owned(), width.into()),
        ("height".to_owned(), height.into()),
        ("scale".to_owned(), scale.into()),
        ("resources".to_owned(), resources.into()),
    ]);
    serde_json::Value::Object(init).to_string()
}

fn open(args: &mut dyn Args) -> Result<Value, Error> {
    let element = args.u32(0);
    let Some(serde_json::Value::Object(init)) = args.json(1) else {
        return Err(Error::new(ErrorKind::Type, "iframes.open(element, init)"));
    };
    let depth = DEPTH.get() + 1;
    if depth > MAX_DEPTH {
        log::warn!("{}: an <iframe> deeper than {MAX_DEPTH} frames is not loaded", crate::host::rt::web_name());
        return Ok(Value::Null);
    }
    let parent = crate::host::dom::with_dom(<crate::render::Dom as Clone>::clone).ok_or_else(|| failed("no document"))?;
    let size = parent.frame_size(element).map_err(failed)?;
    let id = FRAMES.with(|f| f.borrow_mut().next_id());
    let name = format!("{}/iframe-{id}", crate::host::rt::web_name());
    let none = serde_json::Value::Object(Default::default());
    let grants = crate::host::web::grants_of(&none, &none);
    let platform = Arc::new(window::Embedding { parent, element, size, depth });
    match engine::start(name.clone(), described(init, &name, size), grants, platform) {
        Ok(running) => {
            FRAMES.with(|f| f.borrow_mut().insert(id, running));
            Ok(id.into())
        }
        Err(error) => {
            log::warn!("{name}: the frame did not start: {error}");
            Ok(Value::Null)
        }
    }
}

crate::host::binding::natives! { pub(crate) IFRAMES:
    "open" => fn open_native(args) { open(args) }
    "close" => fn close_native(args) {
        let id = args.u32(0);
        let running = FRAMES.with(|f| f.borrow_mut().remove(&id));
        drop(running);
        Ok(Value::Undefined)
    }
}

pub(crate) fn clear() {
    let frames = FRAMES.with(|f| std::mem::take(&mut *f.borrow_mut()));
    drop(frames);
}
