use std::collections::{BTreeMap, HashMap};
use std::io;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::media::lock;

const PIECE: usize = 256 << 10;
const CONNECTIONS: usize = 2;
const IDLE: Duration = Duration::from_millis(500);
const POLL: Duration = Duration::from_millis(25);
const RETRIES: u32 = 3;

pub trait Opener: Send + Sync + 'static {
    fn open(&self, request: u64, from: u64);
    fn cancel(&self, request: u64);
}

pub type Ack = Box<dyn FnOnce() + Send>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub ahead: u64,
    pub resume: u64,
    pub kept: u64,
    pub near: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { ahead: 24 << 20, resume: 20 << 20, kept: 64 << 20, near: 2 << 20 }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    pub received: u64,
    pub length: Option<u64>,
    pub ranges: Option<bool>,
    pub fetching: bool,
    pub waiting: bool,
    pub failure: Option<String>,
    pub spans: Vec<(u64, u64)>,
}

#[derive(Clone)]
pub struct Remote(Arc<Inner>);

struct Inner {
    state: Mutex<State>,
    wake: Condvar,
    opener: Box<dyn Opener>,
}

struct Piece {
    data: Vec<u8>,
    used: u64,
}

struct Connection {
    from: u64,
    at: u64,
    answered: bool,
    read: u64,
    used: Instant,
    held: Option<Ack>,
    wanted: u64,
}

impl Connection {
    fn new(from: u64, read: u64) -> Self {
        Connection { from, at: from, answered: false, read, used: Instant::now(), held: None, wanted: read }
    }

    fn delivered(&self) -> bool {
        self.at > self.wanted
    }

    fn ahead(&self) -> u64 {
        self.at.saturating_sub(self.read.max(self.from))
    }

    fn brings(&self, offset: u64, ranges: Option<bool>, near: u64) -> bool {
        offset >= self.at && (ranges == Some(false) || offset - self.at <= near)
    }
}

enum Act {
    Open(u64, u64),
    Cancel(u64),
    Ack(Ack),
    Drop(Ack),
}

#[derive(Default)]
struct State {
    limits: Limits,
    length: Option<u64>,
    answered: bool,
    sizeless: bool,
    measuring: usize,
    ranges: Option<bool>,
    pieces: BTreeMap<u64, Piece>,
    kept: u64,
    peak: u64,
    tick: u64,
    next: u64,
    connections: HashMap<u64, Connection>,
    received: u64,
    failure: Option<String>,
    closed: bool,
    failures: u32,
    waiting: usize,
    interrupt: u64,
}

fn header<'h>(headers: &'h [(String, String)], name: &str) -> Option<&'h str> {
    headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim())
}

fn content_range(value: &str) -> Option<(u64, Option<u64>)> {
    let rest = value.trim().strip_prefix("bytes")?.trim_start();
    let (span, total) = rest.split_once('/')?;
    let (first, last) = span.trim().split_once('-')?;
    let (first, last): (u64, u64) = (first.trim().parse().ok()?, last.trim().parse().ok()?);
    if last < first {
        return None;
    }
    let total = match total.trim() {
        "*" => None,
        n => Some(n.parse::<u64>().ok().filter(|t| *t > last)?),
    };
    Some((first, total))
}

impl State {
    fn copy(&mut self, offset: u64, buf: &mut [u8]) -> Option<usize> {
        let (&start, piece) = self.pieces.range_mut(..=offset).next_back()?;
        let skip = usize::try_from(offset - start).ok()?;
        let rest = piece.data.get(skip..).filter(|rest| !rest.is_empty())?;
        let n = rest.len().min(buf.len());
        buf[..n].copy_from_slice(&rest[..n]);
        self.tick += 1;
        piece.used = self.tick;
        Some(n)
    }

    fn consumed(&mut self, offset: u64, n: usize, acts: &mut Vec<Act>) {
        let end = offset + n as u64;
        for connection in self.connections.values_mut() {
            if connection.from <= offset && offset <= connection.at {
                connection.read = connection.read.max(end);
                connection.used = Instant::now();
                if connection.ahead() <= self.limits.resume
                    && let Some(ack) = connection.held.take()
                {
                    acts.push(Act::Ack(ack));
                }
            }
        }
    }

    fn cancel(&mut self, request: u64, acts: &mut Vec<Act>) {
        if let Some(connection) = self.connections.remove(&request) {
            if let Some(ack) = connection.held {
                acts.push(Act::Drop(ack));
            }
            acts.push(Act::Cancel(request));
        }
    }

    fn want(&mut self, offset: u64, acts: &mut Vec<Act>) {
        let (ranges, limits) = (self.ranges, self.limits);
        if !self.answered && !self.connections.is_empty() {
            return;
        }
        let now = Instant::now();
        if let Some(connection) = self.connections.values_mut().find(|c| c.brings(offset, ranges, limits.near)) {
            connection.read = connection.read.max(offset);
            connection.wanted = connection.wanted.max(offset);
            connection.used = now;
            if connection.ahead() <= limits.resume
                && let Some(ack) = connection.held.take()
            {
                acts.push(Act::Ack(ack));
            }
            return;
        }
        let stale: Vec<u64> = if ranges == Some(false) {
            self.connections.keys().copied().collect()
        } else {
            self.connections.iter().filter(|(_, c)| now.duration_since(c.used) > IDLE).map(|(id, _)| *id).collect()
        };
        for request in stale {
            self.cancel(request, acts);
        }
        while self.connections.len() >= CONNECTIONS {
            let Some(oldest) = self.connections.iter().min_by_key(|(_, c)| c.used).map(|(id, _)| *id) else { break };
            self.cancel(oldest, acts);
        }
        let from = if ranges == Some(false) { 0 } else { offset };
        let request = self.next;
        self.next += 1;
        self.connections.insert(request, Connection::new(from, offset));
        acts.push(Act::Open(request, from));
    }

    fn place(&mut self, mut at: u64, mut data: &[u8]) {
        if let Some(length) = self.length {
            let room = usize::try_from(length.saturating_sub(at)).unwrap_or(usize::MAX);
            data = &data[..data.len().min(room)];
        }
        self.tick += 1;
        let tick = self.tick;
        while !data.is_empty() {
            if let Some((&start, piece)) = self.pieces.range(..=at).next_back()
                && start + piece.data.len() as u64 > at
            {
                let skip = usize::try_from(start + piece.data.len() as u64 - at).unwrap_or(usize::MAX).min(data.len());
                at += skip as u64;
                data = &data[skip..];
                continue;
            }
            let room = self.pieces.range(at..).next().map_or(usize::MAX, |(&next, _)| usize::try_from(next - at).unwrap_or(usize::MAX));
            let take = match self.pieces.range_mut(..at).next_back() {
                Some((&start, piece)) if start + piece.data.len() as u64 == at && piece.data.len() < PIECE => {
                    let take = (PIECE - piece.data.len()).min(room).min(data.len());
                    piece.data.extend_from_slice(&data[..take]);
                    piece.used = tick;
                    take
                }
                _ => {
                    let take = PIECE.min(room).min(data.len());
                    let mut piece = Vec::with_capacity(PIECE.min(room));
                    piece.extend_from_slice(&data[..take]);
                    self.pieces.insert(at, Piece { data: piece, used: tick });
                    take
                }
            };
            self.kept += take as u64;
            at += take as u64;
            data = &data[take..];
        }
    }

    fn evict(&mut self) {
        if self.kept <= self.limits.kept {
            return;
        }
        let ahead: Vec<(u64, u64)> = self.connections.values().map(|c| (c.read.max(c.from).min(c.at), c.at)).collect();
        let mut old: Vec<(u64, u64)> = self
            .pieces
            .iter()
            .filter(|(start, piece)| {
                let end = **start + piece.data.len() as u64;
                !ahead.iter().any(|(from, to)| **start < *to && end > *from)
            })
            .map(|(start, piece)| (piece.used, *start))
            .collect();
        old.sort_unstable();
        for (_, start) in old {
            if self.kept <= self.limits.kept {
                break;
            }
            if let Some(piece) = self.pieces.remove(&start) {
                self.kept -= piece.data.len() as u64;
            }
        }
    }

    fn fail(&mut self, message: String, acts: &mut Vec<Act>) {
        self.failure.get_or_insert(message);
        let open: Vec<u64> = self.connections.keys().copied().collect();
        for request in open {
            self.cancel(request, acts);
        }
    }

    fn spans(&self) -> Vec<(u64, u64)> {
        let mut spans: Vec<(u64, u64)> = Vec::new();
        for (&start, piece) in &self.pieces {
            let end = start + piece.data.len() as u64;
            match spans.last_mut() {
                Some(last) if last.1 == start => last.1 = end,
                _ => spans.push((start, end)),
            }
        }
        spans
    }
}

fn stopped() -> io::Error {
    io::Error::other("the read was stopped")
}

impl Remote {
    pub fn new(opener: impl Opener) -> Remote {
        Remote::with_limits(opener, Limits::default())
    }

    pub fn with_limits(opener: impl Opener, limits: Limits) -> Remote {
        let mut state = State { limits, next: 1, ..State::default() };
        state.connections.insert(0, Connection::new(0, 0));
        Remote(Arc::new(Inner { state: Mutex::new(state), wake: Condvar::new(), opener: Box::new(opener) }))
    }

    pub fn start(&self) {
        self.0.opener.open(0, 0);
    }

    fn run(&self, acts: Vec<Act>) {
        for act in acts {
            match act {
                Act::Open(request, from) => self.0.opener.open(request, from),
                Act::Cancel(request) => self.0.opener.cancel(request),
                Act::Ack(ack) => ack(),
                Act::Drop(ack) => drop(ack),
            }
        }
    }

    pub fn answer(&self, request: u64, status: u16, headers: &[(String, String)]) -> Result<(), String> {
        let mut acts = Vec::new();
        let answered = {
            let mut s = lock(&self.0.state);
            let answered = self.answer_locked(&mut s, request, status, headers);
            if let Err(problem) = &answered
                && s.connections.contains_key(&request)
            {
                s.fail(problem.clone(), &mut acts);
            }
            self.0.wake.notify_all();
            answered
        };
        self.run(acts);
        answered
    }

    fn answer_locked(&self, s: &mut State, request: u64, status: u16, headers: &[(String, String)]) -> Result<(), String> {
        if s.closed {
            return Err("the media source is closed".into());
        }
        let Some(connection) = s.connections.get(&request) else { return Err("the request was cancelled".into()) };
        let from = connection.from;
        let encoded = header(headers, "content-encoding").is_some_and(|coding| !coding.eq_ignore_ascii_case("identity"));
        if encoded {
            return Err("the server compressed the media (Content-Encoding), so it has no byte ranges".into());
        }
        let (start, total, ranges) = match status {
            206 => {
                let range = header(headers, "content-range").ok_or("the server answered 206 without a Content-Range")?;
                let (start, total) = content_range(range).ok_or_else(|| format!("the server answered 206 with Content-Range {range:?}"))?;
                if start > from {
                    return Err(format!("the server answered from byte {start}, not {from}"));
                }
                (start, total, Some(true))
            }
            200 => {
                let total = header(headers, "content-length").and_then(|n| n.parse::<u64>().ok());
                let ranges = if from > 0 {
                    Some(false)
                } else if header(headers, "accept-ranges").is_some_and(|v| v.split(',').any(|unit| unit.trim().eq_ignore_ascii_case("bytes"))) {
                    s.ranges.or(Some(true))
                } else {
                    Some(false)
                };
                (0, total, ranges)
            }
            _ => return Err(format!("HTTP {status}")),
        };
        match (s.length, total) {
            (Some(known), Some(total)) if known != total => return Err(format!("the media changed while it played ({known} bytes, now {total})")),
            (None, Some(total)) if !s.answered => s.length = Some(total),
            _ => {}
        }
        if !s.answered {
            s.answered = true;
            s.sizeless = s.length.is_none();
        }
        s.ranges = ranges;
        if let Some(connection) = s.connections.get_mut(&request) {
            connection.at = start;
            connection.answered = true;
        }
        Ok(())
    }

    pub fn chunk(&self, request: u64, data: &[u8], ack: Ack) -> bool {
        let mut acts = Vec::new();
        let taking = {
            let mut s = lock(&self.0.state);
            let closed = s.closed;
            let at = match s.connections.get_mut(&request) {
                Some(connection) if connection.answered && !closed => {
                    let at = connection.at;
                    connection.at += data.len() as u64;
                    Some((at, connection.delivered()))
                }
                _ => None,
            };
            if let Some((at, delivered)) = at {
                s.received += data.len() as u64;
                if delivered {
                    s.failures = 0;
                }
                s.place(at, data);
                s.evict();
                s.peak = s.peak.max(s.kept);
                let measuring = s.measuring > 0 && s.length.is_none();
                let (over, limits) = (s.kept > s.limits.kept, s.limits);
                if measuring && at + data.len() as u64 > limits.kept {
                    let message = format!("the server gives no length, and the media is more than the {} MiB a stream may keep", limits.kept >> 20);
                    s.fail(message, &mut acts);
                } else if let Some(connection) = s.connections.get_mut(&request) {
                    if over || (!measuring && connection.ahead() >= limits.ahead) {
                        connection.held = Some(ack);
                    } else {
                        acts.push(Act::Ack(ack));
                    }
                }
                self.0.wake.notify_all();
            }
            at.is_some()
        };
        self.run(acts);
        taking
    }

    pub fn end(&self, request: u64) {
        let mut s = lock(&self.0.state);
        let Some(connection) = s.connections.remove(&request) else { return };
        if s.sizeless && s.length.is_none() {
            s.length = Some(connection.at);
        } else if s.length.is_some_and(|length| connection.at < length) && !connection.delivered() {
            s.failures += 1;
            if s.failures > RETRIES {
                s.failure.get_or_insert_with(|| format!("the server ends its answer early, at byte {}", connection.at));
            }
        }
        self.0.wake.notify_all();
    }

    pub fn failed(&self, request: u64, message: &str) {
        let mut acts = Vec::new();
        {
            let mut s = lock(&self.0.state);
            let Some(connection) = s.connections.remove(&request) else { return };
            if !connection.delivered() {
                s.failures += 1;
            }
            if let Some(ack) = connection.held {
                acts.push(Act::Drop(ack));
            }
            if !s.answered || s.failures > RETRIES {
                s.fail(message.to_owned(), &mut acts);
            }
            self.0.wake.notify_all();
        }
        self.run(acts);
    }

    pub fn read_at(&self, offset: u64, buf: &mut [u8], stop: &dyn Fn() -> bool) -> io::Result<usize> {
        let mut acts = Vec::new();
        let mut s = lock(&self.0.state);
        let interrupt = s.interrupt;
        let mut waiting = false;
        let result = loop {
            if s.closed {
                break Err(io::Error::other("the media source is closed"));
            }
            if s.interrupt != interrupt || stop() {
                break Err(stopped());
            }
            if let Some(failure) = &s.failure {
                break Err(io::Error::other(failure.clone()));
            }
            if buf.is_empty() || s.length.is_some_and(|length| offset >= length) {
                break Ok(0);
            }
            if let Some(n) = s.copy(offset, buf) {
                s.consumed(offset, n, &mut acts);
                break Ok(n);
            }
            s.want(offset, &mut acts);
            if !acts.is_empty() {
                drop(s);
                self.run(std::mem::take(&mut acts));
                s = lock(&self.0.state);
                continue;
            }
            if !waiting {
                waiting = true;
                s.waiting += 1;
            }
            s = self.0.wake.wait_timeout(s, POLL).map_or_else(|e| e.into_inner().0, |(s, _)| s);
        };
        if waiting {
            s.waiting -= 1;
        }
        drop(s);
        self.run(acts);
        result
    }

    pub fn len(&self, stop: &dyn Fn() -> bool) -> io::Result<u64> {
        self.wait_len(stop, false)
    }

    pub fn measure(&self, stop: &dyn Fn() -> bool) -> io::Result<u64> {
        lock(&self.0.state).measuring += 1;
        let measured = self.wait_len(stop, true);
        lock(&self.0.state).measuring -= 1;
        measured
    }

    fn wait_len(&self, stop: &dyn Fn() -> bool, to_the_end: bool) -> io::Result<u64> {
        let mut s = lock(&self.0.state);
        loop {
            if s.closed {
                return Err(io::Error::other("the media source is closed"));
            }
            if let Some(failure) = &s.failure {
                return Err(io::Error::other(failure.clone()));
            }
            if s.answered
                && let Some(length) = s.length
            {
                return Ok(length);
            }
            if s.answered && !to_the_end {
                return Err(io::Error::new(io::ErrorKind::Unsupported, "the server gives no length"));
            }
            if stop() {
                return Err(stopped());
            }
            let mut acts = Vec::new();
            if s.answered && s.connections.is_empty() {
                s.want(0, &mut acts);
            }
            if s.answered && s.kept <= s.limits.kept {
                for connection in s.connections.values_mut() {
                    if let Some(ack) = connection.held.take() {
                        acts.push(Act::Ack(ack));
                    }
                }
            }
            if !acts.is_empty() {
                drop(s);
                self.run(acts);
                s = lock(&self.0.state);
                continue;
            }
            s = self.0.wake.wait_timeout(s, POLL).map_or_else(|e| e.into_inner().0, |(s, _)| s);
        }
    }

    pub fn interrupt(&self) {
        lock(&self.0.state).interrupt += 1;
        self.0.wake.notify_all();
    }

    pub fn wake(&self) {
        self.0.wake.notify_all();
    }

    pub fn close(&self) {
        let mut acts = Vec::new();
        {
            let mut s = lock(&self.0.state);
            if s.closed {
                return;
            }
            s.closed = true;
            let open: Vec<u64> = s.connections.keys().copied().collect();
            for request in open {
                s.cancel(request, &mut acts);
            }
            s.pieces.clear();
            s.kept = 0;
            self.0.wake.notify_all();
        }
        self.run(acts);
    }

    pub fn failure(&self) -> Option<String> {
        lock(&self.0.state).failure.clone()
    }

    pub fn kept(&self) -> u64 {
        lock(&self.0.state).kept
    }

    pub fn peak(&self) -> u64 {
        lock(&self.0.state).peak
    }

    pub fn progress(&self) -> Progress {
        let s = lock(&self.0.state);
        Progress {
            received: s.received,
            length: s.length,
            ranges: s.ranges,
            fetching: s.connections.values().any(|c| c.held.is_none()),
            waiting: s.waiting > 0,
            failure: s.failure.clone(),
            spans: s.spans(),
        }
    }
}

#[cfg(test)]
mod tests;
