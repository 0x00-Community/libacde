use std::io::{BufRead, Write};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::*;

const PNG: [u8; 8] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
const KIB: usize = 1 << 10;

fn pool(most: usize) -> &'static Pool {
    Box::leak(Box::new(Pool::new(most)))
}

fn patient() -> Patience {
    Patience { idle: Duration::from_secs(30), whole: Duration::from_secs(30), ..Patience::default() }
}

struct Stalling {
    port: u16,
    release: mpsc::Sender<()>,
    server: std::thread::JoinHandle<()>,
}

fn stalling(connections: usize, sent: usize) -> Stalling {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let (release, released) = mpsc::channel::<()>();
    let server = std::thread::spawn(move || {
        let mut open = Vec::new();
        for _ in 0..connections {
            let Ok((mut stream, _)) = listener.accept() else { break };
            let mut reader = std::io::BufReader::new(stream.try_clone().expect("clone"));
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok_and(|read| read > 2) {
                line.clear();
            }
            let head = format!("HTTP/1.1 200 OK\r\ncontent-type: image/png\r\ncontent-length: {}\r\n\r\n", sent * 4);
            let mut body = vec![0u8; sent];
            body[..PNG.len()].copy_from_slice(&PNG);
            if stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&body)).is_ok() {
                open.push(stream);
            }
        }
        _ = released.recv();
        drop(open);
    });
    Stalling { port, release, server }
}

fn image(share: &Share) -> Policy {
    Policy {
        origin: Some("http://acde.local".into()),
        mode: Mode::NoCors,
        destination: Destination::Image,
        credentials: false,
        redirect: Redirect::Follow,
        reach: Space::Local,
        tainted: false,
        unreachable: vec!["http://acde.local".into()],
        served: None,
        share: share.clone(),
        consumer: None,
    }
}

fn start(client: &FetchClient, url: String, policy: Policy) -> async_channel::Receiver<Event> {
    let exchange = Exchange::new(Dial::Web { url, policy }, "GET".into(), String::new(), Vec::new(), None).expect("a valid request");
    let (sender, events) = async_channel::bounded(8);
    client.exchange(exchange, sender);
    events
}

fn recv(events: &async_channel::Receiver<Event>, within: Duration) -> Option<Event> {
    let events = events.clone();
    let received = crate::runtime::rt::block_on(crate::runtime::rt::local(move || async move { ntex::time::timeout(within, events.recv()).await }));
    received.flatten().expect("the executor").ok()?.ok()
}

fn until_done(events: &async_channel::Receiver<Event>, within: Duration) -> Vec<Event> {
    let mut all = Vec::new();
    while let Some(event) = recv(events, within) {
        let last = matches!(event, Event::End | Event::Error(_));
        all.push(event);
        if last {
            break;
        }
    }
    all
}

fn client() -> FetchClient {
    FetchClient::with_proxies(std::sync::Arc::new(crate::runtime::proxy::Fixed(vec![crate::runtime::proxy::Hop::Direct])))
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_stalled_opaque_body_fails_at_its_deadline_and_gives_its_share_back() {
    let pool = pool(4 << 20);
    for patience in [Patience { idle: Duration::from_millis(300), ..patient() }, Patience { whole: Duration::from_millis(600), ..patient() }] {
        let share = Share::new(pool, 4 << 20, 256 * KIB, patience);
        let server = stalling(1, 512 * KIB);
        let started = Instant::now();
        let events = until_done(&start(&client(), format!("http://127.0.0.1:{}/stall.png", server.port), image(&share)), Duration::from_secs(5));
        let took = started.elapsed();
        assert!(matches!(&events[..], [Event::Error(_)]), "{patience:?}: {events:?}");
        assert!(took < Duration::from_secs(4), "{patience:?}: failed after {took:?}");
        assert_eq!((share.held(), pool.held()), (0, 0), "{patience:?}: the stalled body's bytes are given back");
        _ = server.release.send(());
        server.server.join().expect("the server");
    }
}

#[test]
fn one_pages_stalled_bodies_hold_only_its_own_share_and_another_page_still_loads() {
    let pool = pool(1 << 20);
    let (greedy, other) = (Share::new(pool, 2 << 20, 256 * KIB, patient()), Share::new(pool, 2 << 20, 256 * KIB, patient()));
    let server = stalling(4, 512 * KIB);
    let client = client();
    let stalled: Vec<_> = (0..4).map(|at| start(&client, format!("http://127.0.0.1:{}/stall-{at}.png", server.port), image(&greedy))).collect();
    let mut refused = vec![false; stalled.len()];
    wait_for("the requests past what the page may buffer are refused", || {
        for (at, events) in stalled.iter().enumerate() {
            if !refused[at]
                && let Ok(event) = events.try_recv()
            {
                assert!(matches!(event, Event::Error(_)), "{event:?}");
                refused[at] = true;
            }
        }
        refused.iter().filter(|refused| **refused).count() == 2
    });
    wait_for("the other two hold their bodies", || greedy.held() == 1 << 20);
    assert_eq!(pool.held(), 768 * KIB, "the page's reserve plus what it took from the pool");
    let fine = whole(200 * KIB);
    let done = until_done(&start(&client, format!("http://127.0.0.1:{fine}/fine.png"), image(&other)), Duration::from_secs(5));
    assert!(matches!(&done[..], [Event::Response { .. }, Event::Sealed { body, .. }, Event::End] if body.len() == 200 * KIB), "{done:?}");
    assert_eq!((other.held(), pool.held()), (200 * KIB, 768 * KIB), "the finished body counts in its page's reserve until the page lets it go");
    drop(done);
    assert_eq!(other.held(), 0);
    _ = server.release.send(());
    server.server.join().expect("the server");
    for (at, events) in stalled.iter().enumerate().filter(|(at, _)| !refused[*at]) {
        assert!(matches!(&until_done(events, Duration::from_secs(5))[..], [Event::Error(_)]), "stalled request {at}");
    }
    wait_for("every stalled body's bytes are given back", || greedy.held() == 0 && pool.held() == 0);
}

fn whole(size: usize) -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut reader = std::io::BufReader::new(stream.try_clone().expect("clone"));
        let mut line = String::new();
        while reader.read_line(&mut line).is_ok_and(|read| read > 2) {
            line.clear();
        }
        let mut body = vec![0u8; size];
        body[..PNG.len()].copy_from_slice(&PNG);
        let head = format!("HTTP/1.1 200 OK\r\ncontent-type: image/png\r\ncontent-length: {size}\r\nconnection: close\r\n\r\n");
        _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&body));
    });
    port
}

fn package_of(size: usize) -> Served {
    Served::new("http://acde.local", move |_: &url::Url| Found::File { body: vec![b' '; size], kind: "text/javascript".into() })
}

fn unacknowledged(client: &FetchClient, policy: Policy) -> mpsc::Receiver<(Event, futures_channel::oneshot::Sender<()>)> {
    let (tx, rx) = mpsc::channel();
    let deliver: Deliver = std::sync::Arc::new(move |event, taken| tx.send((event, taken)).is_ok());
    client.request(Dial::Web { url: "http://acde.local/big.js".into(), policy }, "GET".into(), String::new(), Vec::new(), None, deliver).expect("started");
    rx
}

#[test]
fn the_apps_files_a_page_has_not_taken_yet_count_in_its_share() {
    let share = Share::new(pool(0), 1 << 20, 1 << 20, patient());
    let policy = Policy { mode: Mode::Cors, destination: Destination::Script, served: Some(package_of(700 * KIB)), ..image(&share) };
    let client = client();
    let first = unacknowledged(&client, policy.clone());
    let (head, taken) = first.recv_timeout(Duration::from_secs(5)).expect("the head");
    assert!(matches!(head, Event::Response { status: 200, .. }), "{head:?}");
    _ = taken.send(());
    let (chunk, waiting) = first.recv_timeout(Duration::from_secs(5)).expect("the body");
    assert!(matches!(&chunk, Event::Chunk(body) if body.len() == 700 * KIB));
    assert_eq!(share.held(), 700 * KIB, "a file read for the page counts until the page has taken it");
    let second = unacknowledged(&client, policy.clone());
    let (refused, _) = second.recv_timeout(Duration::from_secs(5)).expect("an answer");
    assert!(matches!(&refused, Event::Error(message) if message.contains("buffers")), "{refused:?}");
    _ = waiting.send(());
    let (end, done) = first.recv_timeout(Duration::from_secs(5)).expect("the end");
    assert!(matches!(end, Event::End));
    _ = done.send(());
    wait_for("the taken file stops counting", || share.held() == 0);
}

struct Silent {
    port: u16,
    accepted: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    release: mpsc::Sender<()>,
}

fn silent() -> Silent {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let accepted = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (release, released) = mpsc::channel::<()>();
    let counted = accepted.clone();
    std::thread::spawn(move || {
        listener.set_nonblocking(true).expect("nonblocking");
        let mut open = Vec::new();
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    open.push(stream);
                }
                Err(_) if released.try_recv().is_err() => std::thread::sleep(Duration::from_millis(5)),
                Err(_) => break,
            }
        }
        drop(open);
    });
    Silent { port, accepted, release }
}

fn plain(share: &Share) -> Policy {
    Policy { mode: Mode::Cors, destination: Destination::Empty, ..image(share) }
}

fn answered(size: usize) -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    std::thread::spawn(move || {
        for _ in 0..2 {
            let Ok((mut stream, _)) = listener.accept() else { return };
            let mut reader = std::io::BufReader::new(stream.try_clone().expect("clone"));
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok_and(|read| read > 2) {
                line.clear();
            }
            let head = format!("HTTP/1.1 200 OK\r\naccess-control-allow-origin: *\r\ncontent-length: {size}\r\nconnection: close\r\n\r\n");
            _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&vec![b'x'; size]));
        }
    });
    port
}

#[test]
fn one_pages_stalled_requests_hold_up_neither_another_page_nor_its_own_loads_for_ever() {
    let patience = Patience { head: Duration::from_millis(1500), ..patient() };
    let (greedy, other) = (Share::new(pool(1 << 20), 1 << 20, 1 << 20, patience), Share::new(pool(1 << 20), 1 << 20, 1 << 20, patient()));
    let server = silent();
    let client = client();
    let stalled: Vec<_> =
        (0..share::PAGE_CONNECTIONS + 1).map(|at| start(&client, format!("http://127.0.0.1:{}/stall-{at}", server.port), plain(&greedy))).collect();
    wait_for("the page's connections reach the server", || server.accepted.load(std::sync::atomic::Ordering::SeqCst) > 0);
    std::thread::sleep(Duration::from_millis(500));
    let fine = answered(10);
    let done = until_done(&start(&client, format!("http://127.0.0.1:{fine}/fine"), plain(&other)), Duration::from_secs(5));
    assert!(matches!(&done[..], [Event::Response { status: 200, .. }, Event::Chunk(_), Event::End]), "another page's load waited for this one's: {done:?}");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(server.accepted.load(std::sync::atomic::Ordering::SeqCst), share::PAGE_CONNECTIONS, "a page holds at most its own connections");
    let started = Instant::now();
    for (at, events) in stalled.iter().enumerate() {
        assert!(matches!(&until_done(events, Duration::from_secs(10))[..], [Event::Error(_)]), "stalled request {at}");
    }
    assert!(started.elapsed() < Duration::from_secs(8), "the stalled requests fail at the head deadline: {:?}", started.elapsed());
    let own = until_done(&start(&client, format!("http://127.0.0.1:{fine}/after"), plain(&greedy)), Duration::from_secs(5));
    assert!(matches!(&own[..], [Event::Response { status: 200, .. }, Event::Chunk(_), Event::End]), "the page loads again: {own:?}");
    _ = server.release.send(());
}

fn streaming(pieces: Vec<(Duration, Vec<u8>)>, then_close: bool) -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else { return };
        let mut reader = std::io::BufReader::new(stream.try_clone().expect("clone"));
        let mut line = String::new();
        while reader.read_line(&mut line).is_ok_and(|read| read > 2) {
            line.clear();
        }
        let head = "HTTP/1.1 200 OK\r\naccess-control-allow-origin: *\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n";
        if stream.write_all(head.as_bytes()).is_err() {
            return;
        }
        for (pause, piece) in pieces {
            std::thread::sleep(pause);
            let framed = [format!("{:x}\r\n", piece.len()).into_bytes(), piece, b"\r\n".to_vec()].concat();
            if stream.write_all(&framed).is_err() {
                return;
            }
        }
        if then_close {
            _ = stream.write_all(b"0\r\n\r\n");
        } else {
            std::thread::sleep(Duration::from_secs(30));
        }
    });
    port
}

#[test]
fn a_streamed_body_lives_while_bytes_keep_coming_and_fails_once_they_stop() {
    let quiet = Duration::from_millis(600);
    let share = Share::new(pool(1 << 20), 1 << 20, 1 << 20, Patience { stream_idle: quiet, ..patient() });
    let pieces = (0..8).map(|at| (Duration::from_millis(250), format!("data: {at}\n\n").into_bytes())).collect();
    let port = streaming(pieces, false);
    let started = Instant::now();
    let events = until_done(&start(&client(), format!("http://127.0.0.1:{port}/events"), plain(&share)), Duration::from_secs(10));
    let took = started.elapsed();
    let text: Vec<u8> = events.iter().filter_map(|event| if let Event::Chunk(bytes) = event { Some(bytes.clone()) } else { None }).flatten().collect();
    assert_eq!(String::from_utf8_lossy(&text).matches("data: ").count(), 8, "every piece sent within the idle deadline arrives: {events:?}");
    assert!(matches!(events.last(), Some(Event::Error(why)) if why.contains("no byte")), "{events:?}");
    assert!(
        took >= Duration::from_millis(2000) + quiet && took < Duration::from_secs(5),
        "the stream lived past its idle deadline while bytes came, then failed: {took:?}"
    );
}

#[test]
fn a_page_that_does_not_take_a_streamed_body_is_not_counted_as_silence() {
    let quiet = Duration::from_millis(300);
    let share = Share::new(pool(1 << 20), 1 << 20, 1 << 20, Patience { stream_idle: quiet, ..patient() });
    let port = streaming(vec![(Duration::ZERO, vec![b'x'; 3 << 20])], true);
    let (tx, rx) = mpsc::channel();
    let deliver: Deliver = std::sync::Arc::new(move |event, taken| tx.send((event, taken)).is_ok());
    let (policy, client) = (plain(&share), client());
    client.request(Dial::Web { url: format!("http://127.0.0.1:{port}/big"), policy }, "GET".into(), String::new(), Vec::new(), None, deliver).expect("started");
    let (mut got, mut last) = (0, None);
    while let Ok((event, taken)) = rx.recv_timeout(Duration::from_secs(5)) {
        if got == 0 && matches!(event, Event::Chunk(_)) {
            std::thread::sleep(quiet * 4);
        }
        if let Event::Chunk(bytes) = &event {
            got += bytes.len();
        }
        _ = taken.send(());
        let done = matches!(event, Event::End | Event::Error(_));
        last = Some(event);
        if done {
            break;
        }
    }
    assert_eq!((got, last), (3 << 20, Some(Event::End)), "a body the page was slow to take is whole");
}
