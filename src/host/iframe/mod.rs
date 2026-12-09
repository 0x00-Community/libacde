use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::Arc;

use crate::host::binding::{Args, Error, ErrorKind, Slab, Value};
use crate::host::origin::{Authority, Realm, Sandbox};
use crate::host::realm::realm_local;
use crate::model::{Event, Inbox};

mod document;
#[path = "j8.rs"]
mod engine;
mod framing;
mod link;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod thread_seats;
mod window;

const MAX_DEPTH: u32 = 8;
const FORWARDED: [&str; 4] = ["pointermove", "pointerdown", "pointerup", "wheel"];
const KEYS: [&str; 5] = ["keydown", "keyup", "imecommit", "imepreedit", "imedelete"];
const PASSED: [&str; 3] = ["pointerleave", "activate", "deactivate"];
const LEDGER: usize = 256;

struct Frame {
    _running: engine::Running,
    element: u32,
    page: Arc<Inbox>,
    link: Arc<link::Link>,
}

struct Pumped {
    round: u64,
    event: Event,
    frame: Option<u32>,
}

#[derive(Default)]
struct Ledger {
    round: u64,
    events: VecDeque<Pumped>,
}

struct Focused {
    frame: u32,
    page: Arc<Inbox>,
}

struct Focus {
    frame: Option<Focused>,
    reopened: Option<u32>,
    window_active: bool,
}

impl Default for Focus {
    fn default() -> Self {
        Self { frame: None, reopened: None, window_active: true }
    }
}

realm_local! {
    static FRAMES: RefCell<Slab<Frame>> = RefCell::default();
    static PUMPED: RefCell<Ledger> = RefCell::default();
    static REQUESTED: RefCell<std::collections::HashMap<u32, Authority>> = RefCell::default();
    static FOCUS: RefCell<Focus> = RefCell::default();
}

fn failed(message: impl std::fmt::Display) -> Error {
    Error::new(ErrorKind::Error, format!("iframes.open: {message}"))
}

fn entitled(child: &crate::host::origin::Held) -> crate::host::j8web::entitled::Entitled {
    let realm = crate::host::origin::read(child);
    crate::host::j8web::entitled::Entitled::frame(realm.origin(), realm.is_from_app(), crate::host::dom::package())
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

fn remember(element: u32, link: &link::Link) {
    if let Some(initiator) = link.take_navigation() {
        REQUESTED.with(|r| r.borrow_mut().insert(element, initiator));
    }
}

fn initiator(element: u32, parent: &Realm) -> Authority {
    FRAMES.with(|f| f.borrow().iter().filter(|(_, frame)| frame.element == element).for_each(|(_, frame)| remember(element, &frame.link)));
    REQUESTED.with(|r| r.borrow_mut().remove(&element)).unwrap_or_else(|| Authority::of(parent))
}

fn relayed<'a>(links: impl IntoIterator<Item = &'a link::Link>) -> Option<Authority> {
    links.into_iter().filter_map(link::Link::take_ancestor).reduce(|least, other| least.meet(Some(&other)))
}

fn room() -> Option<engine::Room> {
    let (family, _) = crate::host::family::current();
    let Some(seat) = family.seat() else {
        log::warn!(
            "{}: an <iframe> past the {} frames and workers its app may run at once is not loaded",
            crate::host::rt::web_name(),
            crate::host::family::SEATS
        );
        return None;
    };
    let heap = family.heap().map(|budget| crate::host::worker::HeapShare::seated(budget, crate::host::worker::FRAME_HEAP, crate::host::j8web::heap_mb()));
    Some(engine::Room { seat, heap })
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
    let Some(room) = room() else { return Ok(Value::Null) };
    let parent = crate::host::dom::with_dom(<crate::render::Dom as Clone>::clone).ok_or_else(|| failed("no document"))?;
    let size = parent.frame_size(element).map_err(failed)?;
    let id = FRAMES.with(|f| f.borrow_mut().next_id());
    let name = format!("{}/iframe-{id}", crate::host::rt::web_name());
    let none = serde_json::Value::Object(Default::default());
    let mut grants = crate::host::web::grants_of(&none, &none);
    grants.seal = Some(crate::host::crypto::scope());
    let page = Arc::<Inbox>::default();
    let request = Request::of(&given);
    let parent_realm = crate::host::origin::current();
    let child = parent_realm.frame(request.sandbox.clone());
    let user_agent = given.get("navigator").and_then(|n| n.get("userAgent")).and_then(serde_json::Value::as_str).map(str::to_owned);
    let initiator = initiator(element, &parent_realm);
    let package = crate::host::dom::package();
    let ancestors = link::ancestors();
    let share = crate::host::backend::share();
    let load = document::Load { url: request.url.clone(), srcdoc: request.srcdoc.clone(), initiator, user_agent, package, ancestors, share };
    let origin = child.clone().held();
    let step = load.begin(&origin);
    let entitled = entitled(&origin);
    let init = described(&given, &request, &child, &name, size, &entitled);
    let link = link::Link::new(id, depth, origin.clone(), load, step);
    let platform = Arc::new(window::Embedding { parent, element, page: page.clone(), size, link: link.clone() });
    match engine::start(room, name.clone(), init, entitled, grants, platform, origin) {
        Ok(running) => {
            FRAMES.with(|f| f.borrow_mut().insert(id, Frame { _running: running, element, page, link }));
            if FOCUS.with(|f| f.borrow().reopened == Some(element)) {
                focus(Some(id));
            }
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

fn focus(frame: Option<u32>) {
    let focused = frame.and_then(|frame| FRAMES.with(|f| f.borrow().get(&frame).map(|f| Focused { frame, page: f.page.clone() })));
    set_focus(focused);
}

fn set_focus(focused: Option<Focused>) {
    let moved = FOCUS.with(|f| {
        let mut focus = f.borrow_mut();
        let moved = focus.frame.as_ref().map(|f| f.frame) != focused.as_ref().map(|f| f.frame);
        focus.frame = focused;
        focus.reopened = None;
        moved
    });
    if moved {
        crate::host::activation::let_go();
    }
}

fn focused() -> Option<(u32, Arc<Inbox>)> {
    FOCUS.with(|f| f.borrow().frame.as_ref().map(|f| (f.frame, f.page.clone())))
}

fn hit(event: &Event) -> Option<u32> {
    let (x, y) = (event.x?, event.y?);
    let element = crate::host::dom::with_dom(|dom| {
        let zoom = dom.zoom();
        dom.hit_test(x / zoom, y / zoom)
    })??;
    FRAMES.with(|f| f.borrow().iter().find(|(_, frame)| frame.element == element).map(|(id, _)| *id))
}

fn keyed(event: &Event) -> Event {
    Event { kind: event.kind.clone(), x: event.x, y: event.y, code: event.code, key: event.key.clone(), stamp: event.stamp, ..Default::default() }
}

pub(crate) fn route(events: Vec<Event>) -> (Vec<Event>, Vec<Event>) {
    let (mut kept, mut routed) = (Vec::with_capacity(events.len()), Vec::new());
    for event in events {
        match &*event.kind {
            "activate" => FOCUS.with(|f| f.borrow_mut().window_active = true),
            "deactivate" => FOCUS.with(|f| f.borrow_mut().window_active = false),
            "pointerdown" => focus(hit(&event)),
            kind if KEYS.contains(&kind) => {
                if let Some((_, page)) = focused() {
                    page.push(keyed(&event));
                    routed.push(event);
                    continue;
                }
            }
            _ => {}
        }
        kept.push(event);
    }
    (kept, routed)
}

fn relayed_focus(frame: u32, kind: &str) {
    match kind {
        "activate" => focus(Some(frame)),
        "deactivate" if FOCUS.with(|f| f.borrow().window_active) && focused().is_some_and(|(focused, _)| focused == frame) => set_focus(None),
        _ => {}
    }
}

pub(crate) fn pumped(events: &[Event]) {
    record(events, hit);
}

fn record(events: &[Event], hit: impl Fn(&Event) -> Option<u32>) {
    PUMPED.with(|p| {
        let mut ledger = p.borrow_mut();
        ledger.round += 1;
        let round = ledger.round;
        ledger.events.retain(|pumped| pumped.round + 1 >= round);
        for event in events.iter().filter(|event| FORWARDED.contains(&&*event.kind)) {
            let frame = if event.kind == "pointerdown" { hit(event) } else { None };
            ledger.events.push_back(Pumped { round, event: event.clone(), frame });
        }
        while ledger.events.len() > LEDGER {
            ledger.events.pop_front();
        }
    });
}

fn same_input(pumped: &Event, given: &Event) -> bool {
    *pumped.kind == *given.kind && pumped.key == given.key && pumped.code == given.code && pumped.button == given.button
}

fn genuine(given: &Event, frame: u32) -> Option<Event> {
    PUMPED.with(|p| {
        let mut ledger = p.borrow_mut();
        let landed = |pumped: &Pumped| pumped.event.kind != "pointerdown" || pumped.frame == Some(frame);
        let at = ledger.events.iter().position(|pumped| same_input(&pumped.event, given) && landed(pumped))?;
        ledger.events.remove(at).map(|pumped| pumped.event)
    })
}

fn placed(element: u32, pumped: Event) -> Option<Event> {
    let mut event = Event {
        kind: pumped.kind,
        x: pumped.x,
        y: pumped.y,
        button: pumped.button,
        delta_x: pumped.delta_x,
        delta_y: pumped.delta_y,
        code: pumped.code,
        key: pumped.key,
        ..Default::default()
    };
    let (Some(x), Some(y)) = (event.x, event.y) else { return Some(event) };
    let placed = crate::host::dom::with_dom(|dom| {
        let zoom = dom.zoom();
        let inside = dom.frame_point(element, x / zoom, y / zoom).ok().flatten();
        Some((zoom, inside?, dom.frame_size(element).ok()?))
    });
    let (zoom, (x, y), (width, height, _)) = placed.flatten()?;
    let within = (0.0..=f64::from(width)).contains(&x) && (0.0..=f64::from(height)).contains(&y);
    if matches!(&*event.kind, "pointerdown" | "wheel") && !within {
        return None;
    }
    (event.x, event.y) = (Some(x), Some(y));
    (event.delta_x, event.delta_y) = (event.delta_x.map(|d| d / zoom), event.delta_y.map(|d| d / zoom));
    Some(event)
}

fn input(frame: u32, given: &serde_json::Value) {
    let Some((element, page)) = FRAMES.with(|f| f.borrow().get(&frame).map(|f| (f.element, f.page.clone()))) else { return };
    let given = event_of(given);
    let event = if PASSED.contains(&&*given.kind) {
        relayed_focus(frame, &given.kind);
        Some(Event { kind: given.kind, ..Default::default() })
    } else {
        genuine(&given, frame).and_then(|pumped| placed(element, pumped))
    };
    match event {
        Some(event) => page.push(event),
        None => log::debug!("{}: an input for frame {frame} that the window did not receive is not delivered", crate::host::rt::web_name()),
    }
}

fn document_native() -> Result<Value, Error> {
    let Some((load, step, child)) = link::load() else {
        return Err(Error::new(ErrorKind::Error, "iframes.document: this is not a frame, or its document was already asked for"));
    };
    let url = match step {
        document::Step::Done(done) => return Ok(document::value(done)),
        document::Step::Fetch(url) => url,
    };
    let stopping = crate::host::webnative::page_stopping().unwrap_or_default();
    Ok(Value::Later(crate::host::binding::Later::then(
        crate::host::binding::Runner::Thread("acde-frame-document"),
        move || {
            let client = crate::runtime::FetchClient::default();
            Ok(load.fetched(url, &child, &client, &stopping))
        },
        |done| Ok(document::value(done)),
    )))
}

crate::host::binding::natives! { pub(crate) IFRAMES:
    "open" => fn open_native(args) { open(args) }
    "close" => fn close_native(args) {
        let id = args.u32(0);
        let closed = FRAMES.with(|f| f.borrow_mut().remove(&id));
        if let Some(frame) = &closed {
            remember(frame.element, &frame.link);
        }
        if focused().is_some_and(|(focused, _)| focused == id) {
            set_focus(None);
            FOCUS.with(|f| f.borrow_mut().reopened = closed.as_ref().map(|frame| frame.element));
        }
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
        let letter = link::letter(args, 0);
        let relayed = if link::NAVIGATING.contains(&letter.kind.as_str()) {
            FRAMES.with(|f| relayed(f.borrow().values().map(|frame| &*frame.link)))
        } else {
            None
        };
        link::to_parent(letter, relayed.as_ref());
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
    PUMPED.with(|p| std::mem::take(&mut *p.borrow_mut()));
    REQUESTED.with(|r| r.borrow_mut().clear());
    FOCUS.with(|f| std::mem::take(&mut *f.borrow_mut()));
    link::clear();
}
