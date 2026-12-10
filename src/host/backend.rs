use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures_channel::oneshot;

use crate::runtime::{
    Deliver, Dial, FetchClient, FetchDestination, FetchEvent as Event, FetchMode, FetchPolicy, FetchRedirect, FetchShare, Piece, Sent, Upload,
};

use crate::host::binding::{Args, Callback, Error, ErrorKind, Input, Later, Settle, Slab, Value};
use crate::host::sealed::{self, Sealed};

const NAME: &str = "acde.backend";
const MAX_PIECE: usize = 1 << 20;

struct Open {
    connection: u32,
    websocket: bool,
    upload: Option<async_channel::Sender<Sent>>,
}

struct Ack(Option<Settle>);

impl Ack {
    fn taken(mut self) {
        if let Some(settle) = self.0.take() {
            settle.ok(true.into());
        }
    }
}

impl Drop for Ack {
    fn drop(&mut self) {
        if let Some(settle) = self.0.take() {
            settle.ok(false.into());
        }
    }
}

#[derive(Default)]
struct State {
    sockets: Option<PathBuf>,
    app: Option<String>,
    window: Option<u64>,
    share: FetchShare,
    client: Option<FetchClient>,
    open: Slab<Open>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn by_app(init: &serde_json::Value, sockets: bool) -> Option<String> {
    if let Some(route) = init.get("backendRoute").and_then(serde_json::Value::as_str).filter(|route| crate::host::app_backend::is_route(route)) {
        return Some(route.to_owned());
    }
    let channel = init.get("channel").and_then(serde_json::Value::as_bool) == Some(true);
    if !cfg!(windows) || !(channel || sockets) {
        return None;
    }
    init.get("app")?.get("id")?.as_str().filter(|id| !id.is_empty()).map(str::to_owned)
}

pub(crate) fn config_of(init: &serde_json::Value) -> Config {
    let sockets = init.get("sockets").and_then(serde_json::Value::as_str).map(PathBuf::from).filter(|dir| dir.is_absolute());
    let app = by_app(init, sockets.is_some());
    let window =
        (init.get("kind").and_then(serde_json::Value::as_str) == Some("window")).then(|| init.get("window").and_then(serde_json::Value::as_u64)).flatten();
    Config { sockets, app, window, share: FetchShare::default() }
}

#[derive(Clone, Default)]
pub struct Config {
    sockets: Option<PathBuf>,
    app: Option<String>,
    window: Option<u64>,
    share: FetchShare,
}

pub fn config() -> Config {
    STATE.with(|s| {
        let s = s.borrow();
        Config { sockets: s.sockets.clone(), app: s.app.clone(), window: s.window, share: s.share.clone() }
    })
}

pub(crate) fn frame_config() -> Config {
    Config { share: share(), ..Config::default() }
}

pub(crate) fn share() -> FetchShare {
    STATE.with(|s| s.borrow().share.clone())
}

/// the header that names the window a request to the app's own backend comes from; the runtime writes it, a page cannot
pub const WINDOW_HEADER: &str = "acde-window";

fn is_backend(to: &Dial) -> bool {
    matches!(to, Dial::Socket(_) | Dial::App { .. })
}

fn stamped(to: &Dial, mut headers: Vec<Vec<String>>) -> Vec<Vec<String>> {
    if !is_backend(to) {
        return headers;
    }
    headers.retain(|pair| !pair.first().is_some_and(|name| name.eq_ignore_ascii_case(WINDOW_HEADER)));
    if let Some(window) = STATE.with(|s| s.borrow().window) {
        headers.push(vec![WINDOW_HEADER.to_owned(), window.to_string()]);
    }
    headers
}

struct Credentials {
    jar: Arc<crate::storage::CookieJar>,
    target: String,
}

fn credentials(to: &Dial, path: &str, wanted: bool) -> Option<Credentials> {
    let own_backend = is_backend(to) && (path.is_empty() || path.starts_with('/'));
    if !wanted || !own_backend {
        return None;
    }
    Some(Credentials { jar: crate::host::storage::jar(), target: path.to_owned() })
}

fn is_cookie_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("cookie") || name.eq_ignore_ascii_case("cookie2")
}

fn is_set_cookie_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("set-cookie") || name.eq_ignore_ascii_case("set-cookie2")
}

fn with_cookies(mut headers: Vec<Vec<String>>, credentials: Option<&Credentials>) -> Vec<Vec<String>> {
    headers.retain(|pair| !pair.first().is_some_and(|name| is_cookie_header(name)));
    if let Some(Credentials { jar, target }) = credentials {
        let cookie = jar.header(target, crate::storage::Access::Http, crate::storage::now_ms());
        if !cookie.is_empty() {
            headers.push(vec!["cookie".to_owned(), cookie]);
        }
    }
    headers
}

fn received(event: Event, credentials: Option<&Credentials>) -> Event {
    let Event::Head { status, status_text, headers } = event else { return event };
    let mut kept = Vec::with_capacity(headers.len());
    for (name, value) in headers {
        if !is_set_cookie_header(&name) {
            kept.push((name, value));
        } else if let Some(Credentials { jar, target }) = credentials
            && name.eq_ignore_ascii_case("set-cookie")
        {
            jar.store(&value, target, crate::storage::Access::Http, crate::storage::now_ms());
        }
    }
    Event::Head { status, status_text, headers: kept }
}

fn scheme_request(to: &Dial, path: String, headers: Vec<Vec<String>>) -> Result<(String, Vec<Vec<String>>), Error> {
    if !is_backend(to) {
        return Ok((path, headers));
    }
    crate::host::schemes::backend_request(&path, headers).map_err(|message| Error::new(ErrorKind::Type, format!("{NAME}: {message}")))
}

struct Asked {
    host: Option<String>,
    origin: Option<String>,
    referer: bool,
    preflight: Vec<Vec<String>>,
}

fn is_preflight_value(name: &str, value: &str) -> bool {
    match name {
        "access-control-request-method" => crate::runtime::is_token(value),
        _ => value.split(',').map(str::trim).all(crate::runtime::is_token),
    }
}

fn asked(method: Option<&str>, headers: &mut Vec<Vec<String>>) -> Asked {
    let mut asked = Asked { host: None, origin: None, referer: false, preflight: Vec::new() };
    let options = method.is_some_and(|method| method.eq_ignore_ascii_case("OPTIONS"));
    headers.retain(|pair| {
        let [name, value] = pair.as_slice() else { return true };
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "host" => asked.host = Some(value.trim().to_owned()),
            "origin" => asked.origin = Some(value.trim().to_owned()),
            "referer" => asked.referer = true,
            "access-control-request-method" | "access-control-request-headers" if options && is_preflight_value(&lower, value.trim()) => {
                asked.preflight.push(vec![lower.clone(), value.trim().to_owned()]);
            }
            _ => return !crate::runtime::forbidden_header(name, value),
        }
        false
    });
    asked
}

fn backend_host(asked: Option<&str>, port: Option<u16>) -> String {
    let with_port = port.map(|port| format!("localhost:{port}"));
    match asked {
        Some(host) if with_port.as_deref() == Some(host) => host.to_owned(),
        _ => "localhost".to_owned(),
    }
}

fn backend_origin(realm: &crate::host::origin::Realm, scheme: bool, host: &str, asked: Option<&str>) -> String {
    let own = realm.origin().serialized();
    let home = !scheme && realm.origin().tuple() == Some(crate::host::origin::HOME);
    match asked {
        Some("null") => "null".to_owned(),
        Some(given) if home && given == crate::host::origin::HOME => given.to_owned(),
        _ if home => format!("http://{host}"),
        _ => own,
    }
}

fn outgoing(
    to: &Dial,
    port: Option<u16>,
    method: Option<&str>,
    path: String,
    mut headers: Vec<Vec<String>>,
    credentials: Option<&Credentials>,
) -> Result<(String, Vec<Vec<String>>), Error> {
    if !is_backend(to) {
        let (path, headers) = scheme_request(to, path, with_cookies(headers, credentials))?;
        return Ok((path, stamped(to, headers)));
    }
    let asked = asked(method, &mut headers);
    let scheme = !(path.is_empty() || path.starts_with('/'));
    let (path, headers) = scheme_request(to, path, with_cookies(headers, credentials))?;
    let mut headers = stamped(to, headers);
    if !scheme {
        headers.push(vec!["host".to_owned(), backend_host(asked.host.as_deref(), port)]);
    }
    let host = headers.iter().rev().find(|pair| pair[0].eq_ignore_ascii_case("host")).map(|pair| pair[1].clone()).unwrap_or_default();
    let realm = crate::host::origin::current();
    let safe = method.is_some_and(|method| method.eq_ignore_ascii_case("GET") || method.eq_ignore_ascii_case("HEAD"));
    if asked.origin.is_some() || !safe {
        headers.push(vec!["origin".to_owned(), backend_origin(&realm, scheme, &host, asked.origin.as_deref())]);
    }
    let own = realm.origin().serialized();
    if asked.referer && own != "null" {
        headers.push(vec!["referer".to_owned(), format!("{own}/")]);
    }
    headers.extend(asked.preflight);
    Ok((path, headers))
}

pub(crate) fn adopt(Config { sockets, app, window, share }: Config) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.sockets = sockets;
        s.app = app;
        s.window = window;
        s.share = share;
    });
}

pub fn clear() {
    let state = STATE.with(|s| std::mem::take(&mut *s.borrow_mut()));
    drop(state);
    sealed::clear();
}

fn option<'a>(options: &'a serde_json::Value, name: &str) -> &'a str {
    options.get(name).and_then(serde_json::Value::as_str).unwrap_or_default()
}

fn policy(options: &serde_json::Value) -> FetchPolicy {
    let realm = crate::host::origin::current();
    let mode = match option(options, "mode") {
        "no-cors" | "script" => FetchMode::NoCors,
        "same-origin" => FetchMode::SameOrigin,
        _ => FetchMode::Cors,
    };
    let redirect = match option(options, "redirect") {
        "error" => FetchRedirect::Error,
        "manual" => FetchRedirect::Manual,
        _ => FetchRedirect::Follow,
    };
    FetchPolicy {
        origin: realm.origin().tuple().map(str::to_owned),
        mode,
        destination: FetchDestination::asked(option(options, "destination")),
        credentials: option(options, "credentials") == "include",
        redirect,
        reach: realm.reach(),
        tainted: options.get("tainted").and_then(serde_json::Value::as_bool) == Some(true),
        unreachable: vec![crate::host::origin::HOME.to_owned()],
        served: realm
            .is_from_app()
            .then(|| {
                crate::host::dom::package_served(
                    crate::host::dom::package(),
                    crate::host::dom::Allowance { system: realm.is_app_owned(), most: crate::host::dom::read_budget() },
                )
            })
            .flatten(),
        share: STATE.with(|s| s.borrow().share.clone()),
        consumer: options.get("consumer").and_then(serde_json::Value::as_u64).and_then(|id| u32::try_from(id).ok()),
    }
}

fn dial(args: &mut dyn Args, i: usize, options: Option<usize>) -> Result<(Dial, Option<u16>), Error> {
    if args.is_string(i) {
        let given = options.filter(|&at| args.given(at)).and_then(|at| args.json(at)).unwrap_or_default();
        return Ok((Dial::Web { url: args.string(i), policy: policy(&given) }, None));
    }
    let port = args.f64(i);
    if !(0.0..=65535.0).contains(&port) || port.fract() != 0.0 {
        return Err(Error::new(ErrorKind::Range, format!("{NAME}: a port is 0 to 65535")));
    }
    if crate::host::origin::held().is_some_and(|held| !crate::host::origin::read(&held).is_app_owned()) {
        return Err(Error::new(ErrorKind::Type, format!("{NAME}: only a document of the app's own origin reaches the app's backend")));
    }
    if let Some(app) = STATE.with(|s| s.borrow().app.clone()) {
        return Ok((Dial::App { app, port: port as u16 }, Some(port as u16)));
    }
    let Some(sockets) = STATE.with(|s| s.borrow().sockets.clone()) else {
        return Err(Error::new(ErrorKind::Type, format!("{NAME}: this app has no backend")));
    };
    Ok((Dial::Socket(sockets.join(format!("{port}.sock")).to_string_lossy().into_owned()), Some(port as u16)))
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
        Event::Chunk(data) => vec![("type", "chunk".into()), ("data", data.into())],
        Event::End => vec![("type", "end".into())],
        Event::Open { protocol, extensions } => vec![("type", "open".into()), ("protocol", protocol.into()), ("extensions", extensions.into())],
        Event::Text(text) => vec![("type", "message".into()), ("text", text.into())],
        Event::Binary(data) => vec![("type", "message".into()), ("data", data.into())],
        Event::Close { code, reason, clean } => vec![("type", "close".into()), ("code", code.into()), ("reason", reason.into()), ("wasClean", clean.into())],
        Event::Error(message) => {
            if message != crate::runtime::BLOCKED {
                log::warn!("{}: a request failed: {message}", crate::host::rt::web_name());
            }
            vec![("type", "error".into()), ("message", crate::runtime::NETWORK_ERROR.into())]
        }
        Event::Sealed { body, destination, encoding, consumer, held } => {
            kept(Sealed { body: sealed::Body::Whole(body), destination, encoding, consumer, _held: held })
        }
        Event::SealedMedia(media) => kept(Sealed {
            consumer: media.consumer(),
            body: sealed::Body::Media(media),
            destination: FetchDestination::Media,
            encoding: encoding_rs::UTF_8,
            _held: FetchShare::default().hold(),
        }),
        Event::Response { status, status_text, headers, url, redirected, tainting } => {
            let headers = headers.into_iter().map(|(name, value)| Value::from(vec![name, value])).collect();
            vec![
                ("type", "head".into()),
                ("status", status.into()),
                ("statusText", status_text.into()),
                ("headers", Value::Array(headers)),
                ("url", url.into()),
                ("redirected", redirected.into()),
                ("tainting", tainting.name().into()),
            ]
        }
    };
    Value::Object(fields)
}

fn kept(sealed: Sealed) -> Vec<(&'static str, Value)> {
    match sealed::hold(sealed) {
        Ok(handle) => vec![("type", "sealed".into()), ("handle", handle.into())],
        Err(message) => {
            log::warn!("{}: a response was not kept: {message}", crate::host::rt::web_name());
            vec![("type", "error".into()), ("message", crate::runtime::NETWORK_ERROR.into())]
        }
    }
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

fn open(
    on_event: Option<Callback>,
    websocket: bool,
    upload: Option<async_channel::Sender<Sent>>,
    credentials: Option<Credentials>,
    start: impl FnOnce(&FetchClient, Deliver) -> Result<u32, String>,
) -> Result<Value, Error> {
    let Some(on_event) = on_event else {
        return Err(Error::new(ErrorKind::Type, format!("{NAME}: onEvent is not a function")));
    };
    let id = STATE.with(|s| s.borrow_mut().open.next_id());
    let deliver: Deliver = Arc::new(move |event, taken| {
        let event = received(event, credentials.as_ref());
        on_event.call_with(move || arrived(id, event), move || _ = taken.send(()))
    });
    let started = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let client = s.client.get_or_insert_with(FetchClient::default);
        start(client, deliver)
    });
    let connection = started.map_err(|message| Error::new(ErrorKind::Type, format!("{NAME}: {message}")))?;
    STATE.with(|s| s.borrow_mut().open.insert(id, Open { connection, websocket, upload }));
    Ok(id.into())
}

fn one_body(events: Vec<Event>) -> (Vec<Event>, usize, usize) {
    let (chunks, bytes) = events.iter().fold((0, 0), |(n, len), e| match e {
        Event::Chunk(data) => (n + 1, len + data.len()),
        _ => (n, len),
    });
    if chunks < 2 {
        return (events, chunks, bytes);
    }
    let mut joined: Option<Vec<u8>> = None;
    let mut out = Vec::with_capacity(events.len() - chunks + 1);
    for event in events {
        match (event, &mut joined) {
            (Event::Chunk(data), Some(body)) => body.extend_from_slice(&data),
            (Event::Chunk(mut data), None) => {
                data.reserve_exact(bytes - data.len());
                joined = Some(data);
            }
            (other, _) => {
                if let Some(body) = joined.take() {
                    out.push(Event::Chunk(body));
                }
                out.push(other);
            }
        }
    }
    if let Some(body) = joined {
        out.push(Event::Chunk(body));
    }
    (out, chunks, bytes)
}

/// the most a blocking request reads (head, chunks): more aborts it with an `Error`. It all lands in the worker's memory at once
/// (importScripts runs it as one string), so a backend cannot make a worker hold more than this
const BLOCKING_MAX_BYTES: usize = 256 << 20;

/// a request made and waited for on this (a worker's) thread: its events up to its `End` or `Error`. The exchange runs on the
/// runtime's executor thread like any other, so waiting here cannot hold it up. Each event is acknowledged only once this thread
/// has taken it (the exchange reads no further until then), and more than [`BLOCKING_MAX_BYTES`] aborts it. The wait gives up
/// (aborting the exchange, ending with an `Error`) as soon as the worker is stopping, since terminating the worker's script does
/// not interrupt it
fn blocking(
    to: Dial,
    method: String,
    path: String,
    headers: Vec<Vec<String>>,
    body: Option<ntex::util::Bytes>,
    stopping: &AtomicBool,
    credentials: Option<&Credentials>,
) -> Blocked {
    let Blocked { events, held } = blocking_capped(to, method, path, headers, body, stopping, BLOCKING_MAX_BYTES);
    Blocked { events: events.into_iter().map(|event| received(event, credentials)).collect(), held }
}

struct Blocked {
    events: Vec<Event>,
    held: crate::runtime::FetchHeld,
}

fn blocking_capped(
    to: Dial,
    method: String,
    path: String,
    headers: Vec<Vec<String>>,
    body: Option<ntex::util::Bytes>,
    stopping: &AtomicBool,
    max_bytes: usize,
) -> Blocked {
    use std::sync::mpsc::RecvTimeoutError;
    const POLL: std::time::Duration = std::time::Duration::from_millis(20);
    let (tx, rx) = std::sync::mpsc::channel::<(Event, oneshot::Sender<()>)>();
    // the executor only queues the event with its acknowledgement; it awaits that acknowledgement, never blocks on it
    let deliver: Deliver = Arc::new(move |event, taken| tx.send((event, taken)).is_ok());
    let started = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let client = s.client.get_or_insert_with(FetchClient::default);
        client.request(to, method, path, headers, body.map(Upload::Bytes), deliver)
    });
    let mut held = STATE.with(|s| s.borrow().share.hold());
    let connection = match started {
        Ok(connection) => connection,
        Err(message) => return Blocked { events: vec![Event::Error(message)], held },
    };
    let abort = |events: &mut Vec<Event>, why: String| {
        STATE.with(|s| s.borrow().client.as_ref().map(|client| client.abort(connection)));
        events.push(Event::Error(why));
    };
    let mut events = Vec::new();
    let mut bytes = 0usize;
    loop {
        if stopping.load(Ordering::SeqCst) {
            abort(&mut events, "the worker is stopping".into());
            break;
        }
        match rx.recv_timeout(POLL) {
            Ok((event, taken)) => {
                let size = match &event {
                    Event::Chunk(data) | Event::Sealed { body: data, .. } => data.len(),
                    Event::Head { headers, .. } | Event::Response { headers, .. } => headers.iter().map(|(n, v)| n.len() + v.len()).sum(),
                    _ => 0,
                };
                bytes += size;
                if bytes > max_bytes {
                    abort(&mut events, format!("the response is larger than {} MiB", max_bytes >> 20));
                    break;
                }
                let sealed = matches!(event, Event::Sealed { .. } | Event::SealedMedia(_));
                if !sealed && let Err(short) = held.grow(size) {
                    abort(&mut events, short.to_string());
                    break;
                }
                let last = matches!(event, Event::End | Event::Error(_));
                events.push(event);
                _ = taken.send(());
                if last {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                events.push(Event::Error("the connection closed before the response ended".into()));
                break;
            }
        }
    }
    Blocked { events, held }
}

fn idle_while<T>(_page: bool, wait: impl FnOnce() -> T) -> T {
    wait()
}

fn connection(args: &mut dyn Args, websocket: bool) -> Option<u32> {
    let id = args.f64(0) as u32;
    STATE.with(|s| s.borrow().open.get(&id).filter(|o| !websocket || o.websocket).map(|o| o.connection))
}

crate::host::binding::natives! { pub(crate) BACKEND:
    "request" => fn request(args) {
        let (to, port) = dial(args, 0, Some(7))?;
        let method = args.string(1);
        let path = args.string(2);
        let headers = headers(args, 3)?;
        let (body, upload) = if !args.given(4) {
            (None, None)
        } else if let Some(bytes) = args.bytes(4) {
            (Some(Upload::Bytes(ntex::util::Bytes::from(bytes))), None)
        } else if let Input::Number(size) = args.input(4) {
            let size = (size >= 0.0 && size.fract() == 0.0 && size <= u64::MAX as f64).then_some(size as u64);
            let (sender, pieces) = crate::runtime::pieces();
            (Some(Upload::Stream { size, pieces }), Some(sender))
        } else {
            return Err(Error::new(ErrorKind::Type, format!("{NAME}: the body is a Uint8Array, the size of a streamed body (-1 when unknown) or null")));
        };
        let credentials = credentials(&to, &path, args.bool(6));
        let (path, headers) = outgoing(&to, port, Some(&method), path, headers, credentials.as_ref())?;
        let on_event = args.callback(5);
        open(on_event, false, upload, credentials, |client, deliver| client.request(to, method, path, headers, body, deliver))
    }
    "write" => fn write(args) {
        let id = args.f64(0) as u32;
        let Some(bytes) = args.bytes(1) else {
            return Err(Error::new(ErrorKind::Type, format!("{NAME}: a body piece is a Uint8Array")));
        };
        if bytes.len() > MAX_PIECE {
            return Err(Error::new(ErrorKind::Range, format!("{NAME}: a body piece is at most {MAX_PIECE} bytes")));
        }
        let Some(upload) = STATE.with(|s| s.borrow().open.get(&id).and_then(|open| open.upload.clone())) else {
            return Ok(false.into());
        };
        let (later, settle) = Later::deferred();
        let ack = Ack(Some(settle));
        let piece = Piece { bytes: ntex::util::Bytes::from(bytes), taken: Box::new(move || ack.taken()) };
        match upload.try_send(Sent::Piece(piece)) {
            Ok(()) => Ok(Value::Later(later)),
            Err(async_channel::TrySendError::Full(_)) => {
                Err(Error::new(ErrorKind::Error, format!("{NAME}: at most {} body pieces wait at once", crate::runtime::PIECES_IN_FLIGHT)))
            }
            Err(async_channel::TrySendError::Closed(_)) => Ok(Value::Later(later)),
        }
    }
    "finish" => fn finish(args) {
        let id = args.f64(0) as u32;
        let failed = args.given(1).then(|| args.string(1));
        let upload = STATE.with(|s| s.borrow_mut().open.get_mut(&id).and_then(|open| open.upload.take()));
        if let Some(upload) = upload {
            _ = upload.try_send(failed.map_or(Sent::End, Sent::Failed));
        }
        Ok(Value::Undefined)
    }
    "requestSync" => fn request_sync(args) {
        let (to, port) = dial(args, 0, Some(6))?;
        let (stopping, page) = match crate::host::worker::stopping() {
            Some(stopping) => (stopping, false),
            None => match crate::host::webnative::page_stopping() {
                Some(stopping) if is_backend(&to) => (stopping, true),
                Some(_) => return Err(Error::new(ErrorKind::Type, format!("{NAME}: a page blocks only on its app's own backend, not the network"))),
                None => return Err(Error::new(ErrorKind::Type, format!("{NAME}: a synchronous request blocks its thread, so only a worker or a page may make one"))),
            },
        };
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
        let credentials = credentials(&to, &path, args.bool(5));
        let (path, headers) = outgoing(&to, port, Some(&method), path, headers, credentials.as_ref())?;
        let started = std::time::Instant::now();
        let shown = log::log_enabled!(target: "perf::sync", log::Level::Debug).then(|| path.clone());
        let Blocked { events, held } = idle_while(page, || blocking(to, method, path, headers, body, &stopping, credentials.as_ref()));
        let (events, chunks, bytes) = one_body(events);
        if let Some(path) = shown {
            let ms = crate::log::since_ms(started);
            log::debug!(target: "perf::sync", "{} {path} bytes={bytes} chunks={chunks} ms={ms:.3}", crate::host::rt::web_name());
        }
        let values = Value::Array(events.into_iter().map(event_value).collect());
        drop(held);
        Ok(values)
    }
    "websocket" => fn websocket(args) {
        let (to, port) = dial(args, 0, None)?;
        let path = args.string(1);
        let headers = headers(args, 2)?;
        let Some(protocols) = args.strings(3) else {
            return Err(Error::new(ErrorKind::Type, format!("{NAME}: protocols are strings")));
        };
        let credentials = credentials(&to, &path, args.bool(5));
        let (path, headers) = outgoing(&to, port, None, path, headers, credentials.as_ref())?;
        let on_event = args.callback(4);
        open(on_event, true, None, credentials, |client, deliver| client.websocket(to, path, headers, protocols, deliver))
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

#[cfg(test)]
mod dial_tests;

#[cfg(test)]
mod hold_error_tests;

#[cfg(all(test, unix))]
mod share_tests;

#[cfg(all(test, unix))]
pub(crate) mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;
    use std::time::{Duration, Instant};

    fn listen() -> (String, UnixListener) {
        // /tmp, not temp_dir(): macOS's is too long for a socket path
        let dir = std::path::Path::new("/tmp").join(format!("acde-be-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]));
        std::fs::create_dir_all(&dir).expect("scratch directory");
        let path = dir.join("3000.sock");
        let listener = UnixListener::bind(&path).expect("bind");
        (path.to_string_lossy().into_owned(), listener)
    }

    fn get(socket: &str, stopping: &AtomicBool) -> Vec<Event> {
        let headers = vec![vec!["host".to_owned(), "localhost".to_owned()]];
        blocking(Dial::Socket(socket.to_owned()), "GET".into(), "/lib.js".into(), headers, None, stopping, None).events
    }

    #[test]
    fn a_blocking_response_hands_its_body_over_as_one_chunk() {
        let head = || Event::Head { status: 200, status_text: "OK".into(), headers: Vec::new() };
        let (events, chunks, bytes) =
            one_body(vec![head(), Event::Chunk(b"ab".to_vec()), Event::Chunk(b"c".to_vec()), Event::Chunk(b"de".to_vec()), Event::End]);
        assert_eq!((chunks, bytes), (3, 5));
        assert!(matches!(events.as_slice(), [Event::Head { .. }, Event::Chunk(body), Event::End] if body == b"abcde"));
        let (events, ..) = one_body(vec![head(), Event::Chunk(b"ab".to_vec()), Event::Chunk(b"c".to_vec()), Event::Error("reset".into())]);
        assert!(matches!(events.as_slice(), [Event::Head { .. }, Event::Chunk(body), Event::Error(_)] if body == b"abc"), "what came before an error");
        let (events, chunks, _) = one_body(vec![head(), Event::End]);
        assert!(chunks == 0 && events.len() == 2);
    }

    #[test]
    fn a_blocking_request_returns_the_whole_response() {
        let (socket, listener) = listen();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut line = String::new();
            while reader.read_line(&mut line).expect("read") > 2 {
                line.clear();
            }
            let mut stream = stream;
            stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/javascript\r\ncontent-length: 14\r\n\r\nself.lib = 42;").expect("write");
        });
        let events = get(&socket, &AtomicBool::new(false));
        server.join().expect("server");
        _ = std::fs::remove_dir_all(std::path::Path::new(&socket).parent().expect("its directory"));
        let Some(Event::Head { status, .. }) = events.first() else { panic!("a head first: {events:?}") };
        assert_eq!(*status, 200);
        let body: Vec<u8> = events.iter().filter_map(|e| if let Event::Chunk(data) = e { Some(data.clone()) } else { None }).flatten().collect();
        assert_eq!(body, b"self.lib = 42;");
        assert!(matches!(events.last(), Some(Event::End)), "{events:?}");
    }

    #[test]
    fn a_stopping_worker_stops_waiting_for_a_response_that_never_comes() {
        let (socket, listener) = listen();
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = stopping.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            stop.store(true, Ordering::SeqCst);
        });
        let started = Instant::now();
        let events = get(&socket, &stopping);
        assert!(started.elapsed() < Duration::from_secs(2), "it waited {:?}", started.elapsed());
        assert!(matches!(events.last(), Some(Event::Error(message)) if message.contains("stopping")), "{events:?}");
        drop(listener);
        _ = std::fs::remove_dir_all(std::path::Path::new(&socket).parent().expect("its directory"));
    }

    #[test]
    fn a_response_past_the_cap_is_aborted() {
        let (socket, listener) = listen();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut line = String::new();
            while reader.read_line(&mut line).expect("read") > 2 {
                line.clear();
            }
            let mut stream = stream;
            _ = stream.write_all(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n");
            // endless 64 KiB chunks until the client goes away
            let chunk = vec![b'x'; 64 << 10];
            while stream
                .write_all(format!("{:x}\r\n", chunk.len()).as_bytes())
                .and_then(|_| stream.write_all(&chunk))
                .and_then(|_| stream.write_all(b"\r\n"))
                .is_ok()
            {}
        });
        let headers = vec![vec!["host".to_owned(), "localhost".to_owned()]];
        let events = blocking_capped(Dial::Socket(socket.clone()), "GET".into(), "/big.js".into(), headers, None, &AtomicBool::new(false), 1 << 20).events;
        let read: usize = events.iter().map(|e| if let Event::Chunk(data) = e { data.len() } else { 0 }).sum();
        assert!(read <= 1 << 20, "kept {read} bytes");
        assert!(matches!(events.last(), Some(Event::Error(message)) if message.contains("larger")), "{:?}", events.last());
        server.join().expect("the server stops once the client is gone");
        _ = std::fs::remove_dir_all(std::path::Path::new(&socket).parent().expect("its directory"));
    }

    #[test]
    fn backend_cookies_stay_in_the_runtime_and_set_cookie_never_reaches_the_page() {
        let (socket, listener) = listen();
        let server = std::thread::spawn(move || {
            let replies: [&[u8]; 2] = [
                b"HTTP/1.1 200 OK\r\nset-cookie: sid=1; Path=/; HttpOnly\r\nSet-Cookie: theme=dark\r\nx-kept: 1\r\nconnection: close\r\ncontent-length: 0\r\n\r\n",
                b"HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: 0\r\n\r\n",
            ];
            let mut seen = Vec::new();
            for reply in replies {
                let (stream, _) = listener.accept().expect("accept");
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let (mut head, mut line) = (String::new(), String::new());
                while reader.read_line(&mut line).expect("read") > 2 {
                    head.push_str(&line.to_ascii_lowercase());
                    line.clear();
                }
                let mut stream = stream;
                stream.write_all(reply).expect("write");
                seen.push(head);
            }
            seen
        });
        let credentials = Credentials { jar: crate::storage::CookieJar::open(None, 0.0), target: "/login".into() };
        let send = |headers: Vec<Vec<String>>| {
            let headers = with_cookies(headers, Some(&credentials));
            blocking(Dial::Socket(socket.clone()), "GET".into(), "/login".into(), headers, None, &AtomicBool::new(false), Some(&credentials)).events
        };
        let host = || vec!["host".to_owned(), "localhost".to_owned()];
        let first = send(vec![host(), vec!["Cookie".to_owned(), "forged=1".to_owned()]]);
        let second = send(vec![host()]);
        let seen = server.join().expect("server");
        _ = std::fs::remove_dir_all(std::path::Path::new(&socket).parent().expect("its directory"));
        let Some(Event::Head { headers, .. }) = first.first() else { panic!("a head first: {first:?}") };
        assert!(headers.iter().all(|(name, _)| !is_set_cookie_header(name)), "{headers:?}");
        assert!(headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("x-kept")), "{headers:?}");
        assert!(matches!(second.first(), Some(Event::Head { status: 200, .. })), "{second:?}");
        assert!(!seen[0].contains("cookie:"), "a page's own Cookie header is dropped: {}", seen[0]);
        assert!(seen[1].contains("cookie: sid=1; theme=dark\r\n"), "{}", seen[1]);
        assert_eq!(credentials.jar.header("/", crate::storage::Access::Script, crate::storage::now_ms()), "theme=dark");
    }

    #[test]
    fn a_request_that_cannot_connect_ends_in_an_error() {
        let events = get("/nonexistent/acde/3000.sock", &AtomicBool::new(false));
        assert!(matches!(events.as_slice(), [Event::Error(_)]), "{events:?}");
    }

    #[test]
    fn requests_to_the_backend_carry_the_window_the_runtime_knows_not_the_one_a_page_says() {
        adopt(config_of(&serde_json::json!({ "kind": "window", "window": 7, "sockets": "/tmp/x" })));
        let given = vec![vec!["Acde-Window".to_owned(), "99".to_owned()], vec!["accept".to_owned(), "*/*".to_owned()]];
        let to_backend = stamped(&Dial::Socket("/tmp/x/3000.sock".into()), given.clone());
        assert_eq!(to_backend, vec![vec!["accept".to_owned(), "*/*".to_owned()], vec![WINDOW_HEADER.to_owned(), "7".to_owned()]]);
        let web = Dial::Web { url: "https://example.com/".into(), policy: policy(&serde_json::Value::Null) };
        assert_eq!(stamped(&web, given.clone()), given, "no backend header on the network; the fetch layer drops forbidden headers");
        adopt(config_of(&serde_json::json!({ "kind": "desktop", "window": 0, "sockets": "/tmp/x" })));
        assert_eq!(stamped(&Dial::Socket("/tmp/x/3000.sock".into()), given), vec![vec!["accept".to_owned(), "*/*".to_owned()]]);
        clear();
    }

    fn site(reply: &'static [u8]) -> (u16, std::thread::JoinHandle<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("address").port();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let (mut head, mut line) = (String::new(), String::new());
            while reader.read_line(&mut line).expect("read") > 2 {
                head.push_str(&line.to_ascii_lowercase());
                line.clear();
            }
            let mut stream = stream;
            stream.write_all(reply).expect("write");
            head
        });
        (port, server)
    }

    fn in_window(url: &str, run: impl FnOnce() -> Vec<Event>) -> Vec<Event> {
        crate::host::origin::adopt(crate::host::origin::Realm::at(url).held());
        let events = run();
        crate::host::origin::clear();
        events
    }

    fn fetched(url: String, headers: Vec<Vec<String>>, options: serde_json::Value) -> Vec<Event> {
        blocking(Dial::Web { url, policy: policy(&options) }, "GET".into(), String::new(), headers, None, &AtomicBool::new(false), None).events
    }

    #[test]
    fn a_page_set_origin_never_reaches_the_network() {
        let (port, server) = site(b"HTTP/1.1 200 OK\r\naccess-control-allow-origin: *\r\nconnection: close\r\ncontent-length: 0\r\n\r\n");
        let headers = vec![vec!["Origin".to_owned(), "https://forged.example".to_owned()], vec!["Referer".to_owned(), "https://forged.example/".to_owned()]];
        let events = in_window("http://acde.local/", || fetched(format!("http://127.0.0.1:{port}/"), headers, serde_json::json!({ "mode": "cors" })));
        let seen = server.join().expect("server");
        assert!(seen.contains("origin: http://acde.local\r\n") && seen.contains("referer: http://acde.local/\r\n"), "{seen}");
        assert!(!seen.contains("forged"), "{seen}");
        assert!(matches!(events.first(), Some(Event::Response { status: 200, .. })), "{events:?}");
    }

    #[test]
    fn a_cross_origin_response_without_allow_origin_never_reaches_the_page() {
        let (port, server) = site(b"HTTP/1.1 200 OK\r\nx-secret: 1\r\nconnection: close\r\ncontent-length: 6\r\n\r\nsecret");
        let events = in_window("http://acde.local/", || fetched(format!("http://127.0.0.1:{port}/"), vec![], serde_json::json!({})));
        server.join().expect("server");
        assert_eq!(events, vec![Event::Error(crate::runtime::BLOCKED.into())]);
    }

    #[test]
    fn a_page_of_a_public_origin_cannot_dial_a_private_address() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("address").port();
        listener.set_nonblocking(true).expect("nonblocking");
        let url = format!("http://127.0.0.1:{port}/");
        let events = in_window("https://site.example/", || fetched(url.clone(), vec![], serde_json::json!({ "mode": "no-cors" })));
        assert_eq!(events, vec![Event::Error(crate::runtime::BLOCKED.into())]);
        assert!(listener.accept().is_err(), "nothing connected");
        let (port, server) = site(b"HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: 0\r\n\r\n");
        let events = in_window("http://acde.local/", || fetched(format!("http://127.0.0.1:{port}/"), vec![], serde_json::json!({ "mode": "no-cors" })));
        server.join().expect("server");
        assert!(
            matches!(events.first(), Some(Event::Response { tainting: crate::runtime::Tainting::Opaque, .. })),
            "the app's own pages reach its network: {events:?}"
        );
    }

    #[test]
    fn a_page_served_from_this_machine_still_reaches_its_own_server() {
        let (port, server) = site(b"HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: 0\r\n\r\n");
        let own = format!("http://127.0.0.1:{port}");
        let events = in_window(&format!("{own}/index.html"), || fetched(format!("{own}/app.js"), vec![], serde_json::json!({ "mode": "no-cors" })));
        assert!(matches!(events.first(), Some(Event::Response { status: 200, .. })), "a loopback page loads its own script: {events:?}");
        server.join().expect("server");
        let (port, server) = site(b"HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: 0\r\n\r\n");
        let events = in_window("http://localhost:5173/", || fetched(format!("http://127.0.0.1:{port}/"), vec![], serde_json::json!({ "mode": "no-cors" })));
        assert!(
            matches!(events.first(), Some(Event::Response { tainting: crate::runtime::Tainting::Opaque, .. })),
            "a localhost page is in the private address space: {events:?}"
        );
        server.join().expect("server");
    }

    #[test]
    fn a_page_of_a_private_address_cannot_dial_this_machine() {
        let (port, _unasked) = site(b"HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: 0\r\n\r\n");
        let events = in_window("http://192.168.1.2/", || fetched(format!("http://127.0.0.1:{port}/"), vec![], serde_json::json!({ "mode": "no-cors" })));
        assert_eq!(events, vec![Event::Error(crate::runtime::BLOCKED.into())], "a LAN page reaches the LAN, not loopback");
        let events = in_window("http://192.168.1.2/", || fetched(format!("http://localhost:{port}/"), vec![], serde_json::json!({ "mode": "no-cors" })));
        assert_eq!(events, vec![Event::Error(crate::runtime::BLOCKED.into())], "a name that resolves to loopback is loopback");
        let events = in_window("https://site.example/", || fetched("http://192.168.1.1/".into(), vec![], serde_json::json!({ "mode": "no-cors" })));
        assert_eq!(events, vec![Event::Error(crate::runtime::BLOCKED.into())], "a public page reaches neither");
    }

    fn shown_message(events: Vec<Event>) -> String {
        let shown: Vec<Value> = events.into_iter().map(event_value).collect();
        let [Value::Object(fields)] = &shown[..] else { panic!("one event") };
        let Some((_, Value::String(message))) = fields.iter().find(|(name, _)| *name == "message") else { panic!("a message") };
        message.clone()
    }

    #[test]
    fn a_failed_request_shows_the_page_one_message_and_nothing_the_runtime_saw() {
        let moved = b"HTTP/1.1 302 Found\r\nlocation: ftp://j8probe-location.internal/secret\r\nconnection: close\r\ncontent-length: 0\r\n\r\n";
        let redirected = shown_message(cross_origin(moved, no_cors("")));
        assert!(!redirected.contains("j8probe"), "the redirect target stays in the runtime: {redirected}");
        let closed = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = closed.local_addr().expect("address").port();
        drop(closed);
        let refused = shown_message(in_window("http://acde.local/", || fetched(format!("http://127.0.0.1:{port}/"), vec![], serde_json::json!({}))));
        assert!(!refused.contains(&port.to_string()), "{refused}");
        let blocked = shown_message(in_window("https://site.example/", || fetched("http://192.168.1.1/".into(), vec![], no_cors(""))));
        assert_eq!((refused.as_str(), blocked.as_str()), (redirected.as_str(), redirected.as_str()), "one message, so failures tell nothing apart");
    }

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89J8PROBE-PIXELS";

    fn carried(events: &[Event], marker: &[u8]) -> bool {
        events.iter().any(|event| match event {
            Event::Chunk(data) => data.windows(marker.len()).any(|w| w == marker),
            _ => false,
        })
    }

    fn cross_origin(reply: &'static [u8], options: serde_json::Value) -> Vec<Event> {
        let (port, server) = site(reply);
        let events = in_window("http://acde.local/", || fetched(format!("http://127.0.0.1:{port}/data"), vec![], options));
        _ = server.join();
        events
    }

    fn answer(head: &str, body: &[u8]) -> &'static [u8] {
        let mut reply = format!("HTTP/1.1 200 OK\r\n{head}connection: close\r\ncontent-length: {}\r\n\r\n", body.len()).into_bytes();
        reply.extend_from_slice(body);
        Box::leak(reply.into_boxed_slice())
    }

    pub(crate) fn held_media(reply: &'static [u8], destination: &str, consumer: u32) -> Option<u32> {
        let events = cross_origin(reply, serde_json::json!({ "mode": "no-cors", "destination": destination, "consumer": consumer }));
        let held = events.into_iter().find(|event| matches!(event, Event::SealedMedia(_) | Event::Sealed { .. }))?;
        let Value::Object(fields) = event_value(held) else { return None };
        fields.into_iter().find_map(|(name, value)| match (name, value) {
            ("handle", Value::Number(handle)) => Some(handle as u32),
            _ => None,
        })
    }

    fn no_cors(destination: &str) -> serde_json::Value {
        serde_json::json!({ "mode": "no-cors", "destination": destination })
    }

    #[test]
    fn a_no_cors_response_of_another_origin_hands_no_body_to_the_page() {
        let json = answer("content-type: application/json\r\n", b"{\"token\":\"J8PROBE-JSON\"}");
        let html = answer("content-type: text/html\r\n", b"<!doctype html><p>J8PROBE-HTML intranet</p>");
        for (reply, marker) in [(json, &b"J8PROBE-JSON"[..]), (html, &b"J8PROBE-HTML"[..])] {
            for destination in ["", "image", "style", "script"] {
                let events = cross_origin(reply, no_cors(destination));
                assert!(!carried(&events, marker), "{destination:?}: {events:?}");
                assert_eq!(events, vec![Event::Error(crate::runtime::BLOCKED.into())], "ORB blocks it as a network error: {destination:?}");
            }
        }
        let unlabeled = answer("", b"J8PROBE-PLAIN is a secret note");
        for destination in ["", "image", "style", "script"] {
            assert!(!carried(&cross_origin(unlabeled, no_cors(destination)), b"J8PROBE-PLAIN"), "{destination:?}");
        }
        assert_eq!(cross_origin(unlabeled, no_cors("")), vec![opaque_head(), Event::End], "ORB lets a body without a MIME type pass, but not to the page");
    }

    fn opaque_head() -> Event {
        Event::Response {
            status: 0,
            status_text: String::new(),
            headers: Vec::new(),
            url: String::new(),
            redirected: false,
            tainting: crate::runtime::Tainting::Opaque,
        }
    }

    #[test]
    fn a_no_cors_image_of_another_origin_passes_no_bytes_through_the_page() {
        let image = answer("content-type: image/png\r\nx-secret: 1\r\n", PNG);
        let events = cross_origin(image, no_cors("image"));
        assert!(!carried(&events, b"J8PROBE-PIXELS"), "{events:?}");
        let [head, Event::Sealed { body, destination: FetchDestination::Image, .. }, Event::End] = &events[..] else { panic!("{events:?}") };
        assert_eq!((head, body.as_slice()), (&opaque_head(), PNG), "status, headers and URL stay hidden; the bytes stay in Rust");
        assert_eq!(cross_origin(image, no_cors("")), vec![opaque_head(), Event::End], "fetch() in no-cors mode gets no body at all");
        assert_eq!(cross_origin(image, no_cors("font")), vec![opaque_head(), Event::End], "a font is CORS-only; no-cors gives it nothing");
        let handed = events.into_iter().nth(1).expect("the sealed body");
        let Value::Object(fields) = event_value(handed) else { panic!("an object") };
        let names: Vec<&str> = fields.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, ["type", "handle"], "the page sees a handle and nothing else");
        let [_, (_, Value::Number(handle))] = &fields[..] else { panic!("a numbered handle") };
        let held = sealed::take(*handle as u32, FetchDestination::Image).expect("the body is held in Rust");
        assert_eq!(held.body.whole().as_deref(), Some(PNG));
        clear();
    }

    #[test]
    fn a_no_cors_video_of_another_origin_stays_in_rust_and_only_a_media_element_gets_it() {
        let mp4: &[u8] = b"\0\0\0\x18ftypmp42\0\0\0\0mp41isomJ8PROBE-FRAMES";
        let video = answer("content-type: video/mp4\r\n", mp4);
        for destination in ["video", "audio"] {
            let events = cross_origin(video, serde_json::json!({ "mode": "no-cors", "destination": destination, "consumer": 7 }));
            assert!(!carried(&events, b"J8PROBE-FRAMES"), "{destination}: {events:?}");
            let [head, Event::SealedMedia(media), Event::End] = &events[..] else { panic!("{destination}: {events:?}") };
            assert_eq!((head, media.len(), media.consumer()), (&opaque_head(), mp4.len() as u64, Some(7)), "held in Rust, to be read by range");
        }
        let handle = |events: Vec<Event>| {
            let Some(media @ Event::SealedMedia(_)) = events.into_iter().nth(1) else { panic!("a media resource") };
            let Value::Object(fields) = event_value(media) else { panic!("an object") };
            let [(_, _), (_, Value::Number(handle))] = &fields[..] else { panic!("only a handle") };
            *handle as u32
        };
        let bound = serde_json::json!({ "mode": "no-cors", "destination": "video", "consumer": 7 });
        assert!(sealed::take(handle(cross_origin(video, bound.clone())), FetchDestination::Media).is_none(), "not without its element");
        assert!(sealed::take_for(handle(cross_origin(video, bound.clone())), FetchDestination::Media, 8).is_none(), "nor for another element");
        let held = sealed::take_for(handle(cross_origin(video, bound)), FetchDestination::Media, 7).expect("for the element that asked");
        assert!(matches!(held.body, sealed::Body::Media(_)));
        let blocked = vec![Event::Error(crate::runtime::BLOCKED.into())];
        assert_eq!(cross_origin(video, no_cors("image")), blocked, "a video is no image");
        assert_eq!(cross_origin(video, no_cors("")), blocked, "fetch() in no-cors mode gets no video");
        let html = answer("content-type: text/html\r\n", b"<!doctype html><p>J8PROBE-HTML intranet</p>");
        assert_eq!(cross_origin(html, no_cors("video")), blocked, "a page is no video");
        clear();
    }

    #[test]
    fn style_sheets_and_scripts_of_another_origin_must_be_what_they_claim() {
        let css = answer("content-type: text/css\r\n", b"p { color: red }");
        assert!(matches!(&cross_origin(css, no_cors("style"))[..], [_, Event::Sealed { destination: FetchDestination::Style, .. }, Event::End]));
        let script = answer("content-type: text/javascript\r\n", b"window.lib = 1");
        assert!(matches!(&cross_origin(script, no_cors("script"))[..], [_, Event::Sealed { destination: FetchDestination::Script, .. }, Event::End]));
        let blocked = vec![Event::Error(crate::runtime::BLOCKED.into())];
        assert_eq!(cross_origin(script, no_cors("style")), blocked, "a style sheet of another origin must be text/css");
        let image = answer("content-type: image/png\r\n", PNG);
        assert_eq!(cross_origin(image, no_cors("script")), blocked, "an image is never run as a script");
        let unlabeled = answer("x-content-type-options: nosniff\r\ncontent-type: text/css\r\n", b"f()");
        assert_eq!(cross_origin(unlabeled, no_cors("script")), blocked, "nosniff needs a JavaScript MIME type");
        let plain_script = answer("content-type: text/plain\r\n", b"window.legacy = function () {}");
        assert!(matches!(&cross_origin(plain_script, no_cors("script"))[..], [_, Event::Sealed { .. }, Event::End]), "it parses as a script");
    }

    #[test]
    fn an_opaque_frame_the_app_supplied_gets_the_package_only_no_cors_and_sealed() {
        use crate::host::origin::{Origin, Realm, Sandbox};
        let root = std::path::PathBuf::from(format!("/tmp/j8probe/or/backend-package-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("folder");
        std::fs::write(root.join("lib.js"), "globalThis.ran = 1").expect("file");
        std::fs::write(root.join("data.json"), r#"{"secret": "J8PROBE"}"#).expect("file");
        crate::host::dom::adopt_package(vec![crate::render::Resource { prefix: "/".into(), dirs: vec![format!("{}/", root.display())] }]);
        let top = Realm::window(&serde_json::json!({ "kind": "window", "url": "http://acde.local/" }));
        let sandboxed = top.frame(Some(Sandbox::parse(["allow-scripts"])));
        let ask = |realm: Realm, path: &str, options: serde_json::Value| {
            crate::host::origin::adopt(realm.held());
            let events = fetched(format!("http://acde.local{path}"), vec![], options);
            crate::host::origin::clear();
            events
        };
        let script = serde_json::json!({ "mode": "script", "destination": "script" });
        let events = ask(sandboxed.with_origin(Origin::home(), true), "/lib.js", script.clone());
        assert!(
            matches!(&events[..], [Event::Response { status: 0, .. }, Event::Sealed { body, .. }, Event::End] if body == b"globalThis.ran = 1"),
            "{events:?}"
        );
        let read = ask(sandboxed.with_origin(Origin::home(), true), "/data.json", serde_json::json!({ "mode": "cors" }));
        assert_eq!(read, vec![Event::Error(crate::runtime::BLOCKED.into())], "a CORS read of the package from an opaque origin");
        let remote = ask(top.frame(None).with_origin(Origin::Tuple("https://site.example".into()), false), "/lib.js", script);
        assert_eq!(remote, vec![Event::Error(crate::runtime::BLOCKED.into())], "a document the app did not supply never reaches the package");
        crate::host::dom::adopt_package(Vec::new());
        _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_a_worker_or_page_thread_may_block() {
        assert!(crate::host::worker::stopping().is_none(), "a thread that runs no worker has no worker flag");
        assert!(crate::host::webnative::page_stopping().is_none(), "a thread that runs no page has no page flag");
    }
}
