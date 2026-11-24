use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

use crate::runtime::{Deliver, Dial, FetchClient, FetchEvent as Event};

use crate::host::bind;
use crate::host::binding::{Args, Callback, Error, ErrorKind, Input, Value};

const NAME: &str = "acde.backend";

struct Open {
    connection: u32,
    websocket: bool,
}

#[derive(Default)]
struct State {
    sockets: Option<PathBuf>,
    app: Option<String>,
    client: Option<FetchClient>,
    open: bind::Slab<Open>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn by_app(scope: &mut v8::PinScope, init: v8::Local<v8::Object>, sockets: bool) -> Option<String> {
    let channel = bind::get(scope, init, "channel").is_some_and(|value| value.is_true());
    if !cfg!(windows) || !(channel || sockets) {
        return None;
    }
    let app = bind::get(scope, init, "app").and_then(|app| v8::Local::<v8::Object>::try_from(app).ok())?;
    bind::get_string(scope, app, "id").filter(|id| !id.is_empty())
}

pub(crate) fn config_of(scope: &mut v8::PinScope, init: v8::Local<v8::Value>) -> Config {
    let init = v8::Local::<v8::Object>::try_from(init).ok();
    let sockets = init.and_then(|init| bind::get_string(scope, init, "sockets"));
    let sockets = sockets.map(PathBuf::from).filter(|dir| dir.is_absolute());
    let app = init.and_then(|init| by_app(scope, init, sockets.is_some()));
    Config { sockets, app }
}

#[derive(Clone, Default)]
pub struct Config {
    sockets: Option<PathBuf>,
    app: Option<String>,
}

pub fn config() -> Config {
    STATE.with(|s| {
        let s = s.borrow();
        Config { sockets: s.sockets.clone(), app: s.app.clone() }
    })
}

pub fn install_config(scope: &mut v8::PinScope, natives: v8::Local<v8::Object>, config: Config) {
    adopt(config);
    let backend = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, backend, BACKEND);
    bind::set(scope, natives, "backend", backend.into());
}

pub(crate) fn adopt(Config { sockets, app }: Config) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.sockets = sockets;
        s.app = app;
    });
}

pub fn clear() {
    let state = STATE.with(|s| std::mem::take(&mut *s.borrow_mut()));
    drop(state);
}

fn dial(args: &mut dyn Args, i: usize) -> Result<Dial, Error> {
    if args.is_string(i) {
        return Ok(Dial::Url(args.string(i)));
    }
    let port = args.f64(i);
    if !(0.0..=65535.0).contains(&port) || port.fract() != 0.0 {
        return Err(Error::new(ErrorKind::Range, format!("{NAME}: a port is 0 to 65535")));
    }
    if let Some(app) = STATE.with(|s| s.borrow().app.clone()) {
        return Ok(Dial::App { app, port: port as u16 });
    }
    let Some(sockets) = STATE.with(|s| s.borrow().sockets.clone()) else {
        return Err(Error::new(ErrorKind::Type, format!("{NAME}: this app has no backend")));
    };
    Ok(Dial::Socket(sockets.join(format!("{port}.sock")).to_string_lossy().into_owned()))
}

fn headers(args: &mut dyn Args, i: usize) -> Result<Vec<Vec<String>>, Error> {
    let pair = |pair: &Input| match pair {
        Input::Array(items) => items.iter().map(|item| item.as_str().map(String::from)).collect::<Option<Vec<String>>>(),
        _ => None,
    };
    let list = match args.input(i) {
        Input::Array(pairs) => pairs.iter().map(pair).collect::<Option<Vec<_>>>(),
        _ => None,
    };
    list.ok_or_else(|| Error::new(ErrorKind::Type, format!("{NAME}: headers are [name, value] pairs")))
}

fn event_value(event: Event) -> Value {
    let fields = match event {
        Event::Head { status, status_text, headers } => {
            let headers = headers.into_iter().map(|(name, value)| Value::from(vec![name, value])).collect();
            vec![("type", "head".into()), ("status", status.into()), ("statusText", status_text.into()), ("headers", Value::Array(headers))]
        }
        Event::Chunk(data) => vec![("type", "chunk".into()), ("data", Value::Uint8(data))],
        Event::End => vec![("type", "end".into())],
        Event::Open { protocol, extensions } => vec![("type", "open".into()), ("protocol", protocol.into()), ("extensions", extensions.into())],
        Event::Text(text) => vec![("type", "message".into()), ("text", text.into())],
        Event::Binary(data) => vec![("type", "message".into()), ("data", Value::Uint8(data))],
        Event::Close { code, reason, clean } => vec![("type", "close".into()), ("code", code.into()), ("reason", reason.into()), ("wasClean", clean.into())],
        Event::Error(message) => vec![("type", "error".into()), ("message", message.into())],
    };
    Value::Object(fields)
}

fn arrived(id: u32, event: Event) -> Option<Vec<Value>> {
    let (ends_request, ends_websocket) = (matches!(event, Event::End | Event::Error(_)), matches!(event, Event::Close { .. }));
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let open = s.open.get(&id)?;
        if (open.websocket && ends_websocket) || (!open.websocket && ends_request) {
            s.open.remove(&id);
        }
        Some(())
    })?;
    Some(vec![event_value(event)])
}

fn open(on_event: Option<Callback>, websocket: bool, start: impl FnOnce(&FetchClient, Deliver) -> Result<u32, String>) -> Result<Value, Error> {
    let Some(on_event) = on_event else {
        return Err(Error::new(ErrorKind::Type, format!("{NAME}: onEvent is not a function")));
    };
    let id = STATE.with(|s| s.borrow_mut().open.next_id());
    let deliver: Deliver = Arc::new(move |event, taken| on_event.call_with(move || arrived(id, event), move || _ = taken.send(())));
    let started = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let client = s.client.get_or_insert_with(FetchClient::default);
        start(client, deliver)
    });
    let connection = started.map_err(|message| Error::new(ErrorKind::Type, format!("{NAME}: {message}")))?;
    STATE.with(|s| s.borrow_mut().open.insert(id, Open { connection, websocket }));
    Ok(id.into())
}

fn connection(args: &mut dyn Args, websocket: bool) -> Option<u32> {
    let id = args.f64(0) as u32;
    STATE.with(|s| s.borrow().open.get(&id).filter(|o| !websocket || o.websocket).map(|o| o.connection))
}

crate::host::binding::natives! { pub(crate) BACKEND:
    "request" => fn request(args) {
        let to = dial(args, 0)?;
        let method = args.string(1);
        let path = args.string(2);
        let headers = headers(args, 3)?;
        let body = if args.given(4) {
            match args.bytes(4) {
                Some(bytes) => Some(ntex::util::Bytes::from(bytes)),
                None => return Err(Error::new(ErrorKind::Type, format!("{NAME}: the body is a Uint8Array or null"))),
            }
        } else {
            None
        };
        let on_event = args.callback(5);
        open(on_event, false, |client, deliver| client.request(to, method, path, headers, body, deliver))
    }
    "websocket" => fn websocket(args) {
        let to = dial(args, 0)?;
        let path = args.string(1);
        let headers = headers(args, 2)?;
        let Some(protocols) = args.strings(3) else {
            return Err(Error::new(ErrorKind::Type, format!("{NAME}: protocols are strings")));
        };
        let on_event = args.callback(4);
        open(on_event, true, |client, deliver| client.websocket(to, path, headers, protocols, deliver))
    }
    "abort" => fn abort(args) {
        let id = args.f64(0) as u32;
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            if let (Some(open), Some(client)) = (s.open.remove(&id), s.client.as_ref()) {
                client.abort(open.connection);
            }
        });
        Ok(Value::Undefined)
    }
    "send" => fn send(args) {
        let Some(connection) = connection(args, true) else { return Ok(Value::Undefined) };
        let data = match args.bytes(1) {
            Some(bytes) => Err(bytes),
            None => Ok(args.string(1)),
        };
        STATE.with(|s| {
            let s = s.borrow();
            let Some(client) = s.client.as_ref() else { return };
            match data {
                Ok(text) => client.send_text(connection, text),
                Err(bytes) => client.send_binary(connection, bytes),
            }
        });
        Ok(Value::Undefined)
    }
    "close" => fn close(args) {
        let Some(connection) = connection(args, true) else { return Ok(Value::Undefined) };
        let code = if args.given(1) { Some(args.f64(1)) } else { None };
        let code = match code {
            None => None,
            Some(code) if (0.0..=u32::MAX as f64).contains(&code) && code.fract() == 0.0 => Some(code as u32),
            Some(code) => return Err(Error::new(ErrorKind::Range, format!("close code {code} may not be sent"))),
        };
        let reason = if args.given(2) { Some(args.string(2)) } else { None };
        let closed = STATE.with(|s| s.borrow().client.as_ref().map(|client| client.close(connection, code, reason)));
        match closed {
            Some(Err(message)) => Err(Error::new(ErrorKind::Range, format!("{NAME}: {message}"))),
            _ => Ok(Value::Undefined),
        }
    }
}
