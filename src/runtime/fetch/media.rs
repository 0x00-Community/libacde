use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::future::AbortHandle;
use ntex::http::Method;
use url::Url;

use super::orb::{self, Orb, Verdict};
use super::share::Held;
use super::web::{self, Policy};
use crate::runtime::proxy;

pub const BLOCK: usize = 256 << 10;
pub const CACHED_BLOCKS: usize = 32;
const IN_FLIGHT: usize = 2;
const FEEDS: usize = 3;
const READ_THROUGH: u64 = 8;
const PARKED: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Pin {
    pub(super) length: u64,
    pub(super) mime: Option<String>,
    etag: Option<String>,
    modified: Option<String>,
}

fn encoded(headers: &[(String, String)]) -> bool {
    orb::joined(headers, "content-encoding").is_some_and(|coding| !coding.trim().eq_ignore_ascii_case("identity"))
}

impl Pin {
    pub(super) fn of(status: u16, headers: &[(String, String)], mime: Option<&str>) -> Option<Self> {
        if encoded(headers) {
            return None;
        }
        let length = match status {
            206 => orb::content_range(headers).filter(|range| range.first == 0)?.total?,
            200 => orb::joined(headers, "content-length")?.trim().parse::<u64>().ok()?,
            _ => return None,
        };
        (length > 0).then(|| Self {
            length,
            mime: mime.map(str::to_owned),
            etag: orb::joined(headers, "etag"),
            modified: orb::joined(headers, "last-modified"),
        })
    }

    pub(super) fn later(&self, status: u16, headers: &[(String, String)], asked: u64) -> Result<u64, String> {
        let start = match status {
            206 => {
                let range = orb::content_range(headers).ok_or("a partial answer without a byte range")?;
                if range.first != asked || range.total != Some(self.length) {
                    return Err(format!("asked for bytes {asked}- of {}, the server sent {range:?}", self.length));
                }
                range.first
            }
            200 => {
                let length = orb::joined(headers, "content-length").and_then(|length| length.trim().parse::<u64>().ok());
                if length.is_some_and(|length| length != self.length) {
                    return Err(format!("the whole answer has {length:?} bytes, not {}", self.length));
                }
                0
            }
            status => return Err(format!("the server answered {status} to a later range")),
        };
        if encoded(headers) {
            return Err("a later range came content-encoded".into());
        }
        if let Verdict::Blocked(why) = orb::later_range(headers, self.mime.as_deref()) {
            return Err(why.into());
        }
        let changed = |name: &str, first: &Option<String>| first.as_ref().zip(orb::joined(headers, name)).is_some_and(|(first, now)| *first != now);
        if changed("etag", &self.etag) || changed("last-modified", &self.modified) {
            return Err("the media resource changed since it was first loaded".into());
        }
        Ok(start)
    }
}

pub struct MediaResource(Arc<Remote>);

struct Remote {
    url: Url,
    headers: Vec<(String, String)>,
    policy: Policy,
    proxies: proxy::Shared,
    pin: Pin,
    ranges: Option<bool>,
}

impl std::fmt::Debug for MediaResource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaResource").field("length", &self.0.pin.length).finish_non_exhaustive()
    }
}

impl PartialEq for MediaResource {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for MediaResource {}

impl MediaResource {
    pub(super) fn new(url: Url, headers: &[(String, String)], policy: &Policy, proxies: &proxy::Shared, pin: Pin, partial: bool) -> Self {
        let headers = headers.iter().filter(|(name, _)| !name.eq_ignore_ascii_case("range")).cloned().collect();
        let remote = Remote { url, headers, policy: policy.clone(), proxies: proxies.clone(), pin, ranges: partial.then_some(true) };
        Self(Arc::new(remote))
    }

    pub fn len(&self) -> u64 {
        self.0.pin.length
    }

    pub fn consumer(&self) -> Option<u32> {
        self.0.policy.consumer
    }

    pub fn is_empty(&self) -> bool {
        self.0.pin.length == 0
    }

    pub fn open(self) -> Result<Reader, String> {
        let mut held = self.0.policy.share.hold();
        held.grow(charge(self.0.pin.length)).map_err(|short| short.to_string())?;
        let (closing, closed) = async_channel::bounded(1);
        let state = State { ranges: self.0.ranges, ..State::default() };
        Ok(Reader { remote: self.0, state: Mutex::new(state), closing, closed, asked: AtomicU32::new(0), _held: held })
    }
}

fn charge(length: u64) -> usize {
    let most = (CACHED_BLOCKS + FEEDS * (IN_FLIGHT + 1)) as u64;
    length.div_ceil(BLOCK as u64).min(most) as usize * BLOCK
}

enum Piece {
    Start(u64),
    Block(Vec<u8>),
    End,
    Failed(String),
}

struct Feed {
    next: u64,
    used: u64,
    pieces: async_channel::Receiver<Piece>,
    abort: AbortHandle,
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.abort.abort();
    }
}

#[derive(Default)]
struct State {
    blocks: HashMap<u64, Arc<[u8]>>,
    order: VecDeque<u64>,
    feeds: Vec<Feed>,
    used: u64,
    ranges: Option<bool>,
}

impl State {
    fn cached(&mut self, index: u64) -> Option<Arc<[u8]>> {
        let block = self.blocks.get(&index)?.clone();
        if let Some(at) = self.order.iter().position(|&kept| kept == index) {
            self.order.remove(at);
        }
        self.order.push_back(index);
        Some(block)
    }

    fn keep(&mut self, index: u64, block: Vec<u8>) {
        if self.blocks.insert(index, block.into()).is_none() {
            self.order.push_back(index);
        }
        while self.order.len() > CACHED_BLOCKS {
            if let Some(oldest) = self.order.pop_front() {
                self.blocks.remove(&oldest);
            }
        }
    }

    fn feeding(&self, index: u64) -> Option<usize> {
        let reaches = |feed: &&Feed| feed.next <= index && (index - feed.next <= READ_THROUGH || self.ranges == Some(false));
        self.feeds.iter().enumerate().filter(|(_, feed)| reaches(feed)).max_by_key(|(_, feed)| feed.next).map(|(at, _)| at)
    }

    fn make_room(&mut self) {
        if self.ranges == Some(false) {
            self.feeds.clear();
        }
        while self.feeds.len() >= FEEDS {
            if let Some(oldest) = self.feeds.iter().enumerate().min_by_key(|(_, feed)| feed.used).map(|(at, _)| at) {
                self.feeds.swap_remove(oldest);
            }
        }
    }
}

pub struct Reader {
    remote: Arc<Remote>,
    state: Mutex<State>,
    closing: async_channel::Sender<()>,
    closed: async_channel::Receiver<()>,
    asked: AtomicU32,
    _held: Held,
}

fn closed() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::ConnectionAborted, "the media source was closed")
}

fn failed(why: impl Into<String>) -> std::io::Error {
    std::io::Error::other(why.into())
}

impl Reader {
    pub fn requests(&self) -> u32 {
        self.asked.load(Ordering::Acquire)
    }

    pub fn buffered(&self) -> usize {
        crate::media::lock(&self.state).blocks.values().map(|block| block.len()).sum()
    }

    pub fn feeds(&self) -> usize {
        crate::media::lock(&self.state).feeds.len()
    }

    fn feed_from(&self, index: u64, ranges: Option<bool>) -> Feed {
        let from = if ranges == Some(false) { 0 } else { index * BLOCK as u64 };
        let (out, pieces) = async_channel::bounded(IN_FLIGHT);
        let remote = self.remote.clone();
        self.asked.fetch_add(1, Ordering::AcqRel);
        log::debug!(target: "media::remote", "asking for bytes {from}- of {}", remote.pin.length);
        let abort = crate::runtime::rt::spawn_abortable(async move {
            crate::runtime::rt::local(move || async move {
                if let Err(why) = pump(&remote, from, &out).await {
                    _ = out.send(Piece::Failed(why)).await;
                }
            })
            .await;
        });
        Feed { next: from / BLOCK as u64, used: 0, pieces, abort }
    }

    fn next_piece(&self, pieces: &async_channel::Receiver<Piece>) -> std::io::Result<Option<Piece>> {
        if self.closing.is_closed() {
            return Err(closed());
        }
        let next = futures_lite::future::block_on(futures_lite::future::or(async { Some(pieces.recv().await.ok()) }, async {
            _ = self.closed.recv().await;
            None
        }));
        next.ok_or_else(closed)
    }
}

impl crate::media::Ranged for Reader {
    fn size(&self) -> u64 {
        self.remote.pin.length
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.closing.is_closed() {
            return Err(closed());
        }
        if buf.is_empty() || offset >= self.remote.pin.length {
            return Ok(0);
        }
        let index = offset / BLOCK as u64;
        let mut state = crate::media::lock(&self.state);
        loop {
            if let Some(block) = state.cached(index) {
                let at = (offset - index * BLOCK as u64) as usize;
                let n = buf.len().min(block.len().saturating_sub(at));
                buf[..n].copy_from_slice(&block[at..at + n]);
                return Ok(n);
            }
            let at = match state.feeding(index) {
                Some(at) => at,
                None => {
                    state.make_room();
                    let feed = self.feed_from(index, state.ranges);
                    state.feeds.push(feed);
                    state.feeds.len() - 1
                }
            };
            state.used += 1;
            let used = state.used;
            state.feeds[at].used = used;
            let pieces = state.feeds[at].pieces.clone();
            match self.next_piece(&pieces)? {
                Some(Piece::Start(from)) => {
                    let asked = state.feeds[at].next * BLOCK as u64;
                    if from != asked {
                        state.ranges = Some(false);
                    } else if from > 0 {
                        state.ranges = Some(true);
                    }
                    state.feeds[at].next = from / BLOCK as u64;
                }
                Some(Piece::Block(block)) => {
                    let next = state.feeds[at].next;
                    state.feeds[at].next += 1;
                    state.keep(next, block);
                }
                Some(Piece::End) => {
                    state.feeds.swap_remove(at);
                    if !state.blocks.contains_key(&index) {
                        return Err(failed(format!("the media response ended before byte {offset}")));
                    }
                }
                Some(Piece::Failed(why)) => {
                    state.feeds.swap_remove(at);
                    log::warn!(target: "media::remote", "{why}");
                    return Err(failed(why));
                }
                None => {
                    state.feeds.swap_remove(at);
                }
            }
        }
    }

    fn close(&self) {
        self.closing.close();
    }
}

async fn pump(remote: &Remote, from: u64, out: &async_channel::Sender<Piece>) -> Result<(), String> {
    let url = &remote.url;
    remote.policy.check(url)?;
    let mut headers = remote.headers.clone();
    headers.push(("range".into(), format!("bytes={from}-")));
    let mut response = web::respond(&Method::GET, url, &headers, None, &remote.proxies, &remote.policy).await.map_err(super::Stop::message)?;
    let status = response.status();
    let all = response.headers();
    let start = remote.pin.later(status, &all, from)?;
    if !send(out, Piece::Start(start)).await {
        return Ok(());
    }
    let idle = remote.policy.share.patience().idle;
    let length = remote.pin.length;
    let mut block = Vec::with_capacity(BLOCK);
    let (mut at, mut sniffed) = (start, start > 0);
    loop {
        let chunk = response.next_chunk(idle).await.map_err(super::Stop::message)?;
        let done = chunk.is_none();
        if let Some(chunk) = chunk {
            block.extend_from_slice(&chunk);
        }
        if at + block.len() as u64 > length {
            return Err(format!("the media response runs past its {length} bytes"));
        }
        if !sniffed && (block.len() >= orb::SNIFFED || done) {
            match Orb::new(status, &all, true).check(&block, done) {
                Verdict::Allowed => sniffed = true,
                Verdict::Blocked(why) => return Err(why.into()),
                Verdict::Wants(_) => return Err("ORB: the media response does not pass on its first bytes".into()),
            }
        }
        while sniffed && block.len() >= BLOCK {
            let rest = block.split_off(BLOCK);
            if !send(out, Piece::Block(std::mem::replace(&mut block, rest))).await {
                return Ok(());
            }
            at += BLOCK as u64;
        }
        if done {
            if at + block.len() as u64 != length {
                return Err(format!("the media response ended at byte {} of {length}", at + block.len() as u64));
            }
            if (!block.is_empty() && !send(out, Piece::Block(block)).await) || !send(out, Piece::End).await {
                return Ok(());
            }
            return Ok(());
        }
    }
}

async fn send(out: &async_channel::Sender<Piece>, piece: Piece) -> bool {
    matches!(ntex::time::timeout(PARKED, out.send(piece)).await, Ok(Ok(())))
}

#[cfg(test)]
#[path = "media_tests.rs"]
mod tests;
