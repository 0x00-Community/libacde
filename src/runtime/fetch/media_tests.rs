use std::io::{BufRead, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::super::{Dial, Event, Exchange, FetchClient, Space};
use super::*;
use crate::media::Ranged;
use crate::runtime::fetch::web::{Destination, Mode, Redirect};
use crate::runtime::fetch::{OPAQUE_MAX_BYTES, Share};

fn byte(at: u64) -> u8 {
    (at.wrapping_mul(2_654_435_761) >> 13) as u8
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Later {
    Same,
    Html,
    Json,
    OtherEtag,
    OtherTotal,
    Moved,
    Elsewhere,
    Stalls,
}

#[derive(Clone)]
struct Site {
    length: u64,
    ranges: bool,
    sized: bool,
    later: Later,
    mime: &'static str,
    content: Option<Arc<dyn Content>>,
}

trait Content: Send + Sync {
    fn len(&self) -> u64;
    fn fill(&self, at: u64, out: &mut [u8]);
}

struct Repeated {
    unit: Vec<u8>,
    times: u64,
}

impl Content for Repeated {
    fn len(&self) -> u64 {
        self.unit.len() as u64 * self.times
    }

    fn fill(&self, at: u64, out: &mut [u8]) {
        let unit = self.unit.len() as u64;
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = self.unit[((at + i as u64) % unit) as usize];
        }
    }
}

struct Padded {
    head: Vec<u8>,
    pad: u64,
    tail: Vec<u8>,
}

impl Content for Padded {
    fn len(&self) -> u64 {
        self.head.len() as u64 + self.pad + self.tail.len() as u64
    }

    fn fill(&self, at: u64, out: &mut [u8]) {
        let (head, pad) = (self.head.len() as u64, self.pad);
        for (i, slot) in out.iter_mut().enumerate() {
            let at = at + i as u64;
            *slot = if at < head {
                self.head[at as usize]
            } else if at < head + pad {
                0
            } else {
                self.tail[(at - head - pad) as usize]
            };
        }
    }
}

fn site(length: u64, ranges: bool, later: Later) -> Site {
    Site { length, ranges, sized: true, later, mime: "video/mp4", content: None }
}

struct Server {
    port: u16,
    client: FetchClient,
    ranges: Arc<Mutex<Vec<Option<String>>>>,
    written: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

fn head_lines(stream: &TcpStream) -> Option<Vec<String>> {
    let mut reader = std::io::BufReader::new(stream.try_clone().ok()?);
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end().to_owned();
        if line.is_empty() {
            return Some(lines);
        }
        lines.push(line);
    }
}

fn answer(mut stream: TcpStream, site: Site, ranges: &Mutex<Vec<Option<String>>>, written: &AtomicU64, stop: &AtomicBool) {
    let Some(lines) = head_lines(&stream) else { return };
    let range = lines.iter().find_map(|line| line.to_ascii_lowercase().strip_prefix("range: bytes=").map(|rest| rest.trim_end_matches('-').to_owned()));
    ranges.lock().expect("the log").push(range.clone());
    let asked = range.and_then(|from| from.parse::<u64>().ok()).filter(|_| site.ranges);
    let start = asked.unwrap_or(0);
    let later = start > 0;
    let mut head = String::new();
    let (mime, etag, total) = match site.later {
        Later::Html if later => ("text/html", "\"a\"", site.length),
        Later::Json if later => ("application/json", "\"a\"", site.length),
        Later::OtherEtag if later => ("video/mp4", "\"b\"", site.length),
        Later::OtherTotal if later => ("video/mp4", "\"a\"", site.length + 1),
        _ => (site.mime, "\"a\"", site.length),
    };
    if site.later == Later::Moved && later {
        head.push_str("HTTP/1.1 302 Found\r\nlocation: /elsewhere.mp4\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
        _ = stream.write_all(head.as_bytes());
        return;
    }
    let shown = if site.later == Later::Elsewhere && later { start + BLOCK as u64 } else { start };
    match asked {
        Some(_) => head.push_str(&format!("HTTP/1.1 206 Partial Content\r\ncontent-range: bytes {shown}-{}/{total}\r\n", site.length - 1)),
        None => head.push_str("HTTP/1.1 200 OK\r\n"),
    }
    head.push_str(&format!("content-type: {mime}\r\netag: {etag}\r\n"));
    if site.sized {
        head.push_str(&format!("content-length: {}\r\n", site.length - start));
    }
    head.push_str("connection: close\r\n\r\n");
    if stream.write_all(head.as_bytes()).is_err() {
        return;
    }
    if site.later == Later::Stalls && later {
        while !stop.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(20));
        }
        return;
    }
    let mut at = start;
    let mut chunk = vec![0; 64 << 10];
    while at < site.length && !stop.load(Ordering::Acquire) {
        let n = chunk.len().min((site.length - at) as usize);
        match &site.content {
            Some(content) => content.fill(at, &mut chunk[..n]),
            None => {
                for (i, slot) in chunk[..n].iter_mut().enumerate() {
                    *slot = byte(at + i as u64);
                }
            }
        }
        if stream.write_all(&chunk[..n]).is_err() {
            return;
        }
        written.fetch_add(n as u64, Ordering::AcqRel);
        at += n as u64;
    }
}

fn serve(site: Site) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let (ranges, written, stop) = (Arc::new(Mutex::new(Vec::new())), Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)));
    let (log, count, stopped) = (ranges.clone(), written.clone(), stop.clone());
    listener.set_nonblocking(true).expect("nonblocking");
    std::thread::spawn(move || {
        while !stopped.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(false).expect("blocking");
                    let (log, count, stopped) = (log.clone(), count.clone(), stopped.clone());
                    let site = site.clone();
                    std::thread::spawn(move || answer(stream, site, &log, &count, &stopped));
                }
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
    });
    let client = FetchClient::with_proxies(Arc::new(proxy::Fixed(vec![proxy::Hop::Direct])));
    Server { port, client, ranges, written, stop }
}

fn media_policy() -> Policy {
    Policy {
        origin: Some("http://acde.local".into()),
        mode: Mode::NoCors,
        destination: Destination::Media,
        credentials: true,
        redirect: Redirect::Follow,
        reach: Space::Local,
        tainted: false,
        unreachable: vec!["http://acde.local".into()],
        served: None,
        share: Share::default(),
        consumer: Some(7),
    }
}

fn fetched(server: &Server) -> Vec<Event> {
    fetched_with(server, media_policy())
}

fn fetched_with(server: &Server, policy: Policy) -> Vec<Event> {
    let url = format!("http://localhost:{}/clip.mp4", server.port);
    let exchange = Exchange::new(Dial::Web { policy, url }, "GET".into(), String::new(), Vec::new(), None).expect("a request");
    let (sender, events) = async_channel::bounded(8);
    server.client.exchange(exchange, sender);
    let mut all = Vec::new();
    loop {
        let receiver = events.clone();
        let next =
            crate::runtime::rt::block_on(crate::runtime::rt::local(move || async move { ntex::time::timeout(Duration::from_secs(20), receiver.recv()).await }));
        let Some(Ok(Ok(event))) = next.flatten() else { break };
        let last = matches!(event, Event::End | Event::Error(_));
        all.push(event);
        if last {
            break;
        }
    }
    all
}

fn opened(server: &Server) -> Reader {
    let events = fetched(server);
    assert!(matches!(&events[..], [Event::Response { status: 0, .. }, Event::SealedMedia(_), Event::End]), "{events:?}");
    let Some(Event::SealedMedia(media)) = events.into_iter().nth(1) else { panic!("a media resource") };
    assert_eq!(media.consumer(), Some(7), "bound to the element that asked");
    media.open().expect("room for its buffer")
}

fn read(reader: &Reader, at: u64, len: usize) -> std::io::Result<Vec<u8>> {
    let mut out = vec![0; len];
    let mut filled = 0;
    while filled < len {
        match reader.read_at(at + filled as u64, &mut out[filled..])? {
            0 => break,
            n => filled += n,
        }
    }
    out.truncate(filled);
    Ok(out)
}

fn expected(at: u64, len: usize) -> Vec<u8> {
    (0..len as u64).map(|i| byte(at + i)).collect()
}

const LARGE: u64 = OPAQUE_MAX_BYTES as u64 + (16 << 20) + 12_345;

#[test]
fn a_media_response_past_the_opaque_cap_is_read_by_range_with_a_bounded_buffer() {
    let server = serve(site(LARGE, true, Later::Same));
    let reader = opened(&server);
    assert_eq!(reader.size(), LARGE);
    for (at, len) in [(0, 4096), (LARGE - 5000, 5000), (LARGE / 2, 1 << 20), (LARGE / 2 + (1 << 20), 3 << 20), (12, 100_000), (LARGE - 1, 1)] {
        assert_eq!(read(&reader, at, len).expect("the bytes"), expected(at, len), "bytes {at}..+{len}");
        assert!(reader.buffered() <= CACHED_BLOCKS * BLOCK, "{} bytes buffered", reader.buffered());
    }
    assert_eq!(read(&reader, LARGE, 10).expect("past the end"), Vec::<u8>::new());
    let ranges = server.ranges.lock().expect("the log").clone();
    assert_eq!(ranges.first(), Some(&Some("0".to_owned())), "the first request asks from byte 0: {ranges:?}");
    assert!(ranges.iter().skip(1).all(|range| range.as_ref().and_then(|from| from.parse::<u64>().ok()).is_some_and(|from| from % BLOCK as u64 == 0)));
    assert!(reader.requests() <= 6, "{} requests: {ranges:?}", reader.requests());
    assert!(reader.feeds() <= FEEDS);
    drop(reader);
    std::thread::sleep(Duration::from_millis(200));
    let written = server.written.load(Ordering::Acquire);
    assert!(written < LARGE / 2, "the server sent {written} of {LARGE} bytes; the body is never read whole");
}

#[test]
fn a_media_response_read_from_its_start_is_read_from_the_first_answer_without_asking_again() {
    let length = 40 * BLOCK as u64 + 999;
    let server = serve(site(length, true, Later::Same));
    let reader = opened(&server);
    let mut at = 0;
    while at < length {
        let len = (300_000).min((length - at) as usize);
        assert_eq!(read(&reader, at, len).expect("the bytes"), expected(at, len), "bytes {at}..+{len}");
        at += len as u64;
    }
    let ranges = server.ranges.lock().expect("the log").clone();
    assert_eq!(ranges, [Some("0".to_owned())], "the answer that passed ORB carries on to the player");
    assert_eq!(reader.requests(), 0);
    assert!(reader.buffered() <= CACHED_BLOCKS * BLOCK);
}

#[test]
fn a_media_resource_dropped_unopened_lets_its_first_answer_go_and_its_charge() {
    let share = Share::new(Box::leak(Box::new(super::super::Pool::new(64 << 20))), 128 << 20, 32 << 20, super::super::Patience::default());
    let server = serve(site(LARGE, true, Later::Same));
    let events = fetched_with(&server, Policy { share: share.clone(), ..media_policy() });
    let Some(Event::SealedMedia(media)) = events.into_iter().nth(1) else { panic!("a media resource") };
    assert_eq!(share.held(), FEED_BOUND, "what the first answer may buffer before it is read is the page's");
    std::thread::sleep(Duration::from_millis(200));
    let parked = server.written.load(Ordering::Acquire);
    assert!(parked < 8 << 20, "an answer nobody reads waits: {parked} bytes sent");
    drop(media);
    let deadline = Instant::now() + Duration::from_secs(5);
    while share.held() != 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(share.held(), 0);
    std::thread::sleep(Duration::from_millis(300));
    let after = server.written.load(Ordering::Acquire);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(server.written.load(Ordering::Acquire), after, "the connection is let go");
}

#[test]
fn opening_a_media_resource_moves_the_charge_of_its_first_answer_to_the_reader() {
    let share = Share::new(Box::leak(Box::new(super::super::Pool::new(64 << 20))), 128 << 20, 32 << 20, super::super::Patience::default());
    let server = serve(site(LARGE, true, Later::Same));
    let events = fetched_with(&server, Policy { share: share.clone(), ..media_policy() });
    let Some(Event::SealedMedia(media)) = events.into_iter().nth(1) else { panic!("a media resource") };
    let reader = media.open().expect("room for its buffer");
    assert_eq!(share.held(), charge(LARGE), "charged once, by the reader");
    assert_eq!(read(&reader, 0, 1000).expect("the first bytes"), expected(0, 1000));
    assert_eq!(server.ranges.lock().expect("the log").len(), 1);
    drop(reader);
    assert_eq!(share.held(), 0);
}

#[test]
fn two_cursors_reading_by_turns_keep_their_own_requests() {
    let length = 64 * BLOCK as u64;
    let server = serve(site(length, true, Later::Same));
    let reader = opened(&server);
    let (mut a, mut b) = (0u64, length / 2);
    for _ in 0..40 {
        assert_eq!(read(&reader, a, 50_000).expect("the first cursor"), expected(a, 50_000));
        assert_eq!(read(&reader, b, 50_000).expect("the second cursor"), expected(b, 50_000));
        (a, b) = (a + 50_000, b + 50_000);
    }
    assert!(reader.requests() <= 3, "{} requests for two cursors: {:?}", reader.requests(), server.ranges.lock().expect("the log"));
    assert!(reader.buffered() <= CACHED_BLOCKS * BLOCK);
}

#[test]
fn a_page_with_many_short_videos_is_charged_for_what_each_can_buffer() {
    let share = Share::new(Box::leak(Box::new(super::super::Pool::new(64 << 20))), 128 << 20, 32 << 20, super::super::Patience::default());
    let server = serve(site(300_000, true, Later::Same));
    let url = format!("http://localhost:{}/clip.mp4", server.port);
    let readers: Vec<Reader> = (0..40)
        .map(|_| {
            let pin = Pin::of(200, &[("content-length".into(), "300000".into())], Some("video/mp4")).expect("a length");
            let policy = Policy { share: share.clone(), ..media_policy() };
            let proxies: proxy::Shared = Arc::new(proxy::Fixed(vec![proxy::Hop::Direct]));
            MediaResource::new(url::Url::parse(&url).expect("a URL"), &[], &policy, &proxies, pin, false).open().expect("room for one more short video")
        })
        .collect();
    assert_eq!(share.held(), 40 * 2 * BLOCK, "each charged its 300 KB rounded to blocks");
    assert_eq!(charge(u64::MAX), (CACHED_BLOCKS + FEEDS * (IN_FLIGHT + 1)) * BLOCK, "a long one no more than its bound");
    drop(readers);
    assert_eq!(share.held(), 0);
}

#[test]
fn a_server_without_ranges_is_read_from_its_start_again() {
    let length = 3 * BLOCK as u64 * READ_THROUGH + 777;
    let server = serve(site(length, false, Later::Same));
    let reader = opened(&server);
    for (at, len) in [(length / 2, 70_000), (100, 1000), (length - 10, 10), (0, 12)] {
        assert_eq!(read(&reader, at, len).expect("the bytes"), expected(at, len), "bytes {at}..+{len}");
        assert!(reader.buffered() <= CACHED_BLOCKS * BLOCK);
    }
}

#[test]
fn a_later_range_must_be_the_same_media_resource() {
    let length = 4 * BLOCK as u64 * READ_THROUGH;
    for later in [Later::Html, Later::Json, Later::OtherEtag, Later::OtherTotal, Later::Moved, Later::Elsewhere] {
        let server = serve(site(length, true, later));
        let reader = opened(&server);
        assert_eq!(read(&reader, 0, 1000).expect("the first bytes"), expected(0, 1000));
        assert!(read(&reader, length - 100, 100).is_err(), "a later range that differs is refused");
        assert_eq!(read(&reader, 5, 10).expect("the first bytes again"), expected(5, 10));
    }
}

#[test]
fn closing_the_reader_ends_a_read_that_waits_on_a_stalled_server() {
    let length = 4 * BLOCK as u64 * READ_THROUGH;
    let server = serve(site(length, true, Later::Stalls));
    let reader = Arc::new(opened(&server));
    let started = Instant::now();
    let reads: Vec<_> = [length - 100, length / 2]
        .into_iter()
        .map(|at| {
            let waiting = reader.clone();
            std::thread::spawn(move || read(&waiting, at, 100))
        })
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    reader.close();
    for read in reads {
        let outcome = read.join().expect("the reader");
        assert!(outcome.is_err(), "{outcome:?}");
    }
    assert!(read(&reader, 0, 10).is_err(), "and every read after it");
    let source = crate::media::Source::Ranged(reader.clone());
    let retried = std::thread::spawn(move || source.fill_at(0, &mut [0; 10]).map_err(|e| e.kind()));
    let deadline = Instant::now() + Duration::from_secs(2);
    while !retried.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(retried.is_finished(), "a closed source is not retried forever by the player's reads");
    assert!(retried.join().expect("the reader").is_err());
    assert!(started.elapsed() < Duration::from_secs(5), "ended by the close, not by the server's silence");
}

#[test]
fn an_opaque_media_response_of_unknown_length_is_held_whole_under_the_cap() {
    let server = serve(Site { sized: false, ..site(300_000, false, Later::Same) });
    let events = fetched(&server);
    let [Event::Response { status: 0, .. }, Event::Sealed { body, destination: Destination::Media, .. }, Event::End] = &events[..] else {
        panic!("{events:?}")
    };
    assert_eq!(body, &expected(0, 300_000));
}

#[test]
fn a_whole_or_partial_first_answer_pins_the_media_resource() {
    let headers = |list: &[(&str, &str)]| list.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect::<Vec<_>>();
    let partial = headers(&[("content-range", "bytes 0-99/5000"), ("etag", "\"a\"")]);
    let pin = Pin::of(206, &partial, Some("video/mp4")).expect("a total");
    assert_eq!(pin.length, 5000);
    assert_eq!(Pin::of(200, &headers(&[("content-length", "42")]), None).map(|pin| pin.length), Some(42));
    assert_eq!(Pin::of(206, &headers(&[("content-range", "bytes 0-99/*")]), None), None, "no total");
    assert_eq!(Pin::of(206, &headers(&[("content-range", "bytes 10-99/5000")]), None), None, "not from the start");
    assert_eq!(Pin::of(200, &headers(&[]), None), None, "no length");
    assert_eq!(Pin::of(200, &headers(&[("content-length", "42"), ("content-encoding", "gzip")]), None), None, "encoded");
    let later = |status: u16, list: &[(&str, &str)], asked: u64| pin.later(status, &headers(list), asked);
    assert_eq!(later(206, &[("content-range", "bytes 4096-4999/5000"), ("content-type", "video/mp4"), ("etag", "\"a\"")], 4096), Ok(4096));
    assert_eq!(later(200, &[("content-length", "5000")], 4096), Ok(0), "a server that ignores the range starts again");
    assert!(later(206, &[("content-range", "bytes 0-4999/5000")], 4096).is_err(), "another start");
    assert!(later(206, &[("content-range", "bytes 4096-4999/6000")], 4096).is_err(), "another total");
    assert!(later(206, &[("content-range", "bytes 4096-4999/5000"), ("etag", "\"b\"")], 4096).is_err(), "another version");
    assert!(later(206, &[("content-range", "bytes 4096-4999/5000"), ("content-type", "text/html")], 4096).is_err());
    assert!(later(206, &[("content-range", "bytes 4096-4999/5000"), ("content-type", "application/json")], 4096).is_err());
    assert!(later(206, &[("content-range", "bytes 4096-4999/5000"), ("content-type", "image/png")], 4096).is_err(), "another MIME type");
    assert!(later(302, &[("location", "/b")], 4096).is_err());
    assert!(later(416, &[], 4096).is_err());
}

fn boxes(bytes: &[u8]) -> Vec<(String, usize, usize)> {
    let mut found = Vec::new();
    let mut at = 0;
    while at + 8 <= bytes.len() {
        let size = u32::from_be_bytes(bytes[at..at + 4].try_into().expect("four bytes")) as usize;
        found.push((String::from_utf8_lossy(&bytes[at + 4..at + 8]).into_owned(), at, size));
        at += size.max(8);
    }
    found
}

fn moved(clip: &[u8], pad: u64) -> Padded {
    let layout = boxes(clip);
    let (_, mdat, _) = layout.iter().find(|(kind, ..)| kind == "mdat").cloned().expect("an mdat box");
    let (_, moov, moov_size) = layout.iter().find(|(kind, ..)| kind == "moov").cloned().expect("a moov box");
    assert!(moov < mdat, "the fixture keeps its moov before its mdat");
    let mut head = clip[..mdat].to_vec();
    let shift = 8 + pad;
    let stbl = &mut head[moov..moov + moov_size];
    let mut patched = 0;
    for at in 0..stbl.len().saturating_sub(16) {
        if &stbl[at..at + 4] != b"stco" {
            continue;
        }
        let count = u32::from_be_bytes(stbl[at + 8..at + 12].try_into().expect("four bytes")) as usize;
        for entry in 0..count {
            let field = at + 12 + entry * 4;
            let offset = u64::from(u32::from_be_bytes(stbl[field..field + 4].try_into().expect("four bytes"))) + shift;
            stbl[field..field + 4].copy_from_slice(&u32::try_from(offset).expect("a 32-bit offset").to_be_bytes());
        }
        patched += 1;
    }
    assert!(patched > 0, "the fixture has chunk offsets to move");
    let free = u32::try_from(shift).expect("a 32-bit box");
    head.extend_from_slice(&free.to_be_bytes());
    head.extend_from_slice(b"free");
    Padded { head, pad, tail: clip[mdat..].to_vec() }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_video_whose_frames_lie_past_the_opaque_cap_plays_and_seeks_from_a_bounded_buffer() {
    let clip = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/media/clip.mp4")).expect("the fixture");
    let padded = moved(&clip, OPAQUE_MAX_BYTES as u64 + (8 << 20));
    let length = padded.len();
    let server = serve(Site { content: Some(Arc::new(padded)), ..site(length, true, Later::Same) });
    let reader = Arc::new(opened(&server));
    assert_eq!(reader.size(), length);
    let player = crate::media::Player::open(crate::media::Source::Ranged(reader.clone())).expect("the video opens");
    assert!(player.info().video && player.info().audio, "{:?}", player.info());
    let first = player.first_frame(Duration::from_secs(10)).expect("a first frame");
    assert_eq!((first.width, first.height), (64, 48));
    let mut sound = vec![0.0f32; 4096];
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut heard = 0;
    while heard < 4096 && Instant::now() < deadline {
        heard += player.take_audio(&mut sound);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(heard >= 4096, "it plays: {heard} samples");
    player.seek(0.5);
    let after = player.first_frame(Duration::from_secs(10)).expect("a frame after the seek");
    assert!(after.time >= 0.4, "the seek lands near 0.5 s, not at {}", after.time);
    assert!(player.error().is_none(), "{:?}", player.error());
    assert!(reader.buffered() <= CACHED_BLOCKS * BLOCK, "{} bytes buffered", reader.buffered());
    drop(player);
    std::thread::sleep(Duration::from_millis(200));
    let written = server.written.load(Ordering::Acquire);
    assert!(written < OPAQUE_MAX_BYTES as u64, "the server sent {written} of {length} bytes; the padding is never read whole");
}

#[test]
fn a_seek_ends_a_read_that_waits_on_a_stalled_server_and_the_reader_carries_on() {
    let length = 4 * BLOCK as u64 * READ_THROUGH;
    let server = serve(site(length, true, Later::Stalls));
    let reader = Arc::new(opened(&server));
    assert_eq!(read(&reader, 0, 1000).expect("the first bytes"), expected(0, 1000));
    let waiting = reader.clone();
    let stalled = std::thread::spawn(move || read(&waiting, length - 100, 100));
    std::thread::sleep(Duration::from_millis(300));
    assert!(!stalled.is_finished(), "the later range stalls");
    let started = Instant::now();
    reader.interrupt();
    let outcome = stalled.join().expect("the reader");
    assert!(outcome.is_err_and(|e| e.kind() != std::io::ErrorKind::Interrupted), "it gives way, and is not retried as an interrupted read");
    assert!(started.elapsed() < Duration::from_secs(1));
    assert_eq!(read(&reader, 2000, 1000).expect("reads after it"), expected(2000, 1000));
}

fn tone_crossings(samples: &[f32]) -> f64 {
    let (mut low, mut ups) = (false, 0);
    for frame in samples.as_chunks::<2>().0 {
        if frame[0] < -0.02 {
            low = true;
        } else if frame[0] > 0.02 && low {
            low = false;
            ups += 1;
        }
    }
    ups as f64 * f64::from(crate::media::RATE) / (samples.len() / 2) as f64
}

fn heard(player: &crate::media::Player, seconds: f64) -> Vec<f32> {
    let wanted = (seconds * f64::from(crate::media::RATE)) as usize * 2;
    let mut out = vec![0.0f32; wanted];
    let mut filled = 0;
    let deadline = Instant::now() + Duration::from_secs(20);
    while filled < wanted && Instant::now() < deadline {
        let n = player.take_audio(&mut out[filled..]);
        filled += n;
        if n == 0 {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    assert_eq!(filled, wanted, "{:?}", player.error());
    out
}

#[test]
fn a_long_sound_past_the_opaque_cap_plays_and_seeks_without_being_read_whole() {
    let unit = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/media/tone441-noxing.mp3")).expect("the fixture");
    let times = (OPAQUE_MAX_BYTES as u64 + (8 << 20)) / unit.len() as u64 + 1;
    let tone = Repeated { unit, times };
    let length = tone.len();
    let server = serve(Site { mime: "audio/mpeg", content: Some(Arc::new(tone)), ..site(length, true, Later::Same) });
    let reader = Arc::new(opened(&server));
    let (player, format) = crate::media::Player::sound(crate::media::Source::Ranged(reader.clone())).expect("the sound opens");
    assert_eq!((format.rate, format.channels), (44100.0, 2));
    let duration = player.info().duration;
    let each = 1.0449;
    assert!((duration / (times as f64 * each) - 1.0).abs() < 0.02, "{duration} s for {times} seconds of tone");
    assert!(player.first_audio(Duration::from_secs(10)));
    let start = heard(&player, 2.0);
    assert!((tone_crossings(&start) - 441.0).abs() < 30.0, "{} Hz", tone_crossings(&start));
    let far = duration - 20.0;
    player.seek(far);
    let late = heard(&player, 2.0);
    assert!((tone_crossings(&late) - 441.0).abs() < 30.0, "{} Hz after the seek", tone_crossings(&late));
    assert!((player.audio_time() - (far + 2.0)).abs() < 0.5, "at {} after seeking to {far}", player.audio_time());
    assert!(reader.buffered() <= CACHED_BLOCKS * BLOCK, "{} bytes buffered", reader.buffered());
    let ranges = server.ranges.lock().expect("the log").clone();
    assert!(ranges.len() <= 3, "{ranges:?}");
    std::thread::sleep(Duration::from_millis(300));
    let written = server.written.load(Ordering::Acquire);
    assert!(written < 24 << 20, "the server sent {written} of {length} bytes; the sound is never read whole");
    for k in 1..=12 {
        let to = duration * f64::from(k) / 13.0;
        player.seek(to);
        let part = heard(&player, 0.3);
        assert!(player.error().is_none(), "seek {k} to {to}: {:?}", player.error());
        assert!(part.iter().any(|v| v.abs() > 0.05), "seek {k} to {to} is heard");
    }
    assert!(reader.buffered() <= CACHED_BLOCKS * BLOCK, "{} bytes buffered", reader.buffered());
}
