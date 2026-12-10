use crate::runtime::channel::Route;
use crate::runtime::http::{Incoming, Messages};
use crate::runtime::proxy;
use crate::runtime::sync::Locked;
pub use address::Space;
pub(crate) use address::{is_loopback_name, space};
use futures_channel::oneshot;
use futures_util::{StreamExt, future::AbortHandle};
pub use media::{MediaResource, Reader as MediaReader};
use ntex::connect::{Connect, ConnectError};
use ntex::http::{Method, body::SizedStream, header};
use ntex::io::{Filter, Io, IoBoxed, Sealed};
use ntex::service::fn_service;
use ntex::time::{Deadline, Millis, Seconds};
use ntex::url::Url;
use ntex::util::BytePageSize;
use ntex::ws::{CloseCode, CloseReason, Codec, Message, WsClient, WsClientConfig};
pub use share::{Held, Patience, Pool, Share};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    future::{Future, poll_fn},
    pin::pin,
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    task::Poll,
    time::{Duration, Instant},
};
pub(crate) use upload::Chunks;
pub use upload::{PIECES_IN_FLIGHT, Piece, Sent, Upload, pieces};
pub(crate) use web::forbidden as forbidden_header;
pub use web::{BLOCKED, Destination, Found, Mode, NETWORK_ERROR, OPAQUE_MAX_BYTES, Policy, Redirect, Served, Tainting};

const HANDSHAKE: Seconds = Seconds(30);
const CLOSING: Duration = Duration::from_secs(5);
const READY: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_millis(50);
const BATCH: usize = 1 << 20;
const FRAMING: &[&str] = &["connection", "content-length", "transfer-encoding", "keep-alive", "te", "trailer", "upgrade", "host"];
const HANDSHAKE_HEADERS: &[&str] =
    &["sec-websocket-key", "sec-websocket-version", "sec-websocket-protocol", "sec-websocket-extensions", "sec-websocket-accept"];

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Head { status: u16, status_text: String, headers: Vec<(String, String)> },
    Chunk(Vec<u8>),
    End,
    Open { protocol: String, extensions: String },
    Text(String),
    Binary(Vec<u8>),
    Close { code: u16, reason: String, clean: bool },
    Error(String),
    Response { status: u16, status_text: String, headers: Vec<(String, String)>, url: String, redirected: bool, tainting: Tainting },
    Sealed { body: Vec<u8>, destination: Destination, encoding: &'static encoding_rs::Encoding, consumer: Option<u32>, held: share::Held },
    SealedMedia(MediaResource),
}

pub(crate) trait Events: Send + Sync + 'static {
    fn emit(&self, event: Event) -> impl Future<Output = bool> + Send;
}

pub type Deliver = Arc<dyn Fn(Event, oneshot::Sender<()>) -> bool + Send + Sync>;

struct Delivered(Deliver);

impl Events for Delivered {
    async fn emit(&self, event: Event) -> bool {
        let (taken, wait) = oneshot::channel();
        (self.0)(event, taken) && wait.await.is_ok()
    }
}

impl Events for async_channel::Sender<Event> {
    async fn emit(&self, event: Event) -> bool {
        self.send(event).await.is_ok()
    }
}

enum Body<T> {
    Sent(bool),
    Read(Option<T>),
    Silent,
}

enum Stop {
    Gone,
    Failed(String),
}

impl Stop {
    /// the error with its causes (a refused connection, a certificate that does not verify)
    fn caused(error: impl std::error::Error + 'static) -> Self {
        Self::Failed(crate::runtime::http::chain(&error))
    }

    fn message(self) -> String {
        match self {
            Self::Gone => "the reader went away".into(),
            Self::Failed(why) => why,
        }
    }
}

fn backend_io() -> ntex::SharedCfg {
    let io = ntex::io::IoConfig::new().set_read_size(BytePageSize::Size16, BytePageSize::Size256).set_read_backpressure(BATCH);
    ntex::SharedCfg::new("acde-backend").add(io).into()
}

async fn connect(socket: &str) -> std::result::Result<Io, String> {
    let until = Instant::now() + READY;
    loop {
        let error = match ntex::rt::unix_connect(socket, backend_io()).await {
            Ok(io) => return Ok(io),
            Err(error) => error,
        };
        let waiting = matches!(error.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused)
            && std::path::Path::new(socket).parent().is_some_and(std::path::Path::is_dir);
        if !waiting || Instant::now() >= until {
            return Err(format!("cannot connect to {socket}: {error}"));
        }
        ntex::time::sleep(RETRY).await;
    }
}

async fn open_app(app: &str, port: u16) -> std::result::Result<Io, String> {
    if crate::host::app_backend::is_route(app) {
        return Err("application backend fetch handlers do not accept WebSocket upgrades".into());
    }
    let until = Instant::now() + READY;
    loop {
        let error = match crate::runtime::channel::lookup(app) {
            Some(Route::Channel(mux)) => match mux.open(port) {
                Ok(io) => return Ok(io),
                Err(error) => error.to_string(),
            },
            Some(Route::Sockets(dir)) => {
                let socket = dir.join(format!("{port}.sock"));
                match ntex::rt::unix_connect(&socket, backend_io()).await {
                    Ok(io) => return Ok(io),
                    Err(error) if matches!(error.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused) => {
                        format!("{}: {error}", socket.display())
                    }
                    Err(error) => return Err(format!("cannot connect to {}: {error}", socket.display())),
                }
            }
            None => "the backend is not running".to_owned(),
        };
        if Instant::now() >= until {
            return Err(format!("cannot reach port {port} of the backend of {app}: {error}"));
        }
        ntex::time::sleep(RETRY).await;
    }
}

impl Dial {
    fn is_local(&self) -> bool {
        matches!(self, Self::Socket(_) | Self::App { .. })
    }

    async fn local(&self) -> std::result::Result<Io, String> {
        match self {
            Self::Socket(socket) => connect(socket).await,
            Self::App { app, port } => open_app(app, *port).await,
            Self::Url(url) | Self::Web { url, .. } => Err(format!("{url} is not a backend")),
        }
    }
}

thread_local! {
    static DIALED: RefCell<HashMap<String, IoBoxed>> = RefCell::default();
    static CLIENT: ntex::client::Client = {
        crate::runtime::http::default_provider();
        ntex::client::Client::builder()
        .connector(fn_service(async |connect: Connect<Url>| {
            DIALED.with(|dialed| dialed.borrow_mut().remove(connect.host())).ok_or_else(|| ntex::Error::from(ConnectError::Unresolved))
        }))
        .build(ntex::SharedCfg::new("acde-fetch").add(ntex::client::ClientConfig::new().set_h1_connection_limit(0)))
    };
}

pub(crate) fn is_token(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dial {
    Socket(String),
    App { app: String, port: u16 },
    Url(String),
    Web { url: String, policy: Policy },
}

impl Dial {
    fn check(self, path: &str, schemes: &[&str]) -> Result<Self, String> {
        fn local_path(path: &str) -> Result<(), String> {
            if !path.starts_with('/') || !path.bytes().all(|b| b.is_ascii_graphic()) {
                return Err("path must start with / and be visible ASCII (percent-encoded)".into());
            }
            Ok(())
        }

        match &self {
            Self::Socket(socket) => {
                if !std::path::Path::new(socket).is_absolute() || socket.contains('\0') {
                    return Err("socket must be an absolute path".into());
                }
                local_path(path)?;
                Ok(self)
            }
            Self::App { app, .. } => {
                if app.is_empty() {
                    return Err("the backend has no app".into());
                }
                local_path(path)?;
                Ok(self)
            }
            Self::Url(url) => Ok(Self::Url(checked_url(url, schemes)?)),
            Self::Web { url, policy } => Ok(Self::Web { url: checked_url(url, schemes)?, policy: policy.clone() }),
        }
    }
}

fn checked_url(url: &str, schemes: &[&str]) -> Result<String, String> {
    let parsed = url::Url::parse(url).map_err(|e| format!("bad URL {url:?}: {e}"))?;
    if !schemes.contains(&parsed.scheme()) || parsed.host_str().is_none_or(str::is_empty) {
        return Err(format!("cannot reach {url:?}: the URL must be {} with a host", schemes.join(" or ")));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(format!("cannot reach {url:?}: credentials in the URL"));
    }
    let mut parsed = parsed;
    parsed.set_fragment(None);
    Ok(parsed.into())
}

fn web_headers(to: &Dial, headers: Vec<(String, String)>) -> Vec<(String, String)> {
    if !matches!(to, Dial::Web { .. }) {
        return headers;
    }
    headers.into_iter().filter(|(name, value)| !web::forbidden(name, value)).collect()
}

fn dialed(io: IoBoxed, method: &Method, path: &str, host: &str) -> (ntex::client::ClientRequest, String) {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dialed = format!("c{}", NEXT.fetch_add(1, Ordering::Relaxed));
    DIALED.with(|d| d.borrow_mut().insert(dialed.clone(), io));
    let request = CLIENT.with(Clone::clone).request(method.clone(), format!("http://{dialed}{path}"));
    (request.force_close().set_header(header::HOST, host), dialed)
}

async fn send(
    request: ntex::client::ClientRequest,
    headers: &[(String, String)],
    body: Option<Upload>,
    dialed: Option<String>,
    head: Option<Duration>,
) -> std::result::Result<ntex::client::ClientResponse, Stop> {
    let mut request = request.timeout(head.map_or(Millis::ZERO, Millis::from));
    for (name, value) in headers {
        request = request.header(name.as_str(), value.as_str());
    }
    let sent = match body {
        Some(Upload::Bytes(body)) => request.send_body(body).await,
        Some(Upload::Stream { size: Some(size), pieces }) => {
            let chunks = Upload::Stream { size: Some(size), pieces }.chunks(BATCH);
            let chunks = chunks.map(|chunk| chunk.map_err(|why| Rc::new(std::io::Error::other(why)) as Rc<dyn std::error::Error>));
            request.send_body(SizedStream::new(size, chunks)).await
        }
        Some(streamed @ Upload::Stream { size: None, .. }) => {
            request.send_stream(streamed.chunks(BATCH).map(|chunk| chunk.map_err(std::io::Error::other))).await
        }
        None => request.send().await,
    };
    if let Some(dialed) = dialed {
        DIALED.with(|d| d.borrow_mut().remove(&dialed));
    }
    sent.map_err(Stop::caused)
}

async fn relay(mut response: ntex::client::ClientResponse, events: &impl Events, quiet: Option<Duration>) -> std::result::Result<(), Stop> {
    let mut batch = Vec::new();
    let mut sending = None;
    let mut end = None;
    let mut silence: Option<Deadline> = None;
    loop {
        if sending.is_none() && !batch.is_empty() {
            sending = Some(Box::pin(events.emit(Event::Chunk(std::mem::take(&mut batch)))));
        }
        let reading = end.is_none() && batch.len() < BATCH;
        if sending.is_none() && !reading {
            break;
        }
        if !reading {
            silence = None;
        } else if silence.is_none() {
            silence = quiet.map(|quiet| Deadline::new(Millis::from(quiet)));
        }
        let step = poll_fn(|cx| {
            if let Some(sent) = sending.as_mut()
                && let Poll::Ready(sent) = sent.as_mut().poll(cx)
            {
                return Poll::Ready(Body::Sent(sent));
            }
            if reading && let Poll::Ready(read) = response.poll_next_unpin(cx) {
                return Poll::Ready(Body::Read(read));
            }
            if reading && silence.as_ref().is_some_and(|silence| silence.poll_elapsed(cx).is_ready()) {
                return Poll::Ready(Body::Silent);
            }
            Poll::Pending
        })
        .await;
        match step {
            Body::Sent(true) => sending = None,
            Body::Sent(false) => return Err(Stop::Gone),
            Body::Read(Some(Ok(chunk))) => {
                batch.extend_from_slice(&chunk);
                silence = None;
            }
            Body::Read(Some(Err(error))) => end = Some(Err(Stop::caused(error))),
            Body::Read(None) => end = Some(Ok(())),
            Body::Silent => {
                let quiet = quiet.unwrap_or_default().as_secs();
                end = Some(Err(Stop::Failed(format!("no byte of the response arrived for {quiet} s"))));
            }
        }
    }
    if let Some(Err(stop)) = end {
        return Err(stop);
    }
    if !events.emit(Event::End).await {
        return Err(Stop::Gone);
    }
    Ok(())
}

fn headers(pairs: Vec<Vec<String>>, owned: &[&[&str]]) -> Result<(String, Vec<(String, String)>), String> {
    let mut host = "localhost".to_owned();
    let mut kept = Vec::with_capacity(pairs.len());
    for pair in pairs {
        let Ok([name, value]) = <[String; 2]>::try_from(pair) else {
            return Err("a header must be [name, value]".into());
        };
        if !is_token(&name) {
            return Err(format!("bad header name {name:?}"));
        }
        if value.contains(['\r', '\n', '\0']) {
            return Err(format!("bad value of header {name}"));
        }
        let lower = name.to_ascii_lowercase();
        if lower == "host" {
            host = value.trim().to_owned();
        } else if !owned.iter().any(|list| list.contains(&lower.as_str())) {
            kept.push((name, value.trim().to_owned()));
        }
    }
    if host.is_empty() || !host.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("bad Host header".into());
    }
    Ok((host, kept))
}

pub(crate) struct Exchange {
    to: Dial,
    method: String,
    path: String,
    host: String,
    headers: Vec<(String, String)>,
    body: Option<Upload>,
}

impl Exchange {
    fn new(to: Dial, method: String, path: String, pairs: Vec<Vec<String>>, body: Option<Upload>) -> Result<Self, String> {
        let to = to.check(&path, &["http", "https"])?;
        if !is_token(&method) {
            return Err("method must be an HTTP token".into());
        }
        if matches!(to, Dial::Web { .. }) && web::forbidden_method(&method) {
            return Err(format!("{method} is a forbidden method"));
        }
        let (host, headers) = headers(pairs, &[FRAMING])?;
        let headers = web_headers(&to, headers);
        Ok(Self { to, method, path, host, headers, body })
    }

    async fn run(self, events: &impl Events, proxies: &proxy::Shared) {
        if let Err(Stop::Failed(message)) = self.exchange(events, proxies).await {
            events.emit(Event::Error(message)).await;
        }
    }

    async fn exchange(self, events: &impl Events, proxies: &proxy::Shared) -> std::result::Result<(), Stop> {
        if let Dial::App { app, port } = &self.to
            && crate::host::app_backend::is_route(app)
        {
            let mut headers = self.headers;
            headers.push(("host".into(), self.host));
            if let Some(size) = self.body.as_ref().and_then(Upload::size) {
                headers.push(("content-length".into(), size.to_string()));
            }
            use crate::host::app_backend::Event as BackendEvent;
            let reply = crate::host::app_backend::request(app, *port, self.method, self.path, headers, self.body).await.map_err(Stop::Failed)?;
            let BackendEvent::Head { status, headers } = reply.next().await.map_err(|why| Stop::Failed(format!("{why} before it answered")))? else {
                return Err(Stop::Failed("the application backend sent no response headers".into()));
            };
            let status_text = ntex::http::StatusCode::from_u16(status).ok().and_then(|status| status.canonical_reason()).unwrap_or_default();
            if !events.emit(Event::Head { status, status_text: status_text.into(), headers }).await {
                return Err(Stop::Gone);
            }
            loop {
                let event = match reply.next().await.map_err(|why| Stop::Failed(format!("{why} in the middle of its response")))? {
                    BackendEvent::Chunk(bytes) => Event::Chunk(bytes),
                    BackendEvent::End => return if events.emit(Event::End).await { Ok(()) } else { Err(Stop::Gone) },
                    BackendEvent::Head { .. } => return Err(Stop::Failed("the application backend sent a second response header".into())),
                };
                if !events.emit(event).await {
                    return Err(Stop::Gone);
                }
            }
        }
        let method = Method::from_bytes(self.method.as_bytes()).map_err(Stop::caused)?;
        let to = match self.to {
            Dial::Web { url, policy } => {
                let url = url::Url::parse(&url).map_err(Stop::caused)?;
                return web::Fetch { url, policy, method, headers: self.headers, body: self.body }.run(events, proxies).await;
            }
            to => to,
        };
        let (request, dialed) = match &to {
            Dial::Socket(_) | Dial::App { .. } | Dial::Web { .. } => {
                let (request, dialed) = dialed(to.local().await.map_err(Stop::Failed)?.boxed(), &method, &self.path, &self.host);
                (request, Some(dialed))
            }
            Dial::Url(url) => match proxy::route(proxies, url).await {
                proxy::Route::Direct => (crate::runtime::http::client().request(method.clone(), url.as_str()).no_decompress(), None),
                proxy::Route::Through(hops, target) => {
                    let (request, dialed) = dialed(proxy::open(&hops, &target).await.map_err(Stop::Failed)?.boxed(), &method, &target.path, &target.authority);
                    (request.no_decompress(), Some(dialed))
                }
            },
        };
        let response = send(request, &self.headers, self.body, dialed, None).await?;
        let status = response.status();
        let headers = response.headers().iter().map(|(name, value)| (name.as_str().to_owned(), String::from_utf8_lossy(value.as_bytes()).trim().to_owned()));
        let head = Event::Head { status: status.as_u16(), status_text: status.canonical_reason().unwrap_or_default().into(), headers: headers.collect() };
        if !events.emit(head).await {
            return Err(Stop::Gone);
        }
        relay(response, events, None).await
    }
}

pub(crate) struct Upgrade {
    to: Dial,
    path: String,
    host: String,
    headers: Vec<(String, String)>,
    protocols: Vec<String>,
}

enum Command {
    Send(Message),
    Close(Option<CloseReason>),
}

enum Step {
    Frame(std::result::Result<Option<Incoming>, String>),
    Command(Option<Command>),
    Timeout,
}

impl Upgrade {
    fn new(to: Dial, path: String, pairs: Vec<Vec<String>>, protocols: Vec<String>) -> Result<Self, String> {
        let to = to.check(&path, &["ws", "wss"])?;
        let (host, headers) = headers(pairs, &[FRAMING, HANDSHAKE_HEADERS])?;
        let headers = if matches!(to, Dial::Web { .. }) { Vec::new() } else { headers };
        for (i, protocol) in protocols.iter().enumerate() {
            if !is_token(protocol) || protocols[..i].contains(protocol) {
                return Err(format!("bad or repeated protocol {protocol:?}"));
            }
        }
        Ok(Self { to, path, host, headers, protocols })
    }

    async fn handshake(&self, proxies: &proxy::Shared) -> std::result::Result<(Io<Sealed>, Codec, String), String> {
        let mut config = WsClientConfig::new().set_max_frame_size(Messages::FRAME).set_handshake_timeout(HANDSHAKE).set_protocols(&self.protocols);
        if self.to.is_local() {
            config = config.and_then(|c| c.set_header(header::HOST, self.host.as_str()));
        }
        for (name, value) in &self.headers {
            config = config.and_then(|c| c.set_header(name.as_str(), value.as_str()));
        }
        if let Dial::Web { policy, .. } = &self.to {
            config = config.and_then(|c| c.set_header(header::ORIGIN, policy.handshake_origin().as_str()));
        }
        let config: ntex::SharedCfg =
            ntex::SharedCfg::new("acde-fetch").add(config.map_err(|error| error.to_string())?).add(crate::runtime::http::tls_config()).into();
        if let Dial::Web { url, policy } = &self.to {
            let parsed = url::Url::parse(url).map_err(|error| error.to_string())?;
            policy.check(&parsed).map_err(|why| web::refused(&parsed, why))?;
        }
        let pinned = match &self.to {
            Dial::Web { url, policy } => web_pinned(url, policy, proxies).await?,
            _ => None,
        };
        let (io, codec, response) = match (&self.to, pinned) {
            (Dial::Socket(_) | Dial::App { .. }, _) => over(self.to.local().await?, format!("http://localhost{}", self.path), config).await?,
            (Dial::Web { .. }, Some(pinned)) => {
                let (tunnel, target) = pinned.open().await?;
                let uri = format!("http://{}{}", target.authority, target.path);
                match tunnel {
                    proxy::Tunnel::Plain(io) => over(io, uri, config).await?,
                    proxy::Tunnel::Tls(io) => over(io, uri, config).await?,
                }
            }
            (Dial::Url(url) | Dial::Web { url, .. }, _) => match proxy::route(proxies, url).await {
                proxy::Route::Direct => direct(url, config).await?,
                proxy::Route::Through(hops, target) => {
                    let uri = format!("http://{}{}", target.authority, target.path);
                    match proxy::open(&hops, &target).await? {
                        proxy::Tunnel::Plain(io) => over(io, uri, config).await?,
                        proxy::Tunnel::Tls(io) => over(io, uri, config).await?,
                    }
                }
            },
        };
        let protocol = response.header(header::SEC_WEBSOCKET_PROTOCOL).map(|value| String::from_utf8_lossy(value.as_bytes()).into_owned());
        Ok((io, codec, protocol.unwrap_or_default()))
    }

    async fn run(self, commands: async_channel::Receiver<Command>, events: &impl Events, proxies: &proxy::Shared) {
        let (io, codec, protocol) = match self.handshake(proxies).await {
            Ok(opened) => opened,
            Err(message) => {
                if events.emit(Event::Error(message)).await {
                    events.emit(Event::Close { code: 1006, reason: String::new(), clean: false }).await;
                }
                return;
            }
        };
        if !events.emit(Event::Open { protocol, extensions: String::new() }).await {
            return;
        }
        let mut messages = Messages::default();
        let mut commands = Some(commands);
        let mut deadline = Deadline::new(Millis::ZERO);
        let (mut armed, mut sent) = (false, false);
        let mut received: Option<Option<CloseReason>> = None;
        let arm = |deadline: &mut Deadline, armed: &mut bool| {
            if !std::mem::replace(armed, true) {
                deadline.reset(CLOSING);
            }
        };
        let end = loop {
            let step = {
                let mut frame = pin!(messages.next(&io, &codec));
                let mut command = pin!(async {
                    let Some(commands) = &commands else { return std::future::pending().await };
                    if io.write_ready().await.is_err() {
                        return None;
                    }
                    commands.recv().await.ok()
                });
                poll_fn(|cx| {
                    if let Poll::Ready(frame) = frame.as_mut().poll(cx) {
                        return Poll::Ready(Step::Frame(frame));
                    }
                    if let Poll::Ready(command) = command.as_mut().poll(cx) {
                        return Poll::Ready(Step::Command(command));
                    }
                    if armed && deadline.poll_elapsed(cx).is_ready() {
                        return Poll::Ready(Step::Timeout);
                    }
                    Poll::Pending
                })
                .await
            };
            match step {
                Step::Frame(Ok(Some(Incoming::Text(text)))) if received.is_none() => {
                    if !events.emit(Event::Text(text)).await {
                        return;
                    }
                }
                Step::Frame(Ok(Some(Incoming::Binary(data)))) if received.is_none() => {
                    if !events.emit(Event::Binary(data)).await {
                        return;
                    }
                }
                Step::Frame(Ok(Some(Incoming::Ping(data)))) => {
                    if !sent {
                        _ = io.encode(Message::Pong(data), &codec);
                    }
                }
                Step::Frame(Ok(Some(Incoming::Close(frame)))) => {
                    received.get_or_insert(frame.clone());
                    arm(&mut deadline, &mut armed);
                    if !std::mem::replace(&mut sent, true) {
                        commands = None;
                        _ = io.encode(Message::Close(frame), &codec);
                    }
                }
                Step::Frame(Ok(Some(_))) => {}
                Step::Frame(Ok(None)) => {
                    break if received.is_some() { None } else { Some("the connection closed without a closing handshake".into()) };
                }
                Step::Frame(Err(error)) => break if received.is_some() { None } else { Some(error) },
                Step::Command(Some(Command::Send(message))) => {
                    if io.encode(message, &codec).is_err() {
                        commands = None;
                    }
                }
                Step::Command(Some(Command::Close(frame))) => {
                    sent = true;
                    commands = None;
                    if io.encode(Message::Close(frame), &codec).is_ok() {
                        arm(&mut deadline, &mut armed);
                    }
                }
                Step::Command(None) => commands = None,
                Step::Timeout => break Some("the closing handshake timed out".into()),
            }
        };
        let close = match (end, received) {
            (None, Some(frame)) => {
                let (code, reason) = frame.map_or((1005, String::new()), |frame| (frame.code.into(), frame.description.unwrap_or_default()));
                Event::Close { code, reason, clean: true }
            }
            (error, _) => {
                if let Some(message) = error
                    && !events.emit(Event::Error(message)).await
                {
                    return;
                }
                Event::Close { code: 1006, reason: String::new(), clean: false }
            }
        };
        events.emit(close).await;
    }
}

type Handshake = (Io<Sealed>, Codec, ntex::client::ClientResponse);

/// the handshake over a connection made already (an app backend, a proxy tunnel); `uri` gives the request's Host
async fn web_pinned(url: &str, policy: &Policy, proxies: &proxy::Shared) -> std::result::Result<Option<web::Pinned>, String> {
    let parsed = url::Url::parse(url).map_err(|error| error.to_string())?;
    match web::connect(&parsed, policy, proxies).await {
        Ok(pinned) => Ok(pinned),
        Err(Stop::Failed(why)) => Err(why),
        Err(Stop::Gone) => Err("closed".into()),
    }
}

async fn over<F: Filter + 'static>(io: Io<F>, uri: String, config: ntex::SharedCfg) -> std::result::Result<Handshake, String> {
    let io = Cell::new(Some(io));
    let client =
        WsClient::new(uri, config).connector(fn_service(async move |_: Connect<Url>| io.take().ok_or_else(|| ntex::Error::from(ConnectError::Unresolved))));
    let (io, codec, response) = client.connect().await.map_err(|error| crate::runtime::http::chain(&error))?.into_inner();
    Ok((io.seal(), codec, response))
}

async fn direct(url: &str, config: ntex::SharedCfg) -> std::result::Result<Handshake, String> {
    if url.starts_with("wss:") {
        let tls = crate::runtime::http::tls()?;
        let (io, codec, response) = WsClient::new(url, config).rustls(tls).connect().await.map_err(|error| crate::runtime::http::chain(&error))?.into_inner();
        return Ok((io.seal(), codec, response));
    }
    let (io, codec, response) = WsClient::new(url, config).connect().await.map_err(|error| crate::runtime::http::chain(&error))?.into_inner();
    Ok((io.seal(), codec, response))
}

fn close_frame(code: Option<u32>, reason: Option<String>) -> Result<Option<CloseReason>, String> {
    let reason = reason.unwrap_or_default();
    if reason.len() > 123 {
        return Err("the close reason must be at most 123 bytes".into());
    }
    let code = match code {
        Some(code) if code == 1000 || (3000..=4999).contains(&code) => code as u16,
        Some(code) => return Err(format!("close code {code} is neither 1000 nor in 3000-4999")),
        None if reason.is_empty() => return Ok(None),
        None => 1000,
    };
    Ok(Some(CloseReason { code: CloseCode::from(code), description: (!reason.is_empty()).then_some(reason) }))
}

struct Connection {
    task: AbortHandle,
    commands: Option<async_channel::Sender<Command>>,
}

pub struct FetchClient {
    next: AtomicU32,
    open: Arc<Mutex<HashMap<u32, Connection>>>,
    proxies: proxy::Shared,
}

impl Default for FetchClient {
    fn default() -> Self {
        Self::with_proxies(proxy::system())
    }
}

impl FetchClient {
    /// a client whose remote requests ask `proxies` (the system's in the program, a fixed answer in tests)
    pub(crate) fn with_proxies(proxies: proxy::Shared) -> Self {
        Self { next: AtomicU32::default(), open: Arc::default(), proxies }
    }

    fn start<F>(&self, commands: Option<async_channel::Sender<Command>>, work: impl FnOnce() -> F + Send + 'static) -> u32
    where
        F: Future<Output = ()> + 'static,
    {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let open = Arc::downgrade(&self.open);
        let mut connections = self.open.locked();
        let task = crate::runtime::rt::spawn_abortable(async move {
            crate::runtime::rt::local(work).await;
            if let Some(open) = open.upgrade() {
                open.locked().remove(&id);
            }
        });
        connections.insert(id, Connection { task, commands });
        id
    }

    fn exchange(&self, exchange: Exchange, events: impl Events) -> u32 {
        let proxies = self.proxies.clone();
        self.start(None, move || async move { exchange.run(&events, &proxies).await })
    }

    fn upgrade(&self, upgrade: Upgrade, events: impl Events) -> u32 {
        let (commands, receiver) = async_channel::unbounded();
        let proxies = self.proxies.clone();
        self.start(Some(commands), move || async move { upgrade.run(receiver, &events, &proxies).await })
    }

    fn command(&self, id: u32, command: Command) {
        if let Some(commands) = self.open.locked().get(&id).and_then(|c| c.commands.as_ref()) {
            commands.try_send(command).ok();
        }
    }

    pub fn request(&self, to: Dial, method: String, path: String, headers: Vec<Vec<String>>, body: Option<Upload>, deliver: Deliver) -> Result<u32, String> {
        Ok(self.exchange(Exchange::new(to, method, path, headers, body)?, Delivered(deliver)))
    }

    pub fn websocket(&self, to: Dial, path: String, headers: Vec<Vec<String>>, protocols: Vec<String>, deliver: Deliver) -> Result<u32, String> {
        Ok(self.upgrade(Upgrade::new(to, path, headers, protocols)?, Delivered(deliver)))
    }

    pub fn abort(&self, id: u32) {
        if let Some(connection) = self.open.locked().remove(&id) {
            connection.task.abort();
        }
    }

    pub fn send_text(&self, id: u32, text: String) {
        self.command(id, Command::Send(Message::Text(text.into())));
    }

    pub fn send_binary(&self, id: u32, data: Vec<u8>) {
        self.command(id, Command::Send(Message::Binary(data.into())));
    }

    pub fn close(&self, id: u32, code: Option<u32>, reason: Option<String>) -> Result<(), String> {
        self.command(id, Command::Close(close_frame(code, reason)?));
        Ok(())
    }
}

impl Drop for FetchClient {
    fn drop(&mut self) {
        for (_, connection) in self.open.locked().drain() {
            connection.task.abort();
        }
    }
}

mod address;
#[cfg(test)]
mod loopback_tests;
mod media;
mod orb;
mod share;
#[cfg(test)]
mod share_tests;
#[cfg(test)]
mod tests;
mod upload;
mod web;
