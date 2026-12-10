use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;

use super::*;
use crate::runtime::{FetchPatience, FetchPool, FetchShare};

const KIB: usize = 1 << 10;

fn small_share() -> FetchShare {
    let pool: &'static FetchPool = Box::leak(Box::new(FetchPool::new(0)));
    FetchShare::new(pool, 1 << 20, 1 << 20, FetchPatience::default())
}

fn serving(replies: usize, size: usize) -> (String, std::thread::JoinHandle<()>) {
    let dir = std::path::Path::new("/tmp").join(format!("acde-bs-{}", &uuid::Uuid::new_v4().simple().to_string()[..12]));
    std::fs::create_dir_all(&dir).expect("scratch directory");
    let path = dir.join("3000.sock");
    let listener = UnixListener::bind(&path).expect("bind");
    let server = std::thread::spawn(move || {
        for _ in 0..replies {
            let Ok((stream, _)) = listener.accept() else { return };
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut line = String::new();
            while reader.read_line(&mut line).is_ok_and(|read| read > 2) {
                line.clear();
            }
            let mut stream = stream;
            let head = format!("HTTP/1.1 200 OK\r\ncontent-type: text/javascript\r\ncontent-length: {size}\r\nconnection: close\r\n\r\n");
            _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&vec![b' '; size]));
        }
    });
    (path.to_string_lossy().into_owned(), server)
}

fn get(socket: &str) -> Blocked {
    let headers = vec![vec!["host".to_owned(), "localhost".to_owned()]];
    blocking(Dial::Socket(socket.to_owned()), "GET".into(), "/big.js".into(), headers, None, &AtomicBool::new(false), None)
}

fn ended(blocked: &Blocked) -> bool {
    matches!(blocked.events.last(), Some(Event::End))
}

#[test]
fn the_blocking_requests_of_a_pages_workers_together_stay_within_its_share() {
    let share = small_share();
    adopt(Config { share: share.clone(), ..Config::default() });
    let (socket, server) = serving(3, 700 * KIB);
    let first = get(&socket);
    assert!(ended(&first), "{:?}", first.events.last());
    assert!(share.held() >= 700 * KIB, "a worker's response counts in its page's share until the worker has it: {}", share.held());
    let page = config();
    let second = std::thread::spawn(move || {
        adopt(page);
        let blocked = get(&socket);
        let failed = matches!(blocked.events.last(), Some(Event::Error(message)) if message.contains("buffers"));
        (failed, socket)
    });
    let (failed, socket) = second.join().expect("the other worker");
    assert!(failed, "another worker of the same page may not buffer past the page's share");
    drop(first);
    assert_eq!(share.held(), 0);
    assert!(ended(&get(&socket)), "room again once the first worker has its response");
    server.join().expect("the server");
    _ = std::fs::remove_dir_all(std::path::Path::new(&socket).parent().expect("its directory"));
    clear();
}

#[test]
fn sealed_bodies_waiting_in_the_realm_count_in_their_pages_share() {
    let share = small_share();
    let mut held = share.hold();
    held.grow(600 * KIB).expect("room");
    let event = Event::Sealed { body: vec![1; 600 * KIB], destination: FetchDestination::Image, encoding: encoding_rs::UTF_8, consumer: None, held };
    let Value::Object(fields) = event_value(event) else { panic!("an object") };
    let handle = fields.iter().find_map(|(name, value)| (*name == "handle").then_some(value)).expect("a handle");
    assert_eq!(share.held(), 600 * KIB, "an unused sealed body still counts");
    let Value::Number(handle) = handle else { panic!("a number") };
    drop(sealed::take(*handle as u32, FetchDestination::Image).expect("the body"));
    assert_eq!(share.held(), 0, "and stops counting once the page has used it");
    sealed::clear();
}
