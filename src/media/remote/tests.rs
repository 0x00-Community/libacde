use std::collections::{HashSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{Limits, Opener, Remote};

const MIB: u64 = 1 << 20;
const CHUNK: usize = 64 << 10;

fn small() -> Limits {
    Limits { ahead: MIB, resume: 3 * MIB / 4, kept: 3 * MIB, near: MIB / 4 }
}

fn byte(i: u64) -> u8 {
    (i as u32).wrapping_mul(2_654_435_761).rotate_right(13) as u8
}

fn bytes(n: usize) -> Arc<Vec<u8>> {
    Arc::new((0..n as u64).map(byte).collect())
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Server {
    Ranges,
    NoRanges,
    NoLength,
    Endless,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Fault {
    EndAfter(u64),
    FailAfter(u64),
    Status(u16),
    Total(u64),
    Silent,
    Refused,
}

enum Call {
    Open(u64, u64),
    Cancel(u64),
}

struct Calls(Mutex<Sender<Call>>);

impl Opener for Calls {
    fn open(&self, request: u64, from: u64) {
        _ = self.0.lock().unwrap().send(Call::Open(request, from));
    }

    fn cancel(&self, request: u64) {
        _ = self.0.lock().unwrap().send(Call::Cancel(request));
    }
}

#[derive(Default)]
struct Log {
    opened: Mutex<Vec<(u64, u64)>>,
    cancelled: Mutex<HashSet<u64>>,
    dropped: Mutex<HashSet<u64>>,
    sent: AtomicU64,
}

struct Fake {
    remote: Remote,
    log: Arc<Log>,
}

impl Fake {
    fn start(data: Arc<Vec<u8>>, server: Server, faults: Vec<Option<Fault>>, limits: Limits) -> Fake {
        let (tx, rx) = channel();
        let remote = Remote::with_limits(Calls(Mutex::new(tx)), limits);
        let log = Arc::new(Log::default());
        let (serving, logged) = (remote.clone(), log.clone());
        std::thread::spawn(move || serve(rx, serving, data, server, faults.into(), logged));
        remote.start();
        Fake { remote, log }
    }

    fn read(&self, offset: u64, len: usize) -> std::io::Result<Vec<u8>> {
        let mut out = vec![0; len];
        let mut filled = 0;
        while filled < len {
            match self.remote.read_at(offset + filled as u64, &mut out[filled..], &|| false)? {
                0 => break,
                n => filled += n,
            }
        }
        out.truncate(filled);
        Ok(out)
    }

    fn opened(&self) -> Vec<(u64, u64)> {
        self.log.opened.lock().unwrap().clone()
    }

    fn sent(&self) -> u64 {
        self.log.sent.load(Ordering::Relaxed)
    }
}

fn serve(calls: Receiver<Call>, remote: Remote, data: Arc<Vec<u8>>, server: Server, mut faults: VecDeque<Option<Fault>>, log: Arc<Log>) {
    while let Ok(call) = calls.recv() {
        match call {
            Call::Cancel(request) => {
                log.cancelled.lock().unwrap().insert(request);
            }
            Call::Open(request, from) => {
                log.opened.lock().unwrap().push((request, from));
                let fault = faults.pop_front().flatten();
                let (remote, data, log) = (remote.clone(), data.clone(), log.clone());
                std::thread::spawn(move || answer(&remote, &data, server, fault, request, from, &log));
            }
        }
    }
}

fn answer(remote: &Remote, data: &[u8], server: Server, fault: Option<Fault>, request: u64, from: u64, log: &Log) {
    let len = data.len() as u64;
    let total = match fault {
        Some(Fault::Total(total)) => total,
        _ => len,
    };
    let (status, mut headers, start) = match (server, fault) {
        (_, Some(Fault::Silent)) => return,
        (_, Some(Fault::Refused)) => return remote.failed(request, "connection refused"),
        (_, Some(Fault::Status(status))) => (status, vec![], 0),
        (Server::Ranges, _) => (206, vec![("Content-Range".to_owned(), format!("bytes {from}-{}/{total}", len - 1))], from),
        (Server::NoRanges, _) => (200, vec![("Content-Length".to_owned(), total.to_string())], 0),
        (Server::NoLength | Server::Endless, _) => (200, vec![], 0),
    };
    headers.push(("Content-Type".to_owned(), "video/mp4".to_owned()));
    if remote.answer(request, status, &headers).is_err() {
        return;
    }
    let mut at = start;
    let mut brought = 0;
    while at < len || server == Server::Endless {
        match fault {
            Some(Fault::EndAfter(n)) if brought >= n => break,
            Some(Fault::FailAfter(n)) if brought >= n => return remote.failed(request, "connection reset"),
            _ => {}
        }
        let (n, piece) = if server == Server::Endless {
            (CHUNK, (0..CHUNK as u64).map(|i| byte(at + i)).collect::<Vec<u8>>())
        } else {
            let n = CHUNK.min((len - at) as usize);
            (n, data[at as usize..at as usize + n].to_vec())
        };
        let (taken, wait) = sync_channel(1);
        if !remote.chunk(request, &piece, Box::new(move || _ = taken.send(()))) {
            log.dropped.lock().unwrap().insert(request);
            return;
        }
        log.sent.fetch_add(n as u64, Ordering::Relaxed);
        if wait.recv().is_err() {
            log.dropped.lock().unwrap().insert(request);
            return;
        }
        at += n as u64;
        brought += n as u64;
    }
    remote.end(request);
}

#[test]
fn a_sequential_read_gets_every_byte_from_one_ranged_request() {
    let data = bytes(5 * MIB as usize + 123);
    let fake = Fake::start(data.clone(), Server::Ranges, vec![], small());
    let mut at = 0;
    while at < data.len() {
        let got = fake.read(at as u64, 100_000).unwrap();
        assert!(!got.is_empty());
        assert_eq!(&got[..], &data[at..at + got.len()]);
        at += got.len();
        assert!(fake.remote.kept() <= small().kept + MIB, "kept {}", fake.remote.kept());
    }
    assert_eq!(fake.read(data.len() as u64, 10).unwrap(), Vec::<u8>::new());
    assert_eq!(fake.opened(), vec![(0, 0)]);
    let progress = fake.remote.progress();
    assert_eq!((progress.length, progress.ranges), (Some(data.len() as u64), Some(true)));
}

#[test]
fn the_download_pauses_ahead_of_the_reader_and_a_far_read_asks_for_a_range() {
    let data = bytes(64 * MIB as usize);
    let fake = Fake::start(data.clone(), Server::Ranges, vec![], small());
    assert_eq!(fake.read(0, 1000).unwrap(), data[..1000]);
    std::thread::sleep(Duration::from_millis(200));
    assert!(fake.sent() <= small().ahead + 2 * CHUNK as u64, "the first answer ran {} bytes ahead", fake.sent());
    let end = data.len() as u64 - 300_000;
    assert_eq!(fake.read(end, 300_000).unwrap(), data[end as usize..]);
    let opened = fake.opened();
    assert_eq!(opened.len(), 2, "{opened:?}");
    assert_eq!(opened[1].1, end);
    assert!(fake.sent() < 3 * MIB, "reading the end took {} bytes", fake.sent());
}

#[test]
fn a_server_without_ranges_streams_on_and_starts_again_for_a_backward_read() {
    let data = bytes(12 * MIB as usize);
    let fake = Fake::start(data.clone(), Server::NoRanges, vec![], small());
    assert_eq!(fake.read(0, 1000).unwrap(), data[..1000]);
    let far = 10 * MIB;
    assert_eq!(fake.read(far, 5000).unwrap(), data[far as usize..far as usize + 5000]);
    assert_eq!(fake.opened(), vec![(0, 0)], "a forward read waits for the one stream");
    assert_eq!(fake.read(100, 5000).unwrap(), data[100..5100], "the start was dropped from memory, so it comes again");
    assert_eq!(fake.opened().iter().map(|(_, from)| *from).collect::<Vec<_>>(), vec![0, 0]);
    assert_eq!(fake.remote.progress().ranges, Some(false));
}

#[test]
fn an_answer_without_a_length_is_measured_to_its_end_when_it_fits() {
    let data = bytes(2 * MIB as usize + 7);
    let fake = Fake::start(data.clone(), Server::NoLength, vec![], small());
    let error = fake.remote.len(&|| false).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::Unsupported, "len does not wait for the end: {error}");
    assert_eq!(fake.remote.measure(&|| false).unwrap(), data.len() as u64);
    assert_eq!(fake.read(0, data.len() + 10).unwrap(), *data);
    assert_eq!(fake.opened(), vec![(0, 0)]);
}

#[test]
fn an_endless_answer_without_a_length_keeps_no_more_than_the_cap() {
    let limits = small();
    let idle = Fake::start(bytes(0), Server::Endless, vec![], limits);
    std::thread::sleep(Duration::from_millis(300));
    assert!(idle.remote.peak() <= limits.ahead + CHUNK as u64, "nobody reads, yet it kept {}", idle.remote.peak());
    assert!(idle.sent() <= limits.ahead + 2 * CHUNK as u64, "nobody reads, yet it sent {}", idle.sent());
    let reading = Fake::start(bytes(0), Server::Endless, vec![], limits);
    let mut at = 0;
    while at < 3 * limits.kept {
        let got = reading.read(at, 100_000).unwrap();
        assert!(got.iter().enumerate().all(|(i, b)| *b == byte(at + i as u64)));
        at += got.len() as u64;
    }
    assert!(reading.remote.peak() <= limits.kept + CHUNK as u64, "reading on, it kept {}", reading.remote.peak());
    let measured = Fake::start(bytes(0), Server::Endless, vec![], limits);
    let error = measured.remote.measure(&|| false).unwrap_err().to_string();
    assert!(error.contains("no length"), "{error}");
    assert!(measured.remote.peak() <= limits.kept + CHUNK as u64, "measuring, it kept {}", measured.remote.peak());
    assert!(measured.read(0, 10).is_err(), "a source that cannot be measured has failed");
}

#[test]
fn a_short_answer_or_a_reset_is_taken_up_again_where_it_stopped() {
    let data = bytes(4 * MIB as usize);
    for fault in [Fault::EndAfter(MIB / 2), Fault::FailAfter(MIB / 2)] {
        let fake = Fake::start(data.clone(), Server::Ranges, vec![Some(fault)], small());
        assert_eq!(fake.read(0, data.len()).unwrap(), *data, "{fault:?}");
        let opened = fake.opened();
        assert!(opened.len() == 2 && opened[1].1 >= MIB / 2 - CHUNK as u64, "{fault:?}: {opened:?}");
    }
}

#[test]
fn a_server_without_ranges_that_always_resets_before_the_wanted_byte_fails_in_the_end() {
    let data = bytes(4 * MIB as usize);
    let faults = vec![Some(Fault::FailAfter(MIB)); 12];
    let fake = Fake::start(data.clone(), Server::NoRanges, faults, small());
    assert_eq!(fake.read(0, 1000).unwrap(), data[..1000]);
    let started = Instant::now();
    let error = fake.read(2 * MIB, 1000).unwrap_err().to_string();
    assert!(error.contains("reset"), "{error}");
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    assert!(fake.opened().len() <= 6, "it gave up after a few tries from 0: {:?}", fake.opened());
}

#[test]
fn errors_before_any_answer_and_a_changed_length_fail_the_read() {
    let data = bytes(2 * MIB as usize);
    let failing = Fake::start(data.clone(), Server::Ranges, vec![Some(Fault::Refused)], small());
    assert!(failing.read(0, 10).unwrap_err().to_string().contains("refused"));
    let missing = Fake::start(data.clone(), Server::Ranges, vec![Some(Fault::Status(404))], small());
    let error = missing.read(0, 10).unwrap_err().to_string();
    assert!(error.contains("404"), "{error}");
    let changed = Fake::start(data.clone(), Server::Ranges, vec![None, Some(Fault::Total(3 * MIB))], small());
    assert_eq!(changed.read(0, 10).unwrap(), data[..10]);
    let error = changed.read(data.len() as u64 - 10, 10).unwrap_err().to_string();
    assert!(error.contains("changed"), "{error}");
}

#[test]
fn an_interrupt_or_a_close_ends_a_read_that_waits_for_the_network() {
    let data = bytes(MIB as usize);
    for close in [false, true] {
        let fake = Fake::start(data.clone(), Server::Ranges, vec![Some(Fault::Silent)], small());
        let remote = fake.remote.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            if close { remote.close() } else { remote.interrupt() }
        });
        let started = Instant::now();
        assert!(fake.read(0, 10).is_err());
        assert!(started.elapsed() < Duration::from_secs(2), "it waited {:?}", started.elapsed());
        if close {
            let deadline = Instant::now() + Duration::from_secs(2);
            while !fake.log.cancelled.lock().unwrap().contains(&0) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(fake.log.cancelled.lock().unwrap().contains(&0), "closing cancels the open request");
        }
    }
    let fake = Fake::start(data.clone(), Server::Ranges, vec![Some(Fault::Silent)], small());
    let started = Instant::now();
    let deadline = started + Duration::from_millis(100);
    assert!(fake.remote.read_at(0, &mut [0; 10], &|| Instant::now() > deadline).is_err());
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn two_readers_far_apart_each_get_their_own_request() {
    let data = bytes(32 * MIB as usize);
    let fake = Arc::new(Fake::start(data.clone(), Server::Ranges, vec![], small()));
    let readers: Vec<_> = [0, 20 * MIB]
        .into_iter()
        .map(|start| {
            let (fake, data) = (fake.clone(), data.clone());
            std::thread::spawn(move || {
                let mut at = start;
                while at < start + 4 * MIB {
                    let got = fake.read(at, 50_000).unwrap();
                    assert_eq!(got, data[at as usize..at as usize + got.len()]);
                    at += got.len() as u64;
                }
            })
        })
        .collect();
    for reader in readers {
        reader.join().unwrap();
    }
    let opened = fake.opened();
    assert!(opened.len() <= 4, "{opened:?}");
    assert!(fake.sent() < 14 * MIB, "sent {}", fake.sent());
}

#[test]
fn a_third_far_read_cancels_the_least_used_request_and_its_held_bytes() {
    let data = bytes(64 * MIB as usize);
    let fake = Fake::start(data.clone(), Server::Ranges, vec![], small());
    for at in [0, 20 * MIB, 40 * MIB] {
        assert_eq!(fake.read(at, 1000).unwrap(), data[at as usize..at as usize + 1000]);
        std::thread::sleep(Duration::from_millis(100));
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while !fake.log.dropped.lock().unwrap().contains(&0) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(fake.log.cancelled.lock().unwrap().contains(&0), "the first request was not cancelled");
    assert!(fake.log.dropped.lock().unwrap().contains(&0), "the first request's paused answer still waits");
    assert_eq!(fake.read(MIB / 2, 1000).unwrap(), data[MIB as usize / 2..MIB as usize / 2 + 1000]);
}

#[test]
fn content_ranges_parse_and_bad_ones_do_not() {
    assert_eq!(super::content_range("bytes 0-99/100"), Some((0, Some(100))));
    assert_eq!(super::content_range("bytes 5-9/*"), Some((5, None)));
    for bad in ["bytes 9-5/100", "bytes 0-99/50", "items 0-9/10", "bytes */100", "bytes 0-x/10"] {
        assert_eq!(super::content_range(bad), None, "{bad}");
    }
}
