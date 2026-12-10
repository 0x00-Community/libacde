use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;

use crate::host::binding::Value;
use crate::host::origin::{self, Authority, HOME, Held, Origin};
use crate::render::Resource;
use crate::runtime::{
    Deliver, Dial, FetchClient, FetchDestination, FetchEvent as Event, FetchFound as Found, FetchHeld, FetchMode, FetchPolicy, FetchRedirect, FetchShare,
};

const MAX_BYTES: usize = 64 << 20;
const POLL: std::time::Duration = std::time::Duration::from_millis(50);
const ACCEPT: &str = "text/html,application/xhtml+xml,*/*;q=0.8";

pub(super) struct Load {
    pub(super) url: String,
    pub(super) srcdoc: Option<String>,
    pub(super) initiator: Authority,
    pub(super) user_agent: Option<String>,
    pub(super) package: Vec<Resource>,
    pub(super) ancestors: Vec<Held>,
    pub(super) share: FetchShare,
}

#[derive(Debug, PartialEq)]
pub(super) enum Document {
    Inline { url: String, text: String },
    Page { url: String },
    Fetched { url: String, status: u16, kind: Option<String>, bytes: Vec<u8>, held: FetchHeld },
    Failed { url: String, error: String },
}

fn refused(url: &str, why: &str) -> Document {
    failed(url, why, why)
}

fn failed(url: &str, why: &str, shown: &str) -> Document {
    log::warn!("{}: the frame document {} is not loaded: {why}", crate::host::rt::web_name(), url.chars().take(120).collect::<String>());
    Document::Failed { url: url.to_owned(), error: shown.to_owned() }
}

pub(super) enum Step {
    Done(Document),
    Fetch(url::Url),
}

impl Load {
    #[cfg(test)]
    pub(super) fn run(self, child: &Held, client: &FetchClient) -> Document {
        match self.begin(child) {
            Step::Done(document) => document,
            Step::Fetch(url) => self.fetched(url, child, client, &AtomicBool::new(false)),
        }
    }

    pub(super) fn begin(&self, child: &Held) -> Step {
        Step::Done(match self.document(child) {
            Ok(document) => document,
            Err(url) => return Step::Fetch(url),
        })
    }

    fn document(&self, child: &Held) -> Result<Document, url::Url> {
        let initiator = self.initiator.origin().clone();
        let from_app = self.initiator.is_from_app();
        if let Some(text) = &self.srcdoc {
            origin::settle(child, initiator, from_app);
            return Ok(Document::Inline { url: self.url.clone(), text: text.clone() });
        }
        if self.url.is_empty() || self.url.eq_ignore_ascii_case("about:blank") {
            origin::settle(child, initiator, from_app);
            return Ok(Document::Inline { url: "about:blank".into(), text: String::new() });
        }
        let Ok(url) = url::Url::parse(&self.url) else { return Ok(refused(&self.url, "not a URL")) };
        let schemes = self.initiator.app_schemes();
        let target = Origin::of(&url, schemes);
        Ok(match url.scheme() {
            _ if self.initiator.owns(&target) => {
                if !self.initiator.is_app_owned() && !from_app {
                    return Ok(refused(&self.url, "a document of another origin may not frame the app's own pages"));
                }
                self.packaged(url, target, child)
            }
            "data" => {
                origin::settle(child, Origin::opaque(), from_app);
                Document::Page { url: self.url.clone() }
            }
            "blob" if !target.is_opaque() && target == initiator => {
                origin::settle(child, target, from_app);
                Document::Page { url: self.url.clone() }
            }
            "http" | "https" => return Err(url),
            _ => refused(&self.url, "a frame loads http(s), data: and same-origin blob: documents and the app's own pages"),
        })
    }

    fn allowance(&self) -> crate::host::dom::Allowance {
        crate::host::dom::Allowance { system: self.initiator.is_app_owned(), most: crate::host::dom::read_budget() }
    }

    fn packaged(&self, url: url::Url, target: Origin, child: &Held) -> Document {
        let found = |url: &url::Url| {
            if target == Origin::home() { crate::host::dom::package_found(&self.package, url, self.allowance()) } else { Found::Missing }
        };
        let (landed, found) = match found(&url) {
            Found::Moved(folder) => {
                let again = found(&folder);
                (folder, again)
            }
            other => (url, other),
        };
        let realm = origin::settle(child, target, true);
        match found {
            Found::File { body, kind } => {
                let mut held = self.share.hold();
                if let Err(short) = held.grow(body.len()) {
                    return refused(&self.url, &short.to_string());
                }
                Document::Fetched { url: landed.to_string(), status: 200, kind: Some(kind), bytes: body, held }
            }
            _ if realm.origin().is_opaque() => refused(&self.url, "the app's package has no such file, and a sandboxed frame does not reach the app's backend"),
            _ => Document::Page { url: self.url.clone() },
        }
    }

    fn embeddable(&self, headers: &[(String, String)], landed: &str) -> Result<(), String> {
        let Ok(landed) = url::Url::parse(landed) else { return Err("it landed on no URL".to_owned()) };
        let ancestors: Vec<Origin> = self.ancestors.iter().map(|held| origin::read(held).origin().clone()).collect();
        super::framing::embeddable(headers, &landed, &ancestors)
    }

    pub(super) fn fetched(&self, url: url::Url, child: &Held, client: &FetchClient, stopping: &AtomicBool) -> Document {
        let policy = FetchPolicy {
            origin: self.initiator.origin().tuple().map(str::to_owned),
            mode: FetchMode::Navigate,
            destination: FetchDestination::Document,
            credentials: false,
            redirect: FetchRedirect::Follow,
            reach: self.initiator.reach(),
            tainted: false,
            unreachable: vec![HOME.to_owned()],
            served: None,
            share: self.share.clone(),
            consumer: None,
        };
        let mut headers = vec![vec!["accept".to_owned(), ACCEPT.to_owned()]];
        headers.extend(self.user_agent.iter().map(|agent| vec!["user-agent".to_owned(), agent.clone()]));
        let asked = url.to_string();
        let (tx, rx) = std::sync::mpsc::channel::<(Event, futures_channel::oneshot::Sender<()>)>();
        let deliver: Deliver = Arc::new(move |event, taken| tx.send((event, taken)).is_ok());
        let connection = match client.request(Dial::Web { url: asked.clone(), policy }, "GET".into(), String::new(), headers, None, deliver) {
            Ok(connection) => connection,
            Err(error) => return refused(&asked, &error),
        };
        let (mut landed, mut status, mut kind, mut bytes, mut held) = (asked.clone(), 0, None, Vec::new(), self.share.hold());
        loop {
            if stopping.load(Ordering::SeqCst) {
                client.abort(connection);
                return refused(&asked, "the frame closed");
            }
            let (event, taken) = match rx.recv_timeout(POLL) {
                Ok(received) => received,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return refused(&asked, "the connection closed before the document ended"),
            };
            _ = taken.send(());
            match event {
                Event::Response { status: answered, headers, url, .. } => {
                    if let Err(why) = self.embeddable(&headers, &url) {
                        client.abort(connection);
                        return refused(&url, &why);
                    }
                    (landed, status) = (url, answered);
                    kind = headers.into_iter().find(|(name, _)| name.eq_ignore_ascii_case("content-type")).map(|(_, value)| value);
                }
                Event::Chunk(data) => {
                    if bytes.len() + data.len() > MAX_BYTES {
                        client.abort(connection);
                        return refused(&asked, "the document is larger than 64 MiB");
                    }
                    if let Err(short) = held.grow(data.len()) {
                        client.abort(connection);
                        return refused(&asked, &short.to_string());
                    }
                    bytes.extend_from_slice(&data);
                }
                Event::End => break,
                Event::Error(error) => return failed(&asked, &error, crate::runtime::NETWORK_ERROR),
                _ => {}
            }
        }
        origin::settle(child, Origin::of_url(&landed, self.initiator.app_schemes()), false);
        Document::Fetched { url: landed, status, kind, bytes, held }
    }
}

pub(super) fn value(document: Document) -> Value {
    let fields: Vec<(&'static str, Value)> = match document {
        Document::Inline { url, text } => vec![("url", url.into()), ("text", text.into())],
        Document::Page { url } => vec![("url", url.into()), ("page", true.into())],
        Document::Fetched { url, status, kind, bytes, held: _ } => {
            vec![("url", url.into()), ("status", status.into()), ("type", kind.into()), ("bytes", bytes.into())]
        }
        Document::Failed { url, error } => vec![("url", url.into()), ("error", error.into())],
    };
    Value::Object(fields)
}
