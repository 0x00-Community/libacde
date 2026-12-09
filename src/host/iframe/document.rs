use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;

use crate::host::binding::Value;
use crate::host::origin::{self, HOME, Held, Origin, Realm};
use crate::render::Resource;
use crate::runtime::{Deliver, Dial, FetchClient, FetchEvent as Event, FetchMode, FetchPolicy, FetchRedirect};

const MAX_BYTES: usize = 64 << 20;
const POLL: std::time::Duration = std::time::Duration::from_millis(50);
const ACCEPT: &str = "text/html,application/xhtml+xml,*/*;q=0.8";

pub(super) struct Load {
    pub(super) url: String,
    pub(super) srcdoc: Option<String>,
    pub(super) initiator: Realm,
    pub(super) resources: Vec<Resource>,
    pub(super) user_agent: Option<String>,
}

#[derive(Debug, PartialEq)]
pub(super) enum Document {
    Inline { url: String, text: String },
    Page { url: String },
    Fetched { url: String, status: u16, kind: Option<String>, bytes: Vec<u8> },
    Failed { url: String, error: String },
}

fn refused(url: &str, why: &str) -> Document {
    log::warn!("{}: the frame document {} is not loaded: {why}", crate::host::rt::web_name(), url.chars().take(120).collect::<String>());
    Document::Failed { url: url.to_owned(), error: why.to_owned() }
}

pub(super) enum Step {
    Done(Document),
    Fetch(url::Url),
}

impl Load {
    #[cfg(test)]
    pub(super) fn run(self, child: &Held, client: &FetchClient) -> (Document, Vec<Resource>) {
        let document = match self.begin(child) {
            Step::Done(document) => document,
            Step::Fetch(url) => self.fetched(url, child, client, &AtomicBool::new(false)),
        };
        (document, self.resources(child))
    }

    pub(super) fn resources(self, child: &Held) -> Vec<Resource> {
        if origin::read(child).is_app_owned() { self.resources } else { Vec::new() }
    }

    pub(super) fn begin(&self, child: &Held) -> Step {
        Step::Done(match self.document(child) {
            Ok(document) => document,
            Err(url) => return Step::Fetch(url),
        })
    }

    fn document(&self, child: &Held) -> Result<Document, url::Url> {
        let initiator = self.initiator.origin().clone();
        if let Some(text) = &self.srcdoc {
            origin::settle(child, initiator);
            return Ok(Document::Inline { url: self.url.clone(), text: text.clone() });
        }
        if self.url.is_empty() || self.url.eq_ignore_ascii_case("about:blank") {
            origin::settle(child, initiator);
            return Ok(Document::Inline { url: "about:blank".into(), text: String::new() });
        }
        let Ok(url) = url::Url::parse(&self.url) else { return Ok(refused(&self.url, "not a URL")) };
        let schemes = self.initiator.app_schemes();
        let target = Origin::of(&url, schemes);
        Ok(match url.scheme() {
            _ if self.initiator.owns(&target) => {
                if !self.initiator.is_app_owned() {
                    return Ok(refused(&self.url, "a document of another origin may not frame the app's own pages"));
                }
                origin::settle(child, target);
                Document::Page { url: self.url.clone() }
            }
            "data" => Document::Page { url: self.url.clone() },
            "blob" if !target.is_opaque() && target == initiator => {
                origin::settle(child, target);
                Document::Page { url: self.url.clone() }
            }
            "http" | "https" => return Err(url),
            _ => refused(&self.url, "a frame loads http(s), data: and same-origin blob: documents and the app's own pages"),
        })
    }

    pub(super) fn fetched(&self, url: url::Url, child: &Held, client: &FetchClient, stopping: &AtomicBool) -> Document {
        let policy = FetchPolicy {
            origin: self.initiator.origin().tuple().map(str::to_owned),
            mode: FetchMode::Navigate,
            credentials: false,
            redirect: FetchRedirect::Follow,
            private_network: self.initiator.may_reach_private_networks(),
            tainted: false,
            unreachable: vec![HOME.to_owned()],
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
        let (mut landed, mut status, mut kind, mut bytes) = (asked.clone(), 0, None, Vec::new());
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
                    (landed, status) = (url, answered);
                    kind = headers.into_iter().find(|(name, _)| name.eq_ignore_ascii_case("content-type")).map(|(_, value)| value);
                }
                Event::Chunk(data) => {
                    bytes.extend_from_slice(&data);
                    if bytes.len() > MAX_BYTES {
                        return refused(&asked, "the document is larger than 64 MiB");
                    }
                }
                Event::End => break,
                Event::Error(error) => return refused(&asked, &error),
                _ => {}
            }
        }
        origin::settle(child, Origin::of_url(&landed, self.initiator.app_schemes()));
        Document::Fetched { url: landed, status, kind, bytes }
    }
}

fn resource(resource: Resource) -> Value {
    Value::Object(vec![("prefix", resource.prefix.into()), ("dirs", Value::Array(resource.dirs.into_iter().map(Value::from).collect()))])
}

pub(super) fn value((document, resources): (Document, Vec<Resource>)) -> Value {
    let mut fields: Vec<(&'static str, Value)> = match document {
        Document::Inline { url, text } => vec![("url", url.into()), ("text", text.into())],
        Document::Page { url } => vec![("url", url.into()), ("page", true.into())],
        Document::Fetched { url, status, kind, bytes } => {
            vec![("url", url.into()), ("status", status.into()), ("type", kind.into()), ("bytes", bytes.into())]
        }
        Document::Failed { url, error } => vec![("url", url.into()), ("error", error.into())],
    };
    fields.push(("resources", Value::Array(resources.into_iter().map(resource).collect())));
    Value::Object(fields)
}
