#![cfg(unix)]

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::FileExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use acde::media::Player;
use acde::media::remote::{Limits, Opener, Remote};
use acde::runtime::{Deliver, Dial, FetchClient, FetchEvent};

#[derive(Clone, Copy, PartialEq)]
enum Ranges {
    Yes,
    No,
    NoLength,
}

struct Server {
    file: std::fs::File,
    len: u64,
    ranges: Ranges,
    stall_after: Option<u64>,
    pace: Option<Duration>,
    sent: AtomicU64,
    asked: Mutex<Vec<Option<u64>>>,
    closed: AtomicU64,
    dir: PathBuf,
    socket: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(format!("{}/tests/fixtures/media/{name}", env!("CARGO_MANIFEST_DIR")))
}

impl Server {
    fn start(path: &std::path::Path, ranges: Ranges, stall_after: Option<u64>) -> Arc<Server> {
        Server::serve(path, ranges, stall_after, Some(Duration::from_millis(5)))
    }

    fn serve(path: &std::path::Path, ranges: Ranges, stall_after: Option<u64>, pace: Option<Duration>) -> Arc<Server> {
        let dir = std::path::Path::new("/tmp").join(format!("acde-ms-{}", &uuid_like()));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("3000.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let file = std::fs::File::open(path).unwrap();
        let len = file.metadata().unwrap().len();
        let server = Arc::new(Server {
            file,
            len,
            ranges,
            stall_after,
            pace,
            sent: AtomicU64::new(0),
            asked: Mutex::default(),
            closed: AtomicU64::new(0),
            dir,
            socket: socket.to_string_lossy().into_owned(),
        });
        let weak = Arc::downgrade(&server);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let (Ok(stream), Some(server)) = (stream, weak.upgrade()) else { return };
                std::thread::spawn(move || server.answer(stream));
            }
        });
        server
    }

    fn answer(&self, stream: UnixStream) {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut range = None;
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 2 {
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("range:") {
                range = value.trim().strip_prefix("bytes=").and_then(|r| r.split('-').next()).and_then(|n| n.parse::<u64>().ok());
            }
            line.clear();
        }
        let first = self.asked.lock().unwrap().is_empty();
        self.asked.lock().unwrap().push(range);
        let mut stream = stream;
        let (from, head) = match (self.ranges, range) {
            (Ranges::Yes, Some(from)) if from < self.len => (
                from,
                format!(
                    "HTTP/1.1 206 Partial Content\r\ncontent-type: video/mp4\r\naccept-ranges: bytes\r\ncontent-range: bytes {from}-{}/{}\r\ncontent-length: {}\r\n\r\n",
                    self.len - 1,
                    self.len,
                    self.len - from
                ),
            ),
            (Ranges::NoLength, _) => (0, "HTTP/1.1 200 OK\r\ncontent-type: video/mp4\r\nconnection: close\r\n\r\n".to_owned()),
            _ => (0, format!("HTTP/1.1 200 OK\r\ncontent-type: video/mp4\r\ncontent-length: {}\r\n\r\n", self.len)),
        };
        if stream.write_all(head.as_bytes()).is_err() {
            return;
        }
        let stall = self.stall_after.map(|n| if first { n } else { 0 });
        let mut at = from;
        let mut piece = vec![0; if self.pace.is_some() { 1024 } else { 64 << 10 }];
        while at < self.len {
            if stall.is_some_and(|n| at - from >= n) {
                while reader.read_line(&mut line).unwrap_or(0) > 0 {}
                break;
            }
            let n = (self.len - at).min(piece.len() as u64) as usize;
            let n = self.file.read_at(&mut piece[..n], at).unwrap();
            if stream.write_all(&piece[..n]).is_err() {
                break;
            }
            self.sent.fetch_add(n as u64, Ordering::Relaxed);
            at += n as u64;
            if let Some(pace) = self.pace {
                std::thread::sleep(pace);
            }
        }
        self.closed.fetch_add(1, Ordering::Relaxed);
    }

    fn requests(&self) -> Vec<Option<u64>> {
        self.asked.lock().unwrap().clone()
    }
}

fn uuid_like() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!("{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

struct Fetching {
    client: FetchClient,
    socket: String,
    remote: OnceLock<Remote>,
    open: Mutex<HashMap<u64, u32>>,
}

struct Native(Arc<Fetching>);

impl Opener for Native {
    fn open(&self, request: u64, from: u64) {
        let fetching = self.0.clone();
        let remote = fetching.remote.get().expect("started after it is set").clone();
        let deliver: Deliver = Arc::new(move |event, taken| match event {
            FetchEvent::Head { status, headers, .. } => remote.answer(request, status, &headers).is_ok() && taken.send(()).is_ok(),
            FetchEvent::Chunk(data) => remote.chunk(request, &data, Box::new(move || _ = taken.send(()))),
            FetchEvent::End => {
                remote.end(request);
                taken.send(()).is_ok()
            }
            FetchEvent::Error(message) => {
                remote.failed(request, &message);
                taken.send(()).is_ok()
            }
            _ => false,
        });
        let headers = vec![vec!["host".into(), "localhost".into()], vec!["range".into(), format!("bytes={from}-")]];
        let id = fetching.client.request(Dial::Socket(fetching.socket.clone()), "GET".into(), "/video.mp4".into(), headers, None, deliver);
        match id {
            Ok(id) => _ = fetching.open.lock().unwrap().insert(request, id),
            Err(message) => fetching.remote.get().unwrap().failed(request, &message),
        }
    }

    fn cancel(&self, request: u64) {
        if let Some(id) = self.0.open.lock().unwrap().remove(&request) {
            self.0.client.abort(id);
        }
    }
}

fn remote(server: &Server, limits: Limits) -> Remote {
    let fetching = Arc::new(Fetching { client: FetchClient::default(), socket: server.socket.clone(), remote: OnceLock::new(), open: Mutex::default() });
    let remote = Remote::with_limits(Native(fetching.clone()), limits);
    _ = fetching.remote.set(remote.clone());
    remote.start();
    remote
}

fn tiny() -> Limits {
    Limits { ahead: 2048, resume: 1024, kept: 4096, near: 512 }
}

fn centre(frame: &acde::media::Frame) -> [u8; 3] {
    let at = ((frame.height / 2 * frame.width + frame.width / 2) * 4) as usize;
    [frame.rgba[at], frame.rgba[at + 1], frame.rgba[at + 2]]
}

fn near(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 16)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_ranged_backend_plays_and_seeks_with_little_kept() {
    for name in ["clip.mp4", "clip-moov-end.mp4"] {
        let server = Server::start(&fixture(name), Ranges::Yes, None);
        let player = Player::open(remote(&server, tiny())).unwrap();
        let info = player.info().clone();
        assert!(info.video && info.audio, "{name}");
        assert!((info.duration - 1.0).abs() < 0.1, "{name}: duration {}", info.duration);
        let frame = player.first_frame(Duration::from_secs(10)).expect("a first frame");
        assert!(near(centre(&frame), [0x33, 0x66, 0xcc]), "{name}: colour {:?}", centre(&frame));
        player.seek(0.5);
        let frame = player.first_frame(Duration::from_secs(10)).expect("a frame after seeking");
        assert!((0.35..=0.65).contains(&frame.time), "{name}: frame at {}", frame.time);
        assert!(player.remote().expect("a remote source").kept() <= tiny().kept + (1 << 20), "{name}");
        assert!(player.error().is_none(), "{name}: {:?}", player.error());
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_backend_without_ranges_still_plays_and_seeks() {
    let server = Server::start(&fixture("clip-moov-end.mp4"), Ranges::No, None);
    let player = Player::open(remote(&server, tiny())).unwrap();
    assert!((player.info().duration - 1.0).abs() < 0.1);
    player.first_frame(Duration::from_secs(10)).expect("a first frame");
    player.seek(0.5);
    let frame = player.first_frame(Duration::from_secs(10)).expect("a frame after seeking");
    assert!((0.35..=0.65).contains(&frame.time), "frame at {}", frame.time);
    assert_eq!(player.remote().unwrap().progress().ranges, Some(false));
}

fn read(remote: &Remote, offset: u64, len: usize) -> Vec<u8> {
    let mut out = vec![0; len];
    let mut filled = 0;
    while filled < len {
        match remote.read_at(offset + filled as u64, &mut out[filled..], &|| false).unwrap() {
            0 => break,
            n => filled += n,
        }
    }
    out.truncate(filled);
    out
}

#[test]
fn a_far_read_over_the_backend_socket_asks_for_a_range_or_starts_again() {
    let path = fixture("clip-moov-end.mp4");
    let bytes = std::fs::read(&path).unwrap();
    let end = bytes.len() as u64 - 200;
    let server = Server::start(&path, Ranges::Yes, None);
    let source = remote(&server, tiny());
    assert_eq!(read(&source, 0, 100), bytes[..100]);
    assert_eq!(read(&source, end, 200), bytes[end as usize..]);
    assert_eq!(server.requests(), vec![Some(0), Some(end)]);
    assert_eq!(source.len(&|| false).unwrap(), bytes.len() as u64);
    let server = Server::start(&path, Ranges::No, None);
    let source = remote(&server, tiny());
    assert_eq!(read(&source, 0, 100), bytes[..100]);
    assert_eq!(read(&source, end, 200), bytes[end as usize..]);
    assert_eq!(server.requests(), vec![Some(0)], "without ranges a later byte waits for the one answer");
    assert_eq!(read(&source, 10, 100), bytes[10..110]);
    assert_eq!(server.requests(), vec![Some(0), Some(0)], "an earlier byte no longer kept comes from the start again");
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_seek_while_reads_wait_for_the_network_still_lands_on_its_frame() {
    let server = Server::serve(&fixture("clip.mp4"), Ranges::Yes, None, Some(Duration::from_millis(120)));
    let player = Player::open(remote(&server, tiny())).unwrap();
    player.seek(0.5);
    std::thread::sleep(Duration::from_millis(60));
    player.seek(0.8);
    let frame = player.first_frame(Duration::from_secs(30)).expect("a frame after the second seek");
    assert!((0.65..=0.95).contains(&frame.time), "frame at {}", frame.time);
    assert!(player.error().is_none(), "{:?}", player.error());
    assert!(near(centre(&frame), [0x33, 0x66, 0xcc]), "colour {:?}", centre(&frame));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_backend_without_a_length_plays() {
    let server = Server::serve(&fixture("clip.mp4"), Ranges::NoLength, None, Some(Duration::from_millis(1)));
    let player = Player::open(remote(&server, Limits::default())).unwrap();
    let frame = player.first_frame(Duration::from_secs(10)).expect("a first frame");
    assert!(near(centre(&frame), [0x33, 0x66, 0xcc]), "colour {:?}", centre(&frame));
    assert!(player.error().is_none(), "{:?}", player.error());
    assert_eq!(player.remote().unwrap().progress().ranges, Some(false));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn a_stalled_backend_lets_a_seek_and_the_player_go() {
    let first = if cfg!(target_os = "linux") { u64::MAX } else { 6000 };
    let server = Server::start(&fixture("clip.mp4"), Ranges::Yes, Some(first));
    let limits = Limits { ahead: 1024, resume: 512, kept: 2048, near: 256 };
    let player = Player::open(remote(&server, limits)).unwrap();
    let started = Instant::now();
    player.seek(0.95);
    let frame = player.first_frame(Duration::from_millis(500));
    if cfg!(target_os = "macos") {
        assert!(frame.is_none(), "the data at the end never comes");
    }
    let source = player.remote().unwrap().clone();
    drop(player);
    let deadline = Instant::now() + Duration::from_secs(3);
    while !(source.progress().failure.is_some() || source.progress().spans.is_empty()) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let open = server.requests().len() as u64;
    while server.closed.load(Ordering::Relaxed) < open && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(server.closed.load(Ordering::Relaxed), open, "every stalled request ends once the player is gone");
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
}

fn mean(frame: &acde::media::Frame) -> [u32; 3] {
    let (w, h) = (frame.width as usize, frame.height as usize);
    let mut sum = [0u32; 3];
    for y in h / 2 - 32..h / 2 + 32 {
        for x in w / 2 - 32..w / 2 + 32 {
            let at = (y * w + x) * 4;
            for c in 0..3 {
                sum[c] += u32::from(frame.rgba[at + c]);
            }
        }
    }
    sum.map(|v| v / 4096)
}

fn rss_note() -> String {
    std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default()
}

#[test]
#[ignore = "a measurement: ACDE_MEDIA_BIG=<file> ACDE_MEDIA_MODE=stream|whole, run under /usr/bin/time -l"]
fn big() {
    let path = PathBuf::from(std::env::var("ACDE_MEDIA_BIG").expect("ACDE_MEDIA_BIG"));
    let whole = std::env::var("ACDE_MEDIA_MODE").is_ok_and(|m| m == "whole");
    let server = Server::serve(&path, Ranges::Yes, None, None);
    let started = Instant::now();
    let player = if whole {
        let (tx, rx) = std::sync::mpsc::channel();
        let deliver: Deliver = Arc::new(move |event, taken| {
            _ = tx.send(event);
            taken.send(()).is_ok()
        });
        let client = FetchClient::default();
        client.request(Dial::Socket(server.socket.clone()), "GET".into(), "/video.mp4".into(), vec![], None, deliver).unwrap();
        let mut body = Vec::new();
        for event in rx {
            match event {
                FetchEvent::Chunk(data) => body.extend_from_slice(&data),
                FetchEvent::End => break,
                FetchEvent::Error(e) => panic!("{e}"),
                _ => {}
            }
        }
        let bytes: Arc<[u8]> = Arc::from(&body[..]);
        let player = Player::open(bytes).unwrap();
        drop(body);
        player
    } else {
        Player::open(remote(&server, Limits::default())).unwrap()
    };
    let frame = player.first_frame(Duration::from_secs(600)).expect("a first frame");
    let first = started.elapsed();
    let rss_first = rss_note();
    let duration = player.info().duration;
    let target = duration - 60.0;
    let before = server.sent.load(Ordering::Relaxed);
    let seeking = Instant::now();
    player.seek(target);
    let landed = player.first_frame(Duration::from_secs(60)).expect("a frame after seeking");
    let seek = seeking.elapsed();
    let seek_bytes_at_frame = server.sent.load(Ordering::Relaxed) - before;
    std::thread::sleep(Duration::from_millis(500));
    let seek_bytes = server.sent.load(Ordering::Relaxed) - before;
    println!(
        "media-big mode={} file_bytes={} first_frame_ms={} first_time={:.3} rss_after_first_kb={} seek_target={:.1} seek_ms={} landed={:.3} landed_rgb={:?} seek_bytes_at_frame={} seek_bytes_500ms={} total_sent={} kept={}",
        if whole { "whole" } else { "stream" },
        server.len,
        first.as_millis(),
        frame.time,
        rss_first,
        target,
        seek.as_millis(),
        landed.time,
        mean(&landed),
        seek_bytes_at_frame,
        seek_bytes,
        server.sent.load(Ordering::Relaxed),
        player.remote().map_or(0, Remote::kept),
    );
}
