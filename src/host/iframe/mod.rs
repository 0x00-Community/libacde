use std::cell::RefCell;
use std::sync::Arc;

use crate::host::binding::{Args, Error, ErrorKind, Slab, Value};
use crate::host::realm::realm_local;
use crate::model::{Event, Inbox};

#[path = "j8.rs"]
mod engine;
mod link;
mod window;

const MAX_DEPTH: u32 = 8;

struct Frame {
    _running: engine::Running,
    element: u32,
    page: Arc<Inbox>,
    link: Arc<link::Link>,
}

realm_local! {
    static FRAMES: RefCell<Slab<Frame>> = RefCell::default();
}

fn failed(message: impl std::fmt::Display) -> Error {
    Error::new(ErrorKind::Error, format!("iframes.open: {message}"))
}

fn entitled(init: &serde_json::Map<String, serde_json::Value>) -> crate::host::j8web::entitled::Entitled {
    let url = init.get("url").and_then(serde_json::Value::as_str);
    crate::host::j8web::entitled::Entitled::frame(url, crate::host::dom::resources())
}

fn described(
    mut init: serde_json::Map<String, serde_json::Value>,
    name: &str,
    (width, height, scale): (u32, u32, f64),
    entitled: &crate::host::j8web::entitled::Entitled,
) -> String {
    let resources: Vec<_> = entitled.resources.iter().map(|r| serde_json::json!({ "prefix": r.prefix, "dirs": r.dirs })).collect();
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
    let depth = link::depth() + 1;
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
    let page = Arc::<Inbox>::default();
    let link = link::Link::new(id, depth);
    let platform = Arc::new(window::Embedding { parent, element, page: page.clone(), size, link: link.clone() });
    let entitled = entitled(&init);
    let init = described(init, &name, size, &entitled);
    match engine::start(name.clone(), init, entitled, grants, platform) {
        Ok(running) => {
            FRAMES.with(|f| f.borrow_mut().insert(id, Frame { _running: running, element, page, link }));
            Ok(id.into())
        }
        Err(error) => {
            log::warn!("{name}: the frame did not start: {error}");
            Ok(Value::Null)
        }
    }
}

#[cfg_attr(feature = "napi", expect(clippy::useless_conversion, reason = "EventName is a String under napi and a Cow otherwise"))]
fn event_of(given: &serde_json::Value) -> Event {
    let number = |name: &str| given.get(name).and_then(serde_json::Value::as_f64);
    let text = |name: &str| given.get(name).and_then(serde_json::Value::as_str).map(str::to_owned);
    Event {
        kind: text("type").unwrap_or_default().into(),
        x: number("x"),
        y: number("y"),
        button: number("button").map(|button| button as u32),
        delta_x: number("deltaX"),
        delta_y: number("deltaY"),
        code: number("code").map(|code| code as u32),
        key: text("key"),
        ..Default::default()
    }
}

fn input(frame: u32, given: &serde_json::Value) {
    let Some((element, page)) = FRAMES.with(|f| f.borrow().get(&frame).map(|f| (f.element, f.page.clone()))) else { return };
    let mut event = event_of(given);
    if let (Some(x), Some(y)) = (event.x, event.y)
        && let Some(Ok(Some((x, y)))) = crate::host::dom::with_dom(|dom| dom.frame_point(element, x, y))
    {
        (event.x, event.y) = (Some(x), Some(y));
    }
    page.push(event);
}

crate::host::binding::natives! { pub(crate) IFRAMES:
    "open" => fn open_native(args) { open(args) }
    "close" => fn close_native(args) {
        let id = args.u32(0);
        let closed = FRAMES.with(|f| f.borrow_mut().remove(&id));
        drop(closed);
        Ok(Value::Undefined)
    }
    "onEvent" => fn on_event_native(args) {
        link::listen_frames(args.callback(0));
        Ok(Value::Undefined)
    }
    "post" => fn post_native(args) {
        let frame = args.u32(0);
        let letter = link::letter(args, 1);
        if let Some(link) = FRAMES.with(|f| f.borrow().get(&frame).map(|f| f.link.clone())) {
            link.to_child(letter);
        }
        Ok(Value::Undefined)
    }
    "postParent" => fn post_parent_native(args) {
        link::to_parent(link::letter(args, 0));
        Ok(Value::Undefined)
    }
    "onParent" => fn on_parent_native(args) {
        let Some(listener) = args.callback(0) else { return Err(Error::new(ErrorKind::Type, "iframes.onParent(listener)")) };
        link::listen_parent(listener);
        Ok(Value::Undefined)
    }
    "input" => fn input_native(args) {
        let frame = args.u32(0);
        input(frame, &args.json(1).unwrap_or_default());
        Ok(Value::Undefined)
    }
}

pub(crate) fn clear() {
    let frames = FRAMES.with(|f| std::mem::take(&mut *f.borrow_mut()));
    drop(frames);
    link::clear();
}
