use std::cell::RefCell;
use std::sync::Arc;

use crate::host::binding::{Args, Error, ErrorKind, Slab, Value};
use crate::host::origin::{Realm, Sandbox};
use crate::host::realm::realm_local;
use crate::model::{Event, Inbox};

mod document;
#[path = "j8.rs"]
mod engine;
mod link;
#[cfg(test)]
mod tests;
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

fn entitled(url: &str) -> crate::host::j8web::entitled::Entitled {
    crate::host::j8web::entitled::Entitled::frame(Some(url), crate::host::dom::resources())
}

const INHERITED: [&str; 3] = ["dark", "languages", "navigator"];

struct Request {
    url: String,
    srcdoc: Option<String>,
    sandbox: Option<Sandbox>,
}

impl Request {
    fn of(given: &serde_json::Map<String, serde_json::Value>) -> Self {
        let text = |name: &str| given.get(name).and_then(serde_json::Value::as_str).map(str::to_owned);
        let sandbox =
            given.get("sandbox").and_then(serde_json::Value::as_array).map(|tokens| Sandbox::parse(tokens.iter().filter_map(serde_json::Value::as_str)));
        Self { url: text("url").unwrap_or_default(), srcdoc: text("srcdoc"), sandbox }
    }
}

fn described(
    given: &serde_json::Map<String, serde_json::Value>,
    request: &Request,
    child: &Realm,
    name: &str,
    (width, height, scale): (u32, u32, f64),
    entitled: &crate::host::j8web::entitled::Entitled,
) -> String {
    let mut init: serde_json::Map<_, _> = INHERITED.into_iter().filter_map(|key| Some((key.to_owned(), given.get(key)?.clone()))).collect();
    let sandbox = child.sandbox().map_or(serde_json::Value::Null, |sandbox| sandbox.tokens().into());
    init.extend([
        ("kind".to_owned(), "frame".into()),
        ("name".to_owned(), name.into()),
        ("width".to_owned(), width.into()),
        ("height".to_owned(), height.into()),
        ("scale".to_owned(), scale.into()),
        ("resources".to_owned(), entitled.prefixes()),
        ("url".to_owned(), request.url.clone().into()),
        ("srcdoc".to_owned(), request.srcdoc.clone().into()),
        ("parentOrigin".to_owned(), crate::host::origin::current().origin().serialized().into()),
        ("sandbox".to_owned(), sandbox),
        ("inFrame".to_owned(), (link::depth() > 0).into()),
    ]);
    serde_json::Value::Object(init).to_string()
}

fn open(args: &mut dyn Args) -> Result<Value, Error> {
    let element = args.u32(0);
    let Some(serde_json::Value::Object(given)) = args.json(1) else {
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
    let request = Request::of(&given);
    let entitled = entitled(&request.url);
    let parent_realm = crate::host::origin::current();
    let child = parent_realm.frame(request.sandbox.clone());
    let init = described(&given, &request, &child, &name, size, &entitled);
    let user_agent = given.get("navigator").and_then(|n| n.get("userAgent")).and_then(serde_json::Value::as_str).map(str::to_owned);
    let load = document::Load { url: request.url, srcdoc: request.srcdoc, parent: parent_realm, resources: crate::host::dom::resources(), user_agent };
    let origin = child.held();
    let link = link::Link::new(id, depth, origin.clone(), load);
    let platform = Arc::new(window::Embedding { parent, element, page: page.clone(), size, link: link.clone() });
    match engine::start(name.clone(), init, entitled, grants, platform, origin) {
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

fn document_native() -> Result<Value, Error> {
    let Some((load, child)) = link::load() else {
        return Err(Error::new(ErrorKind::Error, "iframes.document: this is not a frame, or its document was already asked for"));
    };
    Ok(Value::Later(crate::host::binding::Later::new("acde-frame-document", move || {
        let client = crate::runtime::FetchClient::default();
        Ok(document::value(load.run(&child, &client)))
    })))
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
    "document" => fn document_native_entry(_args) { document_native() }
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
