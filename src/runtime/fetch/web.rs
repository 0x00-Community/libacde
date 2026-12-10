use std::sync::Arc;

use futures_util::StreamExt;
use ntex::client::ClientResponse;
use ntex::http::{Method, StatusCode};
use url::Url;

use super::media::{MediaResource, Pin};
use super::orb::{Orb, Verdict};
use super::share::{Held, Line, Share};
use super::{Event, Events, Stop, Upload, address};
use crate::runtime::proxy;

pub const BLOCKED: &str = "the request was blocked by the runtime's network policy";
pub const NETWORK_ERROR: &str = "network error";

const MAX_REDIRECTS: u32 = 20;
pub const OPAQUE_MAX_BYTES: usize = 64 << 20;
const REDIRECTS: [u16; 5] = [301, 302, 303, 307, 308];
const BODY_HEADERS: [&str; 5] = ["content-type", "content-encoding", "content-language", "content-location", "content-length"];
const SAFE_RESPONSE: [&str; 7] = ["cache-control", "content-language", "content-length", "content-type", "expires", "last-modified", "pragma"];
const SIMPLE_TYPES: [&str; 3] = ["application/x-www-form-urlencoded", "multipart/form-data", "text/plain"];
const FORBIDDEN: [&str; 21] = [
    "accept-charset",
    "accept-encoding",
    "access-control-request-headers",
    "access-control-request-method",
    "connection",
    "content-length",
    "cookie",
    "cookie2",
    "date",
    "dnt",
    "expect",
    "host",
    "keep-alive",
    "origin",
    "referer",
    "set-cookie",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "via",
];
const FORBIDDEN_METHODS: [&str; 3] = ["CONNECT", "TRACE", "TRACK"];
const METHOD_OVERRIDES: [&str; 3] = ["x-http-method", "x-http-method-override", "x-method-override"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Cors,
    NoCors,
    SameOrigin,
    Navigate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Redirect {
    Follow,
    Error,
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tainting {
    Basic,
    Cors,
    Opaque,
    OpaqueRedirect,
}

impl Tainting {
    pub fn name(self) -> &'static str {
        match self {
            Self::Basic => "basic",
            Self::Cors => "cors",
            Self::Opaque => "opaque",
            Self::OpaqueRedirect => "opaqueredirect",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination {
    Empty,
    Document,
    Image,
    Style,
    Script,
    Media,
}

impl Destination {
    pub fn asked(name: &str) -> Self {
        match name {
            "image" => Self::Image,
            "style" => Self::Style,
            "script" => Self::Script,
            "audio" | "video" => Self::Media,
            _ => Self::Empty,
        }
    }

    pub fn seals(self) -> bool {
        matches!(self, Self::Image | Self::Style | Self::Script | Self::Media)
    }
}

pub enum Found {
    File { body: Vec<u8>, kind: String },
    Moved(Url),
    Missing,
}

type Answering = dyn Fn(&Url) -> Found + Send + Sync;

#[derive(Clone)]
pub struct Served {
    origin: String,
    answer: Arc<Answering>,
}

impl Served {
    pub fn new(origin: &str, answer: impl Fn(&Url) -> Found + Send + Sync + 'static) -> Self {
        Self { origin: origin.to_owned(), answer: Arc::new(answer) }
    }

    fn serves(&self, url: &Url) -> bool {
        matches!(url.scheme(), "http" | "https") && url.origin().ascii_serialization() == self.origin
    }

    fn answer(&self, method: &Method, url: &Url) -> Local {
        if !matches!(*method, Method::GET | Method::HEAD) {
            return Local { status: 405, headers: vec![("allow".into(), "GET, HEAD".into())], body: Vec::new(), held: None };
        }
        let (status, headers, body) = match (self.answer)(url) {
            Found::File { body, kind } => (200, vec![("content-type".into(), kind), ("content-length".into(), body.len().to_string())], body),
            Found::Moved(to) => (301, vec![("location".into(), to.to_string())], Vec::new()),
            Found::Missing => (404, Vec::new(), Vec::new()),
        };
        Local { status, headers, body: if *method == Method::HEAD { Vec::new() } else { body }, held: None }
    }
}

impl std::fmt::Debug for Served {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Served").field("origin", &self.origin).finish_non_exhaustive()
    }
}

impl PartialEq for Served {
    fn eq(&self, other: &Self) -> bool {
        self.origin == other.origin && Arc::ptr_eq(&self.answer, &other.answer)
    }
}

impl Eq for Served {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    pub origin: Option<String>,
    pub mode: Mode,
    pub destination: Destination,
    pub credentials: bool,
    pub redirect: Redirect,
    pub reach: super::address::Space,
    pub tainted: bool,
    pub unreachable: Vec<String>,
    pub served: Option<Served>,
    pub share: Share,
    pub consumer: Option<u32>,
}

impl Policy {
    fn origin_header(&self, tainted: bool) -> String {
        match &self.origin {
            Some(origin) if !tainted => origin.clone(),
            _ => "null".to_owned(),
        }
    }

    pub(super) fn handshake_origin(&self) -> String {
        self.origin_header(self.tainted)
    }

    fn referer(&self, to: &Url) -> Option<String> {
        let origin = self.origin.as_deref()?;
        (!(origin.starts_with("https:") && to.scheme() == "http")).then(|| format!("{origin}/"))
    }

    fn served(&self, url: &Url) -> Option<&Served> {
        self.served.as_ref().filter(|served| served.serves(url))
    }

    pub(super) fn check(&self, url: &Url) -> Result<(), String> {
        if self.served(url).is_some() {
            return Ok(());
        }
        let mut here = url.clone();
        let http = match url.scheme() {
            "ws" => Some("http"),
            "wss" => Some("https"),
            _ => None,
        };
        if let Some(http) = http {
            _ = here.set_scheme(http);
        }
        let here = here.origin().ascii_serialization();
        if self.unreachable.contains(&here) {
            return Err(format!("{here} is served by the runtime, never over the network"));
        }
        Ok(())
    }
}

pub(crate) fn forbidden(name: &str, value: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    FORBIDDEN.contains(&lower.as_str())
        || lower.starts_with("proxy-")
        || lower.starts_with("sec-")
        || (METHOD_OVERRIDES.contains(&lower.as_str()) && value.split(',').any(|method| forbidden_method(method.trim())))
}

pub(super) fn forbidden_method(method: &str) -> bool {
    FORBIDDEN_METHODS.iter().any(|known| known.eq_ignore_ascii_case(method))
}

fn value_of(headers: &[(String, String)], name: &str) -> Option<String> {
    let values: Vec<&str> = headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()).collect();
    (!values.is_empty()).then(|| values.join(", "))
}

fn list_of(headers: &[(String, String)], name: &str) -> Vec<String> {
    value_of(headers, name).unwrap_or_default().split(',').map(str::trim).filter(|item| !item.is_empty()).map(str::to_owned).collect()
}

fn unsafe_byte(value: &str) -> bool {
    value.bytes().any(|b| (b < 0x20 && b != b'\t') || b == 0x7f || b"\"():<>?@[\\]{}".contains(&b))
}

fn safelisted(name: &str, value: &str) -> bool {
    if value.len() > 128 {
        return false;
    }
    match name.to_ascii_lowercase().as_str() {
        "accept" => !unsafe_byte(value),
        "accept-language" | "content-language" => value.bytes().all(|b| b.is_ascii_alphanumeric() || b" *,-.;=".contains(&b)),
        "content-type" => {
            let essence = value.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
            !unsafe_byte(value) && SIMPLE_TYPES.contains(&essence.as_str())
        }
        _ => false,
    }
}

fn simple_method(method: &Method) -> bool {
    matches!(method.as_str(), "GET" | "HEAD" | "POST")
}

fn unsafe_names(headers: &[(String, String)]) -> Vec<String> {
    let mut names: Vec<String> = headers
        .iter()
        .filter(|(name, value)| !name.eq_ignore_ascii_case("user-agent") && !safelisted(name, value))
        .map(|(name, _)| name.to_ascii_lowercase())
        .collect();
    names.sort();
    names.dedup();
    names
}

fn cors_check(headers: &[(String, String)], origin: &str, credentials: bool) -> Result<(), String> {
    let Some(allow) = value_of(headers, "access-control-allow-origin") else {
        return Err("no Access-Control-Allow-Origin header".into());
    };
    if allow == "*" && !credentials {
        return Ok(());
    }
    if allow == "*" {
        return Err("Access-Control-Allow-Origin is '*' while credentials are included".into());
    }
    if allow != origin {
        return Err(format!("Access-Control-Allow-Origin is '{allow}', not '{origin}'"));
    }
    if credentials && value_of(headers, "access-control-allow-credentials").as_deref() != Some("true") {
        return Err("Access-Control-Allow-Credentials is not 'true' while credentials are included".into());
    }
    Ok(())
}

fn preflight_check(headers: &[(String, String)], method: &Method, names: &[String], credentials: bool) -> Result<(), String> {
    let methods = list_of(headers, "access-control-allow-methods");
    let any_method = methods.iter().any(|m| m == "*") && !credentials;
    if !simple_method(method) && !methods.iter().any(|m| m == method.as_str()) && !any_method {
        return Err(format!("the preflight does not allow the method {method}"));
    }
    let allowed: Vec<String> = list_of(headers, "access-control-allow-headers").into_iter().map(|name| name.to_ascii_lowercase()).collect();
    let any_header = allowed.iter().any(|name| name == "*") && !credentials;
    for name in names {
        if !allowed.contains(name) && !(any_header && name != "authorization") {
            return Err(format!("the preflight does not allow the header {name}"));
        }
    }
    Ok(())
}

fn is_set_cookie(name: &str) -> bool {
    name.eq_ignore_ascii_case("set-cookie") || name.eq_ignore_ascii_case("set-cookie2")
}

fn exposed(headers: Vec<(String, String)>, credentials: bool) -> Vec<(String, String)> {
    let expose: Vec<String> = list_of(&headers, "access-control-expose-headers").into_iter().map(|name| name.to_ascii_lowercase()).collect();
    let all = expose.iter().any(|name| name == "*") && !credentials;
    headers
        .into_iter()
        .filter(|(name, _)| {
            let lower = name.to_ascii_lowercase();
            !is_set_cookie(&lower) && (all || SAFE_RESPONSE.contains(&lower.as_str()) || expose.contains(&lower))
        })
        .collect()
}

fn filtered(headers: Vec<(String, String)>, tainting: Tainting, credentials: bool) -> Vec<(String, String)> {
    match tainting {
        Tainting::Basic => headers.into_iter().filter(|(name, _)| !is_set_cookie(name)).collect(),
        Tainting::Cors => exposed(headers, credentials),
        Tainting::Opaque | Tainting::OpaqueRedirect => Vec::new(),
    }
}

pub(super) fn refused(url: &Url, why: impl std::fmt::Display) -> String {
    log::warn!("fetch {}: {BLOCKED}: {why}", url.as_str());
    BLOCKED.to_owned()
}

fn blocked(url: &Url, why: impl std::fmt::Display) -> Stop {
    Stop::Failed(refused(url, why))
}

fn response_headers(response: &ClientResponse) -> Vec<(String, String)> {
    response.headers().iter().map(|(name, value)| (name.as_str().to_owned(), String::from_utf8_lossy(value.as_bytes()).trim().to_owned())).collect()
}

pub(super) struct Local {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    held: Option<Held>,
}

pub(super) enum Response {
    Network(ClientResponse, Line),
    Local(Local),
}

impl Response {
    pub(super) fn status(&self) -> u16 {
        match self {
            Self::Network(response, _) => response.status().as_u16(),
            Self::Local(local) => local.status,
        }
    }

    pub(super) fn headers(&self) -> Vec<(String, String)> {
        match self {
            Self::Network(response, _) => response_headers(response),
            Self::Local(local) => local.headers.clone(),
        }
    }

    pub(super) async fn next_chunk(&mut self, idle: std::time::Duration) -> Result<Option<Vec<u8>>, Stop> {
        let response = match self {
            Self::Local(local) => return Ok((!local.body.is_empty()).then(|| std::mem::take(&mut local.body))),
            Self::Network(response, _) => response,
        };
        let next =
            ntex::time::timeout(idle, response.next()).await.map_err(|()| Stop::Failed(format!("no byte of the response arrived for {} s", idle.as_secs())))?;
        match next {
            Some(Ok(chunk)) => Ok(Some(chunk.to_vec())),
            Some(Err(error)) => Err(Stop::caused(error)),
            None => Ok(None),
        }
    }

    async fn relay(self, events: &impl Events, quiet: std::time::Duration) -> Result<(), Stop> {
        let (body, _held) = match self {
            Self::Network(response, _line) => return super::relay(response, events, Some(quiet)).await,
            Self::Local(local) => (local.body, local.held),
        };
        if (!body.is_empty() && !events.emit(Event::Chunk(body)).await) || !events.emit(Event::End).await {
            return Err(Stop::Gone);
        }
        Ok(())
    }
}

fn status_text(status: u16) -> String {
    StatusCode::from_u16(status).ok().and_then(|status| status.canonical_reason()).unwrap_or_default().into()
}

pub(super) struct Fetch {
    pub(super) url: Url,
    pub(super) policy: Policy,
    pub(super) method: Method,
    pub(super) headers: Vec<(String, String)>,
    pub(super) body: Option<Upload>,
}

enum Sending {
    Kept(Option<Upload>),
    Spent,
}

impl Sending {
    fn next(&mut self) -> Result<Option<Upload>, String> {
        match std::mem::replace(self, Self::Spent) {
            Self::Spent => Err("a streamed request body cannot be sent again after a redirect".into()),
            Self::Kept(None) => {
                *self = Self::Kept(None);
                Ok(None)
            }
            Self::Kept(Some(Upload::Bytes(bytes))) => {
                *self = Self::Kept(Some(Upload::Bytes(bytes.clone())));
                Ok(Some(Upload::Bytes(bytes)))
            }
            Self::Kept(Some(stream)) => Ok(Some(stream)),
        }
    }
}

impl Fetch {
    pub(super) async fn run(self, events: &impl Events, proxies: &proxy::Shared) -> Result<(), Stop> {
        let Fetch { mut url, policy, mut method, mut headers, body } = self;
        let mut body = Sending::Kept(body);
        let mut tainted = policy.tainted || policy.origin.is_none();
        let mut so_far = Tainting::Basic;
        let mut redirects = 0;
        loop {
            policy.check(&url).map_err(|why| blocked(&url, why))?;
            let here = url.origin().ascii_serialization();
            let same = policy.origin.as_deref() == Some(here.as_str());
            if policy.mode == Mode::SameOrigin && !same {
                return Err(blocked(&url, "mode 'same-origin' and another origin"));
            }
            let tainting = match policy.mode {
                Mode::Navigate => Tainting::Basic,
                _ if same && so_far == Tainting::Basic => Tainting::Basic,
                Mode::NoCors => Tainting::Opaque,
                Mode::Cors | Mode::SameOrigin => Tainting::Cors,
            };
            so_far = tainting;
            if tainting == Tainting::Opaque && !(simple_method(&method) && unsafe_names(&headers).is_empty()) {
                return Err(blocked(&url, "mode 'no-cors' allows only GET, HEAD and POST with CORS-safelisted headers"));
            }
            let origin = policy.origin_header(tainted);
            let mut sent = headers.clone();
            if tainting == Tainting::Cors || !matches!(method.as_str(), "GET" | "HEAD") {
                sent.push(("origin".into(), origin.clone()));
            }
            let referer = policy.referer(&url);
            if let Some(referer) = &referer {
                sent.push(("referer".into(), referer.clone()));
            }
            if tainting == Tainting::Opaque && policy.destination == Destination::Media {
                sent.push(("range".into(), "bytes=0-".into()));
                sent.push(("accept-encoding".into(), "identity".into()));
            }
            if tainting == Tainting::Cors {
                let names = unsafe_names(&headers);
                if !simple_method(&method) || !names.is_empty() {
                    let mut asked = vec![
                        ("accept".to_owned(), "*/*".to_owned()),
                        ("origin".into(), origin.clone()),
                        ("access-control-request-method".into(), method.to_string()),
                    ];
                    if !names.is_empty() {
                        asked.push(("access-control-request-headers".into(), names.join(",")));
                    }
                    asked.extend(
                        headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("user-agent") || name.eq_ignore_ascii_case("accept-language")).cloned(),
                    );
                    asked.extend(referer.map(|referer| ("referer".to_owned(), referer)));
                    let answer = respond(&Method::OPTIONS, &url, &asked, None, proxies, &policy).await?;
                    let status = answer.status();
                    let all = answer.headers();
                    drop(answer);
                    if !(200..300).contains(&status) {
                        return Err(blocked(&url, format!("the preflight answered {status}")));
                    }
                    cors_check(&all, &origin, policy.credentials)
                        .and_then(|()| preflight_check(&all, &method, &names, policy.credentials))
                        .map_err(|why| blocked(&url, format!("preflight: {why}")))?;
                }
            }
            let upload = body.next().map_err(Stop::Failed)?;
            let response = respond(&method, &url, &sent, upload, proxies, &policy).await?;
            let status = response.status();
            let all = response.headers();
            if tainting == Tainting::Cors {
                cors_check(&all, &origin, policy.credentials).map_err(|why| blocked(&url, why))?;
            }
            let location = value_of(&all, "location").filter(|_| REDIRECTS.contains(&status));
            if let Some(location) = location {
                drop(response);
                match policy.redirect {
                    Redirect::Error => return Err(blocked(&url, format!("redirected to {location} with redirect 'error'"))),
                    Redirect::Manual => {
                        let answer = Event::Response {
                            status: 0,
                            status_text: String::new(),
                            headers: Vec::new(),
                            url: url.to_string(),
                            redirected: redirects > 0,
                            tainting: Tainting::OpaqueRedirect,
                        };
                        if !events.emit(answer).await || !events.emit(Event::End).await {
                            return Err(Stop::Gone);
                        }
                        return Ok(());
                    }
                    Redirect::Follow => {}
                }
                redirects += 1;
                if redirects > MAX_REDIRECTS {
                    return Err(Stop::Failed("too many redirects".into()));
                }
                let mut next = url.join(&location).map_err(|error| Stop::Failed(format!("redirected to an invalid URL {location:?}: {error}")))?;
                next.set_fragment(None);
                if !matches!(next.scheme(), "http" | "https") {
                    return Err(Stop::Failed(format!("redirected to {next}, which is not an HTTP(S) URL")));
                }
                if !next.username().is_empty() || next.password().is_some() {
                    return Err(blocked(&next, "a redirect to a URL with credentials"));
                }
                if next.origin() != url.origin() {
                    headers.retain(|(name, _)| !name.eq_ignore_ascii_case("authorization"));
                }
                if next.origin() != url.origin() && !same {
                    tainted = true;
                }
                let code = status;
                if (code == 303 && method != Method::HEAD) || ((code == 301 || code == 302) && method == Method::POST) {
                    method = Method::GET;
                    body = Sending::Kept(None);
                    headers.retain(|(name, _)| !BODY_HEADERS.iter().any(|known| known.eq_ignore_ascii_case(name)));
                }
                url = next;
                continue;
            }
            if tainting == Tainting::Opaque {
                return opaque(response, (status, &all), &url, (&policy, proxies, &sent), events).await;
            }
            let head = Event::Response {
                status,
                status_text: status_text(status),
                headers: filtered(all, tainting, policy.credentials),
                url: url.to_string(),
                redirected: redirects > 0,
                tainting,
            };
            if !events.emit(head).await {
                return Err(Stop::Gone);
            }
            return response.relay(events, policy.share.patience().stream_idle).await;
        }
    }
}

fn kept(body: &[u8], held: &mut Held, more: usize) -> Result<(), Stop> {
    if body.len() > OPAQUE_MAX_BYTES {
        return Err(Stop::Failed(format!("the response is larger than {} MiB", OPAQUE_MAX_BYTES >> 20)));
    }
    held.grow(more).map_err(|short| Stop::Failed(short.to_string()))
}

async fn read(response: &mut Response, body: &mut Vec<u8>, wanted: usize, held: &mut Held, idle: std::time::Duration) -> Result<bool, Stop> {
    let response = match response {
        Response::Network(response, _) => response,
        Response::Local(local) => {
            let more = local.body.len();
            body.append(&mut local.body);
            drop(local.held.take());
            kept(body, held, more)?;
            return Ok(true);
        }
    };
    while body.len() < wanted {
        let next =
            ntex::time::timeout(idle, response.next()).await.map_err(|()| Stop::Failed(format!("no byte of the response arrived for {} s", idle.as_secs())))?;
        match next {
            Some(Ok(chunk)) => {
                body.extend_from_slice(&chunk);
                kept(body, held, chunk.len())?;
            }
            Some(Err(error)) => return Err(Stop::caused(error)),
            None => return Ok(true),
        }
    }
    Ok(false)
}

fn unfit(destination: Destination, status: u16, orb: &Orb<'_>, body: &[u8]) -> Option<String> {
    let ok = (200..300).contains(&status);
    let essence = orb.mime.as_ref().map(|mime| mime.essence());
    match destination {
        Destination::Style | Destination::Script | Destination::Media if !ok => Some(format!("the server answered {status}")),
        Destination::Style if essence != Some("text/css") => Some(format!("a style sheet of another origin must be text/css, not {essence:?}")),
        Destination::Script if orb.mime.as_ref().is_some_and(|mime| mime.is_media_or_image() || mime.essence() == "text/csv") => {
            Some(format!("a script may not have the MIME type {essence:?}"))
        }
        Destination::Script if orb.nosniff() && !orb.mime.as_ref().is_some_and(super::orb::Mime::is_javascript) => {
            Some(format!("nosniff and the MIME type {essence:?} is no JavaScript"))
        }
        Destination::Script if !orb.mime.as_ref().is_some_and(super::orb::Mime::is_javascript) && !super::orb::is_classic_script(body, orb.mime.as_ref()) => {
            Some(format!("the MIME type {essence:?} is no JavaScript and the body is no classic script"))
        }
        _ => None,
    }
}

async fn opaque(
    mut response: Response,
    (status, headers): (u16, &[(String, String)]),
    url: &Url,
    (policy, proxies, sent): (&Policy, &proxy::Shared, &[(String, String)]),
    events: &impl Events,
) -> Result<(), Stop> {
    let (destination, share) = (policy.destination, &policy.share);
    let orb = Orb::new(status, headers, destination == Destination::Media);
    let pin = (destination == Destination::Media).then(|| Pin::of(status, headers, orb.mime.as_ref().map(super::orb::Mime::essence))).flatten();
    let patience = share.patience();
    let (mut held, mut body) = (share.hold(), Vec::new());
    let buffered = async {
        let mut complete = false;
        loop {
            match orb.check(&body, complete) {
                Verdict::Allowed => break,
                Verdict::Blocked(why) => return Err(blocked(url, why)),
                Verdict::Wants(size) => complete = read(&mut response, &mut body, size, &mut held, patience.idle).await?,
            }
        }
        if destination == Destination::Script && !orb.mime.as_ref().is_some_and(super::orb::Mime::is_javascript) && !complete {
            complete = read(&mut response, &mut body, usize::MAX, &mut held, patience.idle).await?;
        }
        if let Some(why) = unfit(destination, status, &orb, &body) {
            return Err(blocked(url, why));
        }
        if destination.seals() && !complete && pin.is_none() {
            read(&mut response, &mut body, usize::MAX, &mut held, patience.idle).await?;
            complete = true;
        }
        Ok(complete)
    };
    let complete = ntex::time::timeout(patience.whole, buffered)
        .await
        .map_err(|()| Stop::Failed(format!("the response did not end within {} s", patience.whole.as_secs())))??;
    let (streamed, rest, sealed) = match pin.filter(|_| !complete) {
        Some(pin) => {
            let (media, rest) = MediaResource::new(url.clone(), sent, policy, proxies, pin, status == 206).answered(response, body, held);
            (Some(media), rest, None)
        }
        None => {
            drop(response);
            (None, None, destination.seals().then_some((body, held)))
        }
    };
    let hidden =
        Event::Response { status: 0, status_text: String::new(), headers: Vec::new(), url: String::new(), redirected: false, tainting: Tainting::Opaque };
    if !events.emit(hidden).await {
        return Err(Stop::Gone);
    }
    if let Some(media) = streamed
        && !events.emit(Event::SealedMedia(media)).await
    {
        return Err(Stop::Gone);
    }
    if let Some((body, held)) = sealed {
        let encoding = orb.mime.as_ref().and_then(super::orb::Mime::encoding).unwrap_or(encoding_rs::UTF_8);
        let consumer = policy.consumer.filter(|_| destination == Destination::Media);
        if !events.emit(Event::Sealed { body, destination, encoding, consumer, held }).await {
            return Err(Stop::Gone);
        }
    }
    if !events.emit(Event::End).await {
        return Err(Stop::Gone);
    }
    if let Some(rest) = rest {
        rest.await;
    }
    Ok(())
}

pub(super) struct Pinned {
    pub(super) hops: Vec<proxy::Hop>,
    pub(super) targets: Vec<proxy::Target>,
}

pub(super) async fn connect(url: &Url, policy: &Policy, proxies: &proxy::Shared) -> Result<Option<Pinned>, Stop> {
    let target = proxy::Target::of(url).ok_or_else(|| Stop::Failed(format!("{url} has no host to reach")))?;
    if address::is_loopback_name(&target.host) {
        address::reachable(&target, policy.reach).await.map_err(|why| blocked(url, why))?;
        let loopback: [std::net::IpAddr; 2] = [std::net::Ipv4Addr::LOCALHOST.into(), std::net::Ipv6Addr::LOCALHOST.into()];
        return Ok(Some(Pinned { hops: vec![proxy::Hop::Direct], targets: loopback.map(|address| target.clone().pinned_to(address)).to_vec() }));
    }
    if policy.reach == address::Space::Local {
        return Ok(None);
    }
    let address = address::reachable(&target, policy.reach).await.map_err(|why| blocked(url, why))?;
    let hops = match proxy::route(proxies, url.as_str()).await {
        proxy::Route::Direct => vec![proxy::Hop::Direct],
        proxy::Route::Through(hops, _) => hops,
    };
    Ok(Some(Pinned { hops, targets: vec![target.pinned_to(address)] }))
}

impl Pinned {
    pub(super) async fn open(&self) -> Result<(proxy::Tunnel, &proxy::Target), String> {
        let mut failures = Vec::new();
        for target in &self.targets {
            match proxy::open(&self.hops, target).await {
                Ok(tunnel) => return Ok((tunnel, target)),
                Err(failure) => failures.push(failure),
            }
        }
        Err(failures.join("; "))
    }
}

pub(super) async fn respond(
    method: &Method,
    url: &Url,
    headers: &[(String, String)],
    body: Option<Upload>,
    proxies: &proxy::Shared,
    policy: &Policy,
) -> Result<Response, Stop> {
    if let Some(served) = policy.served(url) {
        let mut local = served.answer(method, url);
        let mut held = policy.share.hold();
        held.grow(local.body.len()).map_err(|short| Stop::Failed(short.to_string()))?;
        local.held = Some(held);
        return Ok(Response::Local(local));
    }
    let line = policy.share.line().await;
    hop(method, url, headers, body, proxies, policy).await.map(|response| Response::Network(response, line))
}

async fn hop(
    method: &Method,
    url: &Url,
    headers: &[(String, String)],
    body: Option<Upload>,
    proxies: &proxy::Shared,
    policy: &Policy,
) -> Result<ClientResponse, Stop> {
    let (request, dialed) = match connect(url, policy, proxies).await? {
        Some(pinned) => {
            let (io, target) = pinned.open().await.map_err(Stop::Failed)?;
            let (request, dialed) = super::dialed(io.boxed(), method, &target.path, &target.authority);
            (request.no_decompress(), Some(dialed))
        }
        None => match proxy::route(proxies, url.as_str()).await {
            proxy::Route::Direct => (crate::runtime::http::client().request(method.clone(), url.as_str()).no_decompress(), None),
            proxy::Route::Through(hops, target) => {
                let io = proxy::open(&hops, &target).await.map_err(Stop::Failed)?;
                let (request, dialed) = super::dialed(io.boxed(), method, &target.path, &target.authority);
                (request.no_decompress(), Some(dialed))
            }
        },
    };
    super::send(request, headers, body, dialed, Some(policy.share.patience().head)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect()
    }

    #[test]
    fn a_served_origin_answers_only_its_own_http_urls() {
        let served = Served::new("http://acde.local", |_| Found::Missing);
        let serves = |url: &str| served.serves(&Url::parse(url).expect("a URL"));
        assert!(serves("http://acde.local/a.js") && serves("http://ACDE.local:80/"));
        for url in ["https://acde.local/a.js", "http://acde.local:8080/", "ws://acde.local/", "http://acde.local.evil/", "blob:http://acde.local/1"] {
            assert!(!serves(url), "{url}");
        }
    }

    #[test]
    fn forbidden_request_headers_are_the_fetch_standards() {
        for name in
            ["Origin", "Referer", "Host", "Cookie", "cookie2", "Proxy-Authorization", "Sec-Fetch-Site", "Content-Length", "Via", "DNT", "Accept-Encoding"]
        {
            assert!(forbidden(name, "x"), "{name}");
        }
        assert!(forbidden("X-HTTP-Method-Override", "GET, TRACE"));
        assert!(!forbidden("X-HTTP-Method-Override", "PUT"));
        for name in ["Accept", "Authorization", "Content-Type", "User-Agent", "X-Custom"] {
            assert!(!forbidden(name, "x"), "{name}");
        }
        assert!(forbidden_method("trace") && forbidden_method("CONNECT") && !forbidden_method("PATCH"));
    }

    #[test]
    fn cors_checks_follow_the_fetch_standard() {
        let any = pairs(&[("access-control-allow-origin", "*")]);
        assert!(cors_check(&any, "http://acde.local", false).is_ok());
        assert!(cors_check(&any, "http://acde.local", true).is_err());
        assert!(cors_check(&[], "http://acde.local", false).is_err());
        let exact = pairs(&[("access-control-allow-origin", "http://acde.local"), ("access-control-allow-credentials", "true")]);
        assert!(cors_check(&exact, "http://acde.local", true).is_ok());
        assert!(cors_check(&exact, "null", false).is_err());
        assert!(cors_check(&pairs(&[("access-control-allow-origin", "http://acde.local")]), "http://acde.local", true).is_err());
        let preflight = pairs(&[("access-control-allow-methods", "PUT, DELETE"), ("access-control-allow-headers", "Authorization, x-a")]);
        assert!(preflight_check(&preflight, &Method::PUT, &["authorization".into(), "x-a".into()], false).is_ok());
        assert!(preflight_check(&preflight, &Method::PATCH, &[], false).is_err());
        assert!(preflight_check(&preflight, &Method::PUT, &["x-b".into()], false).is_err());
        let wild = pairs(&[("access-control-allow-methods", "*"), ("access-control-allow-headers", "*")]);
        assert!(preflight_check(&wild, &Method::DELETE, &["x-b".into()], false).is_ok());
        assert!(preflight_check(&wild, &Method::GET, &["authorization".into()], false).is_err(), "'*' never covers Authorization");
        assert!(preflight_check(&wild, &Method::DELETE, &[], true).is_err(), "'*' is no wildcard with credentials");
        let shown = exposed(
            pairs(&[
                ("content-type", "a"),
                ("x-shown", "1"),
                ("x-hidden", "1"),
                ("set-cookie", "a=1"),
                ("access-control-expose-headers", "x-shown, set-cookie"),
            ]),
            false,
        );
        assert_eq!(shown, pairs(&[("content-type", "a"), ("x-shown", "1")]));
        assert_eq!(
            unsafe_names(&pairs(&[("Content-Type", "application/json"), ("accept", "*/*"), ("X-A", "1"), ("x-a", "2"), ("user-agent", "acde")])),
            vec!["content-type", "x-a"]
        );
    }
}
