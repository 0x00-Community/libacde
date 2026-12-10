use super::*;
use crate::runtime::http::frames;
use ntex::util::Bytes;
use std::io::{BufRead, Read, Write};
#[cfg(unix)]
use std::os::unix::net::UnixStream as StdStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(windows)]
type StdStream = socket2::Socket;

struct Listener(#[cfg(unix)] std::os::unix::net::UnixListener, #[cfg(windows)] socket2::Socket);

impl Listener {
    #[cfg(unix)]
    fn bind(path: &Path) -> Self {
        Self(std::os::unix::net::UnixListener::bind(path).expect("bind"))
    }

    #[cfg(windows)]
    fn bind(path: &Path) -> Self {
        let socket = socket2::Socket::new(socket2::Domain::UNIX, socket2::Type::STREAM, None).expect("socket");
        socket.bind(&socket2::SockAddr::unix(path).expect("address")).expect("bind");
        socket.listen(16).expect("listen");
        Self(socket)
    }

    fn accept(&self) -> std::io::Result<(StdStream, ())> {
        self.0.accept().map(|(stream, _)| (stream, ()))
    }
}

fn scratch() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("acde-fetch-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).expect("scratch directory");
    dir
}

fn missing(name: &str) -> String {
    let root = if cfg!(windows) { r"C:\nonexistent\acde" } else { "/nonexistent/acde" };
    Path::new(root).join(name).to_string_lossy().into_owned()
}

fn serve(name: &str, answer: impl FnOnce(StdStream) + Send + 'static) -> (String, std::thread::JoinHandle<()>) {
    let path = scratch().join(name);
    let listener = Listener::bind(&path);
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        answer(stream);
    });
    (path.to_string_lossy().into_owned(), server)
}

fn read_head(stream: &StdStream) -> (Vec<String>, std::io::BufReader<StdStream>) {
    let mut reader = std::io::BufReader::new(stream.try_clone().expect("clone"));
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).expect("request line");
        let line = line.trim_end_matches(['\r', '\n']).to_owned();
        if line.is_empty() {
            return (lines, reader);
        }
        let lowered = line.split_once(':').filter(|_| !lines.is_empty()).map(|(name, value)| format!("{}:{value}", name.to_ascii_lowercase()));
        lines.push(lowered.unwrap_or(line));
    }
}

fn request(socket: &str, method: &str, path: &str, headers: &[(&str, &str)], body: Option<&[u8]>) -> Exchange {
    Exchange {
        to: Dial::Socket(socket.into()),
        method: method.into(),
        path: path.into(),
        host: "localhost".into(),
        headers: headers.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect(),
        body: body.map(|body| Upload::Bytes(Bytes::copy_from_slice(body))),
    }
}

type Received = async_channel::Receiver<Event>;

fn channel() -> (async_channel::Sender<Event>, Received) {
    async_channel::bounded(8)
}

fn recv(events: &Received) -> Option<Event> {
    let events = events.clone();
    let received =
        crate::runtime::rt::block_on(crate::runtime::rt::local(move || async move { ntex::time::timeout(Duration::from_secs(10), events.recv()).await }));
    received.flatten().expect("the executor").expect("an event or the end in time").ok()
}

fn next(events: &Received) -> Event {
    recv(events).expect("an event")
}

#[test]
fn get_with_content_length() {
    let (socket, server) = serve("3000.sock", |mut stream| {
        let (lines, _) = read_head(&stream);
        assert_eq!(lines[0], "GET /api/x?y=1 HTTP/1.1");
        assert!(lines.contains(&"host: localhost".to_owned()), "{lines:?}");
        assert!(lines.contains(&"connection: close".to_owned()), "{lines:?}");
        assert!(lines.contains(&"accept: text/plain".to_owned()), "{lines:?}");
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nX-Thing: a b\r\n\r\nhello").expect("answer");
    });
    let (sender, events) = channel();
    let client = FetchClient::default();
    client.exchange(request(&socket, "GET", "/api/x?y=1", &[("Accept", "text/plain")], None), sender);
    let Event::Head { status, status_text, headers } = next(&events) else { panic!("head first") };
    assert_eq!((status, status_text.as_str()), (200, "OK"));
    assert!(headers.contains(&("x-thing".into(), "a b".into())));
    assert_eq!(next(&events), Event::Chunk(b"hello".to_vec()));
    assert_eq!(next(&events), Event::End);
    assert!(recv(&events).is_none(), "nothing after end");
    server.join().expect("server");
}

#[test]
fn remote_url_over_tcp() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut reader = std::io::BufReader::new(stream.try_clone().expect("clone"));
        let mut lines = Vec::new();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).expect("request line");
            let line = line.trim_end().to_ascii_lowercase();
            if line.is_empty() {
                break;
            }
            lines.push(line);
        }
        let mut body = [0u8; 2];
        reader.read_exact(&mut body).expect("body");
        assert_eq!(lines[0], "post /x?y=1 http/1.1");
        assert!(lines.contains(&format!("host: 127.0.0.1:{port}")), "{lines:?}");
        assert!(lines.contains(&"origin: http://acde.local".to_owned()), "{lines:?}");
        assert_eq!(&body, b"hi");
        stream.write_all(b"HTTP/1.1 201 Created\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok").expect("answer");
    });
    let exchange = Exchange::new(
        Dial::Url(format!("http://127.0.0.1:{port}/x?y=1#frag")),
        "POST".into(),
        String::new(),
        vec![vec!["Origin".into(), "http://acde.local".into()]],
        Some(Upload::Bytes(Bytes::from_static(b"hi"))),
    )
    .expect("a valid request");
    let (sender, events) = channel();
    let client = FetchClient::default();
    client.exchange(exchange, sender);
    let Event::Head { status, .. } = next(&events) else { panic!("head first") };
    assert_eq!(status, 201);
    assert_eq!(next(&events), Event::Chunk(b"ok".to_vec()));
    assert_eq!(next(&events), Event::End);
    server.join().expect("server");
}

#[test]
fn remote_urls_are_checked() {
    let exchange = |url: &str| Exchange::new(Dial::Url(url.into()), "GET".into(), String::new(), vec![], None).err();
    assert!(exchange("ftp://example.com/x").is_some());
    assert!(exchange("http://user:pw@example.com/").is_some());
    assert!(exchange("not a url").is_some());
    assert!(exchange("https://example.com/a b").is_none());
    let upgrade = |url: &str| Upgrade::new(Dial::Url(url.into()), String::new(), vec![], vec![]).err();
    assert!(upgrade("https://example.com/ws").is_some());
    assert!(upgrade("wss://example.com/ws").is_none());
}

/// a client that reads no proxy setting: everything direct
fn unproxied() -> FetchClient {
    FetchClient::with_proxies(std::sync::Arc::new(crate::runtime::proxy::Fixed(vec![crate::runtime::proxy::Hop::Direct])))
}

/// a local port nothing listens on
fn closed_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    listener.local_addr().expect("address").port()
}

fn remote(url: &str) -> Exchange {
    Exchange::new(Dial::Url(url.into()), "GET".into(), String::new(), vec![], None).expect("a valid request")
}

#[test]
fn a_refused_connection_is_named() {
    let (sender, events) = channel();
    let client = unproxied();
    client.exchange(remote(&format!("http://127.0.0.1:{}/", closed_port())), sender);
    let Event::Error(message) = next(&events) else { panic!("an error") };
    assert!(message.to_ascii_lowercase().contains("refused"), "{message}");

    let (sender, events) = channel();
    client.upgrade(Upgrade::new(Dial::Url(format!("ws://127.0.0.1:{}/", closed_port())), String::new(), vec![], vec![]).expect("valid"), sender);
    let Event::Error(message) = next(&events) else { panic!("an error") };
    assert!(message.to_ascii_lowercase().contains("refused"), "{message}");
    assert!(matches!(next(&events), Event::Close { code: 1006, clean: false, .. }));
}

/// a TLS server with a self-signed certificate for `localhost`, which no client trusts
fn untrusted() -> (u16, std::thread::JoinHandle<()>) {
    let (config, _) = crate::runtime::proxy::tests::localhost_tls();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        let mut tls = rustls::StreamOwned::new(rustls::ServerConnection::new(config).expect("session"), stream);
        _ = tls.read(&mut [0u8; 1]);
    });
    (port, server)
}

#[test]
fn an_untrusted_certificate_is_named() {
    let (port, server) = untrusted();
    let (sender, events) = channel();
    let client = unproxied();
    client.exchange(remote(&format!("https://127.0.0.1:{port}/")), sender);
    let Event::Error(message) = next(&events) else { panic!("an error") };
    assert!(message.contains("certificate"), "{message}");
    server.join().expect("server");
}

#[test]
fn chunked_body_arrives_in_pieces() {
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let (socket, server) = serve("0.sock", move |mut stream| {
        read_head(&stream);
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n").expect("head");
        stream.write_all(b"d\r\ndata: first\n\n\r\n").expect("first");
        wait.recv().expect("go");
        stream.write_all(b"e;ext=1\r\ndata: second\n\n\r\n0\r\nX-Trailer: t\r\n\r\n").expect("second");
        let mut rest = Vec::new();
        stream.read_to_end(&mut rest).ok();
    });
    let (sender, events) = channel();
    let client = FetchClient::default();
    client.exchange(request(&socket, "GET", "/events", &[], None), sender);
    assert!(matches!(next(&events), Event::Head { status: 200, .. }));
    assert_eq!(next(&events), Event::Chunk(b"data: first\n\n".to_vec()));
    go.send(()).expect("go");
    assert_eq!(next(&events), Event::Chunk(b"data: second\n\n".to_vec()));
    assert_eq!(next(&events), Event::End);
    server.join().expect("server");
}

#[test]
fn post_body_and_read_to_close() {
    let (socket, server) = serve("8080.sock", |mut stream| {
        let (lines, mut reader) = read_head(&stream);
        assert_eq!(lines[0], "POST /api/echo HTTP/1.1");
        assert!(lines.contains(&"host: localhost:8080".to_owned()), "{lines:?}");
        let length: usize = lines.iter().find_map(|l| l.strip_prefix("content-length: ")).expect("length").parse().expect("number");
        let mut body = vec![0; length];
        reader.read_exact(&mut body).expect("body");
        stream.write_all(b"HTTP/1.1 201 Created\r\n\r\n").expect("head");
        stream.write_all(&body).expect("echo");
    });
    let (sender, events) = channel();
    let mut exchange = request(&socket, "POST", "/api/echo", &[("Content-Type", "application/json")], Some(br#"{"a":1}"#));
    exchange.host = "localhost:8080".into();
    let client = FetchClient::default();
    client.exchange(exchange, sender);
    assert!(matches!(next(&events), Event::Head { status: 201, .. }));
    let mut body = Vec::new();
    loop {
        match next(&events) {
            Event::Chunk(data) => body.extend(data),
            Event::End => break,
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(body, br#"{"a":1}"#);
    server.join().expect("server");
}

#[test]
fn abort_drops_the_connection() {
    let (closed, seen) = std::sync::mpsc::channel();
    let (socket, server) = serve("1.sock", move |mut stream| {
        read_head(&stream);
        stream.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n").expect("head");
        let mut rest = [0u8; 16];
        closed.send(stream.read(&mut rest).map(|n| n == 0).unwrap_or(true)).ok();
    });
    let connections = FetchClient::default();
    let (sender, events) = channel();
    let id = connections.exchange(request(&socket, "GET", "/slow", &[], None), sender);
    assert!(matches!(next(&events), Event::Head { status: 200, .. }));
    connections.abort(id);
    assert!(seen.recv_timeout(Duration::from_secs(10)).expect("server saw the end"));
    assert!(recv(&events).is_none(), "no event after abort");
    assert!(connections.open.locked().is_empty());
    server.join().expect("server");
}

#[test]
fn missing_socket_is_an_error_event() {
    let (sender, events) = channel();
    let client = FetchClient::default();
    let socket = missing("3000.sock");
    client.exchange(request(&socket, "GET", "/", &[], None), sender);
    let Event::Error(message) = next(&events) else { panic!("an error") };
    assert!(message.contains(&socket), "{message}");
    assert!(recv(&events).is_none());
}

#[test]
fn socket_bound_later_is_waited_for() {
    let path = scratch().join("3000.sock");
    let (sender, events) = channel();
    let client = FetchClient::default();
    client.exchange(request(&path.to_string_lossy(), "GET", "/", &[], None), sender);
    std::thread::sleep(Duration::from_millis(200));
    let listener = Listener::bind(&path);
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        read_head(&stream);
        stream.write_all(b"HTTP/1.1 204 No Content\r\n\r\n").expect("answer");
    });
    assert!(matches!(next(&events), Event::Head { status: 204, .. }));
    assert_eq!(next(&events), Event::End);
    server.join().expect("server");
}

#[test]
fn many_streams_at_once() {
    let path = scratch().join("3000.sock");
    let listener = Listener::bind(&path);
    let server = std::thread::spawn(move || {
        let accept = |_| {
            let (mut stream, _) = listener.accept().expect("accept");
            read_head(&stream);
            stream.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n").expect("head");
            stream
        };
        (0..12).map(accept).collect::<Vec<_>>()
    });
    let client = FetchClient::default();
    let streams: Vec<Received> = (0..12)
        .map(|_| {
            let (sender, events) = channel();
            client.exchange(request(&path.to_string_lossy(), "GET", "/events", &[], None), sender);
            events
        })
        .collect();
    for events in &streams {
        assert!(matches!(next(events), Event::Head { status: 200, .. }));
    }
    drop(server.join().expect("server"));
}

#[test]
fn a_slow_reader_gets_the_body_in_fewer_larger_chunks() {
    let body: Vec<u8> = (0..1 << 20).map(|i: u32| (i * 31 + 7) as u8).collect();
    let sent = body.clone();
    let (socket, server) = serve("3001.sock", move |mut stream| {
        read_head(&stream);
        stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", sent.len()).as_bytes()).expect("head");
        for piece in sent.chunks(4096) {
            stream.write_all(piece).expect("body");
        }
    });
    let (sender, events) = async_channel::bounded(1);
    let client = FetchClient::default();
    client.exchange(request(&socket, "GET", "/big", &[], None), sender);
    assert!(matches!(next(&events), Event::Head { status: 200, .. }));
    std::thread::sleep(Duration::from_millis(300));
    let (mut received, mut chunks) = (Vec::new(), 0);
    loop {
        match next(&events) {
            Event::Chunk(data) => {
                received.extend(data);
                chunks += 1;
            }
            Event::End => break,
            other => panic!("{other:?}"),
        }
    }
    assert!(received == body, "the body arrives whole and in order");
    assert!(chunks <= 8, "{chunks} chunks for 256 writes");
    server.join().expect("server");
}

#[test]
fn early_end_is_an_error() {
    let (socket, server) = serve("2.sock", |mut stream| {
        read_head(&stream);
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabc").expect("short");
    });
    let (sender, events) = channel();
    let client = FetchClient::default();
    client.exchange(request(&socket, "GET", "/", &[], None), sender);
    assert!(matches!(next(&events), Event::Head { status: 200, .. }));
    assert_eq!(next(&events), Event::Chunk(b"abc".to_vec()));
    assert!(matches!(next(&events), Event::Error(_)));
    server.join().expect("server");
}

#[test]
fn a_fixed_length_body_ends_while_the_backend_keeps_the_connection_open() {
    let (socket, server) = serve("3002.sock", |mut stream| {
        let (_, mut reader) = read_head(&stream);
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello").expect("answer");
        let mut rest = Vec::new();
        reader.read_to_end(&mut rest).expect("the client closes");
    });
    let (sender, events) = channel();
    let client = FetchClient::default();
    client.exchange(request(&socket, "GET", "/", &[], None), sender);
    assert!(matches!(next(&events), Event::Head { status: 200, .. }));
    assert_eq!(next(&events), Event::Chunk(b"hello".to_vec()));
    assert_eq!(next(&events), Event::End);
    server.join().expect("server");
}

#[test]
fn bodies_written_after_their_head_end_whole_every_time() {
    const ROUNDS: usize = 60;
    const FRAMINGS: [&str; 3] = ["Content-Length", "Content-Length and Connection: close", "chunked"];
    let body: Vec<u8> = (0..3020u32).map(|i| b'a' + (i % 26) as u8).collect();
    let sent = body.clone();
    let path = scratch().join("3003.sock");
    let listener = Listener::bind(&path);
    let server = std::thread::spawn(move || {
        for round in 0..ROUNDS * FRAMINGS.len() {
            let (mut stream, _) = listener.accept().expect("accept");
            read_head(&stream);
            let framing = match round % FRAMINGS.len() {
                0 => format!("Content-Length: {}\r\n", sent.len()),
                1 => format!("Content-Length: {}\r\nConnection: close\r\n", sent.len()),
                _ => "Transfer-Encoding: chunked\r\n".to_owned(),
            };
            stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n{framing}\r\n").as_bytes()).expect("head");
            std::thread::sleep(Duration::from_millis(1));
            if round % FRAMINGS.len() == 2 {
                stream.write_all(format!("{:x}\r\n", sent.len()).as_bytes()).expect("chunk size");
                stream.write_all(&sent).expect("chunk");
                stream.write_all(b"\r\n0\r\n\r\n").expect("last chunk");
            } else {
                stream.write_all(&sent).expect("body");
            }
        }
    });
    let client = FetchClient::default();
    let mut whole = [0; FRAMINGS.len()];
    let mut failures = Vec::new();
    for round in 0..ROUNDS * FRAMINGS.len() {
        let (sender, events) = channel();
        client.exchange(request(&path.to_string_lossy(), "GET", "/", &[], None), sender);
        assert!(matches!(next(&events), Event::Head { status: 200, .. }));
        let mut received = Vec::new();
        loop {
            match next(&events) {
                Event::Chunk(data) => received.extend(data),
                Event::End if received == body => {
                    whole[round % FRAMINGS.len()] += 1;
                    break;
                }
                other => {
                    failures.push(format!("{} after {} bytes: {other:?}", FRAMINGS[round % FRAMINGS.len()], received.len()));
                    break;
                }
            }
        }
    }
    server.join().expect("server");
    assert_eq!(whole, [ROUNDS; FRAMINGS.len()], "{failures:?}");
}

#[test]
fn options_are_checked() {
    let options = |headers: Vec<Vec<String>>, path: &str| Exchange::new(Dial::Socket(missing("x.sock")), "GET".into(), path.into(), headers, None);
    let pair = |n: &str, v: &str| vec![n.to_owned(), v.to_owned()];
    assert!(options(vec![pair("Bad Name", "x")], "/").is_err());
    assert!(options(vec![pair("X", "a\r\nInjected: 1")], "/").is_err());
    assert!(Exchange::new(Dial::Socket("acde/x.sock".into()), "GET".into(), "/".into(), vec![], None).is_err());
    assert!(options(vec![], "no-slash").is_err());
    assert!(options(vec![], "/a b").is_err());
    let exchange = options(vec![pair("Host", "localhost:3000"), pair("Content-Length", "9"), pair("X-A", "b")], "/").expect("valid");
    assert_eq!(exchange.host, "localhost:3000");
    assert_eq!(exchange.headers, vec![("X-A".to_owned(), "b".to_owned())]);
    assert!(close_frame(Some(1001), None).is_err());
    assert!(close_frame(Some(4000), Some("x".repeat(124))).is_err());
    assert!(close_frame(None, None).expect("no code").is_none());
    assert_eq!(close_frame(None, Some("bye".into())).expect("1000").map(|f| u16::from(f.code)), Some(1000));
}

fn upgrade(socket: &str, protocols: &[&str]) -> Upgrade {
    Upgrade {
        to: Dial::Socket(socket.into()),
        path: "/ws".into(),
        host: "localhost".into(),
        headers: vec![("Origin".into(), "http://acde.local".into())],
        protocols: protocols.iter().map(|p| p.to_string()).collect(),
    }
}

fn accept(stream: &mut StdStream, protocol: Option<&str>) -> (Vec<String>, std::io::BufReader<StdStream>) {
    let (lines, reader) = read_head(stream);
    assert_eq!(lines[0], "GET /ws HTTP/1.1");
    assert!(lines.contains(&"upgrade: websocket".to_owned()), "{lines:?}");
    let key = lines.iter().find_map(|l| l.strip_prefix("sec-websocket-key: ")).expect("key");
    let accept = ntex::ws::hash_key(key.as_bytes()).expect("key");
    let protocol = protocol.map(|p| format!("Sec-WebSocket-Protocol: {p}\r\n")).unwrap_or_default();
    let answer = format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n{protocol}\r\n");
    stream.write_all(answer.as_bytes()).expect("handshake");
    (lines, reader)
}

#[test]
fn websocket_echo_and_client_close() {
    let (socket, server) = serve("3000.sock", |mut stream| {
        let (lines, mut reader) = accept(&mut stream, Some("v2"));
        assert!(lines.contains(&"origin: http://acde.local".to_owned()), "{lines:?}");
        assert!(lines.contains(&"sec-websocket-protocol: chat,v2".to_owned()), "{lines:?}");
        loop {
            match frames::read(&mut reader, true) {
                (true, opcode @ (1 | 2), data) => stream.write_all(&frames::write(true, opcode, &data, false)).expect("echo"),
                (true, 8, close) => {
                    stream.write_all(&frames::write(true, 8, &close, false)).expect("close");
                    return;
                }
                other => panic!("{other:?}"),
            }
        }
    });
    let connections = FetchClient::default();
    let (sender, events) = channel();
    let id = connections.upgrade(upgrade(&socket, &["chat", "v2"]), sender);
    connections.command(id, Command::Send(Message::Text("hello 你好".into())));
    assert_eq!(next(&events), Event::Open { protocol: "v2".into(), extensions: String::new() });
    assert_eq!(next(&events), Event::Text("hello 你好".into()));
    let big: Vec<u8> = (0..300_000u32).map(|i| i as u8).collect();
    connections.command(id, Command::Send(Message::Binary(big.clone().into())));
    assert_eq!(next(&events), Event::Binary(big));
    connections.command(id, Command::Close(close_frame(Some(4000), Some("done".into())).expect("frame")));
    assert_eq!(next(&events), Event::Close { code: 4000, reason: "done".into(), clean: true });
    assert!(recv(&events).is_none());
    server.join().expect("server");
}

#[test]
fn websocket_fragments_ping_and_server_close() {
    let (socket, server) = serve("4000.sock", |mut stream| {
        let mut answer = Vec::new();
        let (lines, mut reader) = {
            let (lines, reader) = read_head(&stream);
            assert!(!lines.iter().any(|l| l.starts_with("sec-websocket-protocol")), "no protocol offered");
            let key = lines.iter().find_map(|l| l.strip_prefix("sec-websocket-key: ")).expect("key");
            let accept = ntex::ws::hash_key(key.as_bytes()).expect("key");
            answer.extend(
                format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n").into_bytes(),
            );
            (lines, reader)
        };
        assert_eq!(lines[0], "GET /ws HTTP/1.1");
        answer.extend(frames::write(false, 1, "frag".as_bytes(), false));
        stream.write_all(&answer).expect("handshake");
        stream.write_all(&frames::write(false, 0, "men".as_bytes(), false)).expect("continuation");
        stream.write_all(&frames::write(true, 0, "ted ✓".as_bytes(), false)).expect("last");
        stream.write_all(&frames::write(true, 9, b"ping!", false)).expect("ping");
        assert_eq!(frames::read(&mut reader, true), (true, 10, b"ping!".to_vec()), "pong with the ping's payload");
        let mut close = 4001u16.to_be_bytes().to_vec();
        close.extend_from_slice(b"bye");
        stream.write_all(&frames::write(true, 8, &close, false)).expect("close");
        assert_eq!(frames::read(&mut reader, true), (true, 8, close), "the close answered with its code");
        stream.shutdown(std::net::Shutdown::Both).ok();
    });
    let (sender, events) = channel();
    let client = FetchClient::default();
    client.upgrade(upgrade(&socket, &[]), sender);
    assert_eq!(next(&events), Event::Open { protocol: String::new(), extensions: String::new() });
    assert_eq!(next(&events), Event::Text("fragmented ✓".into()));
    assert_eq!(next(&events), Event::Close { code: 4001, reason: "bye".into(), clean: true });
    server.join().expect("server");
}

#[test]
fn websocket_refused_and_missing() {
    let (socket, server) = serve("5000.sock", |mut stream| {
        read_head(&stream);
        stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n").expect("answer");
    });
    let (sender, events) = channel();
    let client = FetchClient::default();
    client.upgrade(upgrade(&socket, &[]), sender);
    let Event::Error(message) = next(&events) else { panic!("an error") };
    assert!(message.contains("404"), "{message}");
    assert_eq!(next(&events), Event::Close { code: 1006, reason: String::new(), clean: false });
    server.join().expect("server");

    let (sender, events) = channel();
    let client = FetchClient::default();
    let socket = missing("1.sock");
    client.upgrade(upgrade(&socket, &[]), sender);
    assert!(matches!(next(&events), Event::Error(message) if message.contains(&socket)));
    assert!(matches!(next(&events), Event::Close { code: 1006, clean: false, .. }));
}

#[test]
fn channel_exchange_past_the_initial_credit() {
    use crate::runtime::channel::{CREDIT, DATA, FIN, Frame, Mux, OPEN, WINDOW};
    let size = CREDIT as usize + 50_000;
    let (from_mux, to_peer) = std::io::pipe().expect("pipe");
    let (from_peer, mut to_mux) = std::io::pipe().expect("pipe");
    let mux = Mux::start(to_peer, from_peer).expect("mux");
    let (sender, events) = channel();
    let client = FetchClient::default();
    let body: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
    let to = Dial::App { app: "fetch.channel.test".into(), port: 3000 };
    let mut exchange = Exchange::new(to, "POST".into(), "/echo".into(), vec![], Some(Upload::Bytes(Bytes::copy_from_slice(&body)))).expect("valid");
    exchange.host = "localhost:3000".into();
    client.exchange(exchange, sender);
    std::thread::sleep(Duration::from_millis(200));
    let generation = crate::runtime::channel::register("fetch.channel.test", crate::runtime::channel::Route::Channel(mux.clone()));
    let server = std::thread::spawn(move || {
        let mut reader = from_mux;
        let mut frame = || Frame::read(&mut reader).expect("a frame").expect("not the end");
        let open = frame();
        assert_eq!((open.kind, open.payload.as_slice()), (OPEN, 3000u16.to_be_bytes().as_slice()));
        let id = open.stream;
        let mut request = Vec::new();
        let body_at = loop {
            let data = frame();
            assert_eq!((data.kind, data.stream), (DATA, id));
            to_mux.write_all(&Frame::new(WINDOW, id, (data.payload.len() as u32).to_be_bytes()).encode()).expect("window");
            request.extend(data.payload);
            if let Some(at) = request.windows(4).position(|w| w == b"\r\n\r\n").map(|at| at + 4)
                && request.len() >= at + size
            {
                break at;
            }
        };
        let head = String::from_utf8_lossy(&request[..body_at]).to_ascii_lowercase();
        assert!(head.starts_with("post /echo http/1.1\r\n") && head.contains("host: localhost:3000"), "{head}");
        let mut answer = format!("HTTP/1.1 200 OK\r\nContent-Length: {size}\r\n\r\n").into_bytes();
        answer.extend_from_slice(&request[body_at..]);
        let mut credit = CREDIT as usize;
        for piece in answer.chunks(16 * 1024) {
            while credit < piece.len() {
                let grant = frame();
                if grant.kind == WINDOW {
                    credit += u32::from_be_bytes(grant.payload.try_into().expect("u32")) as usize;
                }
            }
            credit -= piece.len();
            to_mux.write_all(&Frame::new(DATA, id, piece.to_vec()).encode()).expect("answer");
        }
        to_mux.write_all(&Frame::new(FIN, id, []).encode()).expect("fin");
        loop {
            let last = frame();
            if last.kind == FIN {
                return;
            }
            assert_eq!(last.kind, WINDOW, "{last:?}");
        }
    });
    assert!(matches!(next(&events), Event::Head { status: 200, .. }));
    let mut echoed = Vec::new();
    loop {
        match next(&events) {
            Event::Chunk(data) => echoed.extend(data),
            Event::End => break,
            other => panic!("{other:?}"),
        }
    }
    assert!(echoed == body, "the body came back whole ({} of {size} bytes)", echoed.len());
    server.join().expect("server");
    crate::runtime::channel::unregister("fetch.channel.test", generation);
}

#[test]
fn app_sockets_follow_the_current_generation() {
    let old = scratch();
    let generation = crate::runtime::channel::register("fetch.sockets.test", crate::runtime::channel::Route::Sockets(old.clone()));
    let (sender, events) = channel();
    let client = FetchClient::default();
    let exchange = Exchange::new(Dial::App { app: "fetch.sockets.test".into(), port: 3000 }, "GET".into(), "/".into(), vec![], None).expect("valid");
    client.exchange(exchange, sender);
    std::thread::sleep(Duration::from_millis(200));
    crate::runtime::channel::unregister("fetch.sockets.test", generation);
    let new = scratch();
    let listener = Listener::bind(&new.join("3000.sock"));
    let generation = crate::runtime::channel::register("fetch.sockets.test", crate::runtime::channel::Route::Sockets(new));
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        read_head(&stream);
        stream.write_all(b"HTTP/1.1 204 No Content\r\n\r\n").expect("answer");
    });
    assert!(matches!(next(&events), Event::Head { status: 204, .. }));
    assert_eq!(next(&events), Event::End);
    server.join().expect("server");
    crate::runtime::channel::unregister("fetch.sockets.test", generation);
}

#[test]
fn app_dials_are_checked() {
    let to = |app: &str| Dial::App { app: app.into(), port: 1 };
    assert!(Exchange::new(to(""), "GET".into(), "/".into(), vec![], None).is_err());
    assert!(Exchange::new(to("x"), "GET".into(), "no-slash".into(), vec![], None).is_err());
    assert!(Exchange::new(to("x"), "GET".into(), "/".into(), vec![], None).is_ok());
}

fn streamed(parts: &[&'static [u8]], last: Sent, size: Option<u64>) -> Upload {
    let (sender, pieces) = super::pieces();
    let parts = parts.to_vec();
    std::thread::spawn(move || {
        for part in parts {
            let piece = Piece { bytes: Bytes::from_static(part), taken: Box::new(|| ()) };
            if sender.send_blocking(Sent::Piece(piece)).is_err() {
                return;
            }
        }
        _ = sender.send_blocking(last);
    });
    Upload::Stream { size, pieces }
}

fn uploaded(reader: &mut std::io::BufReader<std::net::TcpStream>, lines: &[String]) -> std::io::Result<Vec<u8>> {
    if let Some(length) = lines.iter().find_map(|line| line.strip_prefix("content-length: ")) {
        let mut body = vec![0; length.parse().expect("a length")];
        reader.read_exact(&mut body)?;
        return Ok(body);
    }
    assert!(lines.contains(&"transfer-encoding: chunked".to_owned()), "{lines:?}");
    let mut body = Vec::new();
    loop {
        let mut size = String::new();
        reader.read_line(&mut size)?;
        let size = usize::from_str_radix(size.trim(), 16).map_err(std::io::Error::other)?;
        let mut chunk = vec![0; size + 2];
        reader.read_exact(&mut chunk)?;
        if size == 0 {
            return Ok(body);
        }
        body.extend_from_slice(&chunk[..size]);
    }
}

fn upload_server(requests: usize) -> (u16, std::thread::JoinHandle<Vec<(Vec<String>, Vec<u8>)>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let server = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for _ in 0..requests {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut reader = std::io::BufReader::new(stream.try_clone().expect("clone"));
            let mut lines = Vec::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    break;
                }
                let line = line.trim_end().to_ascii_lowercase();
                if line.is_empty() {
                    break;
                }
                lines.push(line);
            }
            if lines.is_empty() {
                continue;
            }
            let Ok(body) = uploaded(&mut reader, &lines) else { continue };
            _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
            seen.push((lines, body));
        }
        seen
    });
    (port, server)
}

fn posted(client: &FetchClient, port: u16, body: Upload) -> Vec<Event> {
    let exchange = Exchange::new(Dial::Url(format!("http://127.0.0.1:{port}/up")), "POST".into(), String::new(), vec![], Some(body)).expect("valid");
    let (sender, events) = channel();
    client.exchange(exchange, sender);
    let mut seen = Vec::new();
    while let Some(event) = recv(&events) {
        let last = matches!(event, Event::End | Event::Error(_));
        seen.push(event);
        if last {
            break;
        }
    }
    seen
}

#[test]
fn a_streamed_body_with_a_size_has_a_content_length_and_one_without_is_chunked() {
    let (port, server) = upload_server(2);
    let client = unproxied();
    let sized = posted(&client, port, streamed(&[b"abc", b"def"], Sent::End, Some(6)));
    assert_eq!(sized.last(), Some(&Event::End), "{sized:?}");
    let chunked = posted(&client, port, streamed(&[b"ghi", b"jk"], Sent::End, None));
    assert_eq!(chunked.last(), Some(&Event::End), "{chunked:?}");
    let seen = server.join().expect("server");
    assert!(seen[0].0.contains(&"content-length: 6".to_owned()), "{:?}", seen[0].0);
    assert_eq!(seen[0].1, b"abcdef");
    assert!(seen[1].0.contains(&"transfer-encoding: chunked".to_owned()), "{:?}", seen[1].0);
    assert_eq!(seen[1].1, b"ghijk");
}

#[test]
fn a_streamed_body_that_fails_or_runs_short_fails_the_request_and_the_next_one_works() {
    let (port, server) = upload_server(3);
    let client = unproxied();
    let failed = posted(&client, port, streamed(&[b"abc"], Sent::Failed("the file could not be read".into()), None));
    assert!(matches!(failed.last(), Some(Event::Error(_))), "{failed:?}");
    let short = posted(&client, port, streamed(&[b"abc"], Sent::End, Some(6)));
    let Some(Event::Error(message)) = short.last() else { panic!("{short:?}") };
    assert!(message.contains("ended after 3 of its 6 bytes"), "{message}");
    let next = posted(&client, port, Upload::Bytes(Bytes::from_static(b"fine")));
    assert_eq!(next.last(), Some(&Event::End), "{next:?}");
    drop(client);
    let _ = server.join();
}

struct Scripted {
    port: u16,
    server: std::thread::JoinHandle<Vec<Vec<String>>>,
}

fn scripted(replies: Vec<String>) -> Scripted {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let server = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for reply in replies {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut reader = std::io::BufReader::new(stream.try_clone().expect("clone"));
            let mut lines = Vec::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).expect("request line");
                let line = line.trim_end().to_owned();
                if line.is_empty() {
                    break;
                }
                let lowered = line.split_once(':').filter(|_| !lines.is_empty()).map(|(name, value)| format!("{}:{value}", name.to_ascii_lowercase()));
                lines.push(lowered.unwrap_or(line));
            }
            let length = lines.iter().find_map(|l| l.strip_prefix("content-length: ")).and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
            let mut body = vec![0u8; length];
            reader.read_exact(&mut body).expect("body");
            lines.push(format!("body: {}", String::from_utf8_lossy(&body)));
            stream.write_all(reply.as_bytes()).expect("answer");
            seen.push(lines);
        }
        seen
    });
    Scripted { port, server }
}

fn reply(status: &str, headers: &[&str], body: &str) -> String {
    let mut text = format!("HTTP/1.1 {status}\r\nconnection: close\r\ncontent-length: {}\r\n", body.len());
    for header in headers {
        text.push_str(header);
        text.push_str("\r\n");
    }
    text.push_str("\r\n");
    text.push_str(body);
    text
}

fn web_policy(mode: Mode) -> Policy {
    Policy {
        origin: Some("http://acde.local".into()),
        mode,
        destination: Destination::Empty,
        credentials: false,
        redirect: Redirect::Follow,
        reach: Space::Local,
        tainted: false,
        unreachable: vec!["http://acde.local".into()],
        served: None,
        share: Share::default(),
        consumer: None,
    }
}

fn web_fetch(url: String, method: &str, headers: &[(&str, &str)], body: Option<&'static [u8]>, policy: Policy) -> Vec<Event> {
    let pairs = headers.iter().map(|(n, v)| vec![n.to_string(), v.to_string()]).collect();
    let exchange = Exchange::new(Dial::Web { url, policy }, method.into(), String::new(), pairs, body.map(Bytes::from_static).map(Upload::Bytes))
        .expect("a valid request");
    let (sender, events) = channel();
    let client = unproxied();
    client.exchange(exchange, sender);
    let mut all = Vec::new();
    while let Some(event) = recv(&events) {
        let last = matches!(event, Event::End | Event::Error(_));
        all.push(event);
        if last {
            break;
        }
    }
    all
}

fn has(lines: &[String], line: &str) -> bool {
    lines.iter().any(|l| l == line)
}

#[test]
fn the_runtime_stamps_origin_and_referer_and_drops_forbidden_headers() {
    let site = scripted(vec![reply("200 OK", &["access-control-allow-origin: *", "content-type: text/plain"], "ok")]);
    let url = format!("http://127.0.0.1:{}/x", site.port);
    let headers = [
        ("Origin", "https://forged.example"),
        ("Referer", "https://forged.example/page"),
        ("Cookie", "sid=stolen"),
        ("Host", "forged.example"),
        ("Sec-Fetch-Site", "same-origin"),
        ("Proxy-Authorization", "x"),
        ("Accept", "text/plain"),
    ];
    let events = web_fetch(url, "GET", &headers, None, web_policy(Mode::Cors));
    let seen = site.server.join().expect("server").remove(0);
    assert!(has(&seen, "origin: http://acde.local"), "{seen:?}");
    assert!(has(&seen, "referer: http://acde.local/"), "{seen:?}");
    assert!(has(&seen, &format!("host: 127.0.0.1:{}", url_port(&events))), "{seen:?}");
    assert!(has(&seen, "accept: text/plain"), "{seen:?}");
    for gone in ["forged", "cookie:", "sec-fetch", "proxy-authorization"] {
        assert!(!seen.iter().any(|l| l.contains(gone)), "{gone} in {seen:?}");
    }
    assert!(matches!(&events[0], Event::Response { status: 200, tainting: Tainting::Cors, .. }), "{events:?}");
}

fn url_port(events: &[Event]) -> String {
    events
        .iter()
        .find_map(|e| if let Event::Response { url, .. } = e { url::Url::parse(url).ok()?.port().map(|p| p.to_string()) } else { None })
        .unwrap_or_default()
}

#[test]
fn a_cross_origin_response_without_access_control_allow_origin_never_reaches_the_page() {
    let site = scripted(vec![reply("200 OK", &["x-secret: 1"], "secret")]);
    let events = web_fetch(format!("http://127.0.0.1:{}/", site.port), "GET", &[], None, web_policy(Mode::Cors));
    site.server.join().expect("server");
    assert_eq!(events, vec![Event::Error(BLOCKED.into())]);
}

#[test]
fn a_cors_response_shows_only_safelisted_and_exposed_headers() {
    let site = scripted(vec![reply(
        "200 OK",
        &[
            "access-control-allow-origin: *",
            "access-control-expose-headers: x-shown",
            "x-shown: 1",
            "x-hidden: 1",
            "set-cookie: a=1",
            "content-type: text/plain",
        ],
        "hi",
    )]);
    let url = format!("http://127.0.0.1:{}/open", site.port);
    let events = web_fetch(url.clone(), "GET", &[], None, web_policy(Mode::Cors));
    site.server.join().expect("server");
    let Event::Response { headers, url: landed, redirected, .. } = &events[0] else { panic!("{events:?}") };
    let mut names: Vec<&str> = headers.iter().map(|(n, _)| n.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["content-length", "content-type", "x-shown"]);
    assert_eq!((landed.as_str(), *redirected), (url.as_str(), false));
    assert_eq!(&events[1..], [Event::Chunk(b"hi".to_vec()), Event::End]);
}

#[test]
fn credentials_need_an_exact_origin_and_allow_credentials() {
    let site = scripted(vec![
        reply("200 OK", &["access-control-allow-origin: *"], "x"),
        reply("200 OK", &["access-control-allow-origin: http://acde.local", "access-control-allow-credentials: true"], "ok"),
    ]);
    let url = format!("http://127.0.0.1:{}/creds", site.port);
    let include = Policy { credentials: true, ..web_policy(Mode::Cors) };
    assert_eq!(web_fetch(url.clone(), "GET", &[], None, include.clone()), vec![Event::Error(BLOCKED.into())]);
    assert!(matches!(web_fetch(url, "GET", &[], None, include)[0], Event::Response { status: 200, .. }));
    site.server.join().expect("server");
}

#[test]
fn a_request_with_unsafe_headers_or_methods_is_preflighted() {
    let allow = ["access-control-allow-origin: *", "access-control-allow-methods: PUT, DELETE", "access-control-allow-headers: authorization, content-type"];
    let site =
        scripted(vec![reply("204 No Content", &allow, ""), reply("200 OK", &["access-control-allow-origin: *"], "put"), reply("204 No Content", &allow, "")]);
    let url = format!("http://127.0.0.1:{}/preflight", site.port);
    let sent = [("Authorization", "Bearer t"), ("Content-Type", "application/json"), ("User-Agent", "acde")];
    let events = web_fetch(url.clone(), "PUT", &sent, Some(b"{}"), web_policy(Mode::Cors));
    assert!(matches!(events[0], Event::Response { status: 200, .. }), "{events:?}");
    let refused = web_fetch(url, "PATCH", &[], None, web_policy(Mode::Cors));
    assert_eq!(refused, vec![Event::Error(BLOCKED.into())]);
    let seen = site.server.join().expect("server");
    assert_eq!(seen[0][0], "OPTIONS /preflight HTTP/1.1");
    assert!(has(&seen[0], "access-control-request-method: PUT"), "{:?}", seen[0]);
    assert!(has(&seen[0], "access-control-request-headers: authorization,content-type"), "{:?}", seen[0]);
    assert!(has(&seen[0], "origin: http://acde.local") && !seen[0].iter().any(|l| l.starts_with("authorization")), "{:?}", seen[0]);
    assert_eq!(seen[1][0], "PUT /preflight HTTP/1.1");
    assert!(has(&seen[1], "authorization: Bearer t") && has(&seen[1], "body: {}"), "{:?}", seen[1]);
    assert_eq!(seen[2][0], "OPTIONS /preflight HTTP/1.1", "PATCH is refused by its preflight, never sent");
}

#[test]
fn redirects_are_followed_in_the_runtime_and_a_cross_origin_hop_makes_the_origin_null() {
    let last = scripted(vec![reply("200 OK", &["access-control-allow-origin: *"], "landed")]);
    let landing = format!("http://127.0.0.1:{}/final", last.port);
    let first = scripted(vec![reply("303 See Other", &["access-control-allow-origin: *", &format!("location: {landing}")], "")]);
    let events = web_fetch(format!("http://127.0.0.1:{}/hop", first.port), "POST", &[("Content-Type", "text/plain")], Some(b"form"), web_policy(Mode::Cors));
    let (hop, landed) = (first.server.join().expect("first").remove(0), last.server.join().expect("last").remove(0));
    assert!(has(&hop, "origin: http://acde.local") && has(&hop, "body: form"), "{hop:?}");
    assert_eq!(landed[0], "GET /final HTTP/1.1", "303 turns a POST into a GET");
    assert!(has(&landed, "origin: null"), "a cross-origin hop after a cross-origin one: {landed:?}");
    assert!(!landed.iter().any(|l| l.starts_with("content-type")), "{landed:?}");
    let Event::Response { url, redirected, .. } = &events[0] else { panic!("{events:?}") };
    assert_eq!((url.as_str(), *redirected), (landing.as_str(), true));
}

#[test]
fn redirect_modes_error_and_manual_and_the_apps_own_origin_is_never_dialled() {
    let site = scripted(vec![reply("302 Found", &["access-control-allow-origin: *", "location: /next"], ""), reply("302 Found", &["location: /next"], "")]);
    let url = format!("http://127.0.0.1:{}/hop", site.port);
    let error = Policy { redirect: Redirect::Error, ..web_policy(Mode::Cors) };
    assert_eq!(web_fetch(url.clone(), "GET", &[], None, error), vec![Event::Error(BLOCKED.into())]);
    let manual = Policy { redirect: Redirect::Manual, ..web_policy(Mode::NoCors) };
    let events = web_fetch(url.clone(), "GET", &[], None, manual);
    assert!(
        matches!(&events[..], [Event::Response { status: 0, tainting: Tainting::OpaqueRedirect, headers, .. }, Event::End] if headers.is_empty()),
        "{events:?}"
    );
    site.server.join().expect("server");
    assert_eq!(web_fetch("http://acde.local/x".into(), "GET", &[], None, web_policy(Mode::Cors)), vec![Event::Error(BLOCKED.into())]);
}

#[test]
fn no_cors_sends_no_origin_on_a_get_and_shows_no_header() {
    let site = scripted(vec![reply("200 OK", &["content-type: text/javascript", "x-secret: 1"], "lib()")]);
    let events = web_fetch(format!("http://127.0.0.1:{}/lib.js", site.port), "GET", &[], None, web_policy(Mode::NoCors));
    let seen = site.server.join().expect("server").remove(0);
    assert!(!seen.iter().any(|l| l.starts_with("origin:")), "{seen:?}");
    let opaque =
        Event::Response { status: 0, status_text: String::new(), headers: Vec::new(), url: String::new(), redirected: false, tainting: Tainting::Opaque };
    assert_eq!(events, vec![opaque, Event::End], "status, headers, URL and body all stay in the runtime");
    let refused = web_fetch("http://127.0.0.1:1/".into(), "PUT", &[], None, web_policy(Mode::NoCors));
    assert_eq!(refused, vec![Event::Error(BLOCKED.into())]);
}

fn endless(kind: &'static str) -> (u16, std::thread::JoinHandle<usize>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut reader = std::io::BufReader::new(stream.try_clone().expect("clone"));
        let mut line = String::new();
        while reader.read_line(&mut line).is_ok_and(|read| read > 2) {
            line.clear();
        }
        let head = format!("HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\nconnection: close\r\n\r\n");
        stream.write_all(head.as_bytes()).expect("head");
        let chunk = vec![b' '; 64 << 10];
        let mut written = 0;
        while written < 1 << 30 && stream.write_all(&chunk).is_ok() {
            written += chunk.len();
        }
        written
    });
    (port, server)
}

#[test]
fn an_endless_no_cors_body_is_dropped_after_64_mib() {
    for (kind, destination) in [("application/octet-stream", ""), ("text/javascript", "script")] {
        let (port, server) = endless(kind);
        let policy = Policy { destination: Destination::asked(destination), ..web_policy(Mode::NoCors) };
        let events = web_fetch(format!("http://127.0.0.1:{port}/big"), "GET", &[], None, policy);
        let written = server.join().expect("server");
        assert!(matches!(&events[..], [Event::Error(_)]), "{kind}: {events:?}");
        assert!(written < (64 << 20) + (32 << 20), "{kind}: the server wrote {} MiB", written >> 20);
    }
}

#[test]
fn a_no_cors_request_that_went_to_another_origin_stays_opaque_when_redirected_home() {
    let home = scripted(vec![reply("200 OK", &["content-type: text/javascript"], "home()")]);
    let own = format!("http://127.0.0.1:{}", home.port);
    let away = scripted(vec![reply("302 Found", &[&format!("location: {own}/lib.js")], "")]);
    let policy = Policy { origin: Some(own.clone()), ..web_policy(Mode::NoCors) };
    let events = web_fetch(format!("http://127.0.0.1:{}/hop", away.port), "GET", &[], None, policy);
    away.server.join().expect("away");
    home.server.join().expect("home");
    assert!(matches!(events.first(), Some(Event::Response { tainting: Tainting::Opaque, .. })), "{events:?}");
}

#[test]
fn authorization_is_dropped_on_a_redirect_to_another_origin_and_kept_at_home() {
    let away = scripted(vec![reply("200 OK", &[], "away")]);
    let home =
        scripted(vec![reply("302 Found", &["location: /again"], ""), reply("302 Found", &[&format!("location: http://127.0.0.1:{}/there", away.port)], "")]);
    let own = format!("http://127.0.0.1:{}", home.port);
    let policy = Policy { origin: Some(own.clone()), ..web_policy(Mode::Navigate) };
    let events = web_fetch(format!("{own}/start"), "GET", &[("authorization", "Bearer J8PROBE")], None, policy);
    let home = home.server.join().expect("home");
    let away = away.server.join().expect("away");
    assert!(matches!(events.first(), Some(Event::Response { status: 200, .. })), "{events:?}");
    let carries = |request: &Vec<String>| request.iter().any(|line| line.starts_with("authorization:"));
    assert!(home.iter().all(carries), "{home:?}");
    assert!(!away.iter().any(carries), "{away:?}");
}

#[test]
fn a_public_origin_cannot_reach_a_private_address() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    listener.set_nonblocking(true).expect("nonblocking");
    let public = Policy { origin: Some("https://site.example".into()), reach: Space::Public, ..web_policy(Mode::NoCors) };
    for url in [
        format!("http://127.0.0.1:{port}/"),
        format!("http://localhost:{port}/"),
        format!("http://[::ffff:127.0.0.1]:{port}/"),
        "http://169.254.169.254/latest".into(),
    ] {
        assert_eq!(web_fetch(url.clone(), "GET", &[], None, public.clone()), vec![Event::Error(BLOCKED.into())], "{url}");
    }
    assert!(listener.accept().is_err(), "nothing connected");
    let (sender, events) = channel();
    let upgrade = Upgrade::new(Dial::Web { url: format!("ws://127.0.0.1:{port}/ws"), policy: public }, String::new(), vec![], vec![]).expect("valid");
    let client = unproxied();
    client.upgrade(upgrade, sender);
    assert_eq!(next(&events), Event::Error(BLOCKED.into()));
    assert!(matches!(next(&events), Event::Close { code: 1006, .. }));
    assert!(listener.accept().is_err(), "no websocket connected");
}

#[test]
fn a_websocket_never_dials_an_origin_the_runtime_serves() {
    let (sender, events) = channel();
    let upgrade =
        Upgrade::new(Dial::Web { url: "ws://acde.local/socket".into(), policy: web_policy(Mode::Cors) }, String::new(), vec![], vec![]).expect("valid");
    let client = unproxied();
    client.upgrade(upgrade, sender);
    assert_eq!(next(&events), Event::Error(BLOCKED.into()), "the app's own origin is refused for a websocket too");
}

fn handshake_seen() -> (u16, std::thread::JoinHandle<Vec<String>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        let mut reader = std::io::BufReader::new(stream.try_clone().expect("clone"));
        let mut lines = Vec::new();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).expect("request line");
            let line = line.trim_end().to_owned();
            if line.is_empty() {
                break;
            }
            let lowered = line.split_once(':').filter(|_| !lines.is_empty()).map(|(name, value)| format!("{}:{value}", name.to_ascii_lowercase()));
            lines.push(lowered.unwrap_or(line));
        }
        let key = lines.iter().find_map(|l| l.strip_prefix("sec-websocket-key: ")).expect("key");
        let accept = ntex::ws::hash_key(key.as_bytes()).expect("key");
        let answer = format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n");
        stream.write_all(answer.as_bytes()).expect("handshake");
        lines
    });
    (port, server)
}

#[test]
fn a_websocket_carries_the_runtimes_origin_not_the_pages() {
    let (port, server) = handshake_seen();
    let headers = vec![vec!["Origin".to_owned(), "https://forged.example".to_owned()], vec!["Cookie".to_owned(), "a=1".to_owned()]];
    let upgrade =
        Upgrade::new(Dial::Web { url: format!("ws://127.0.0.1:{port}/ws"), policy: web_policy(Mode::Cors) }, String::new(), headers, vec![]).expect("valid");
    let (sender, events) = channel();
    let client = unproxied();
    client.upgrade(upgrade, sender);
    assert!(matches!(next(&events), Event::Open { .. }));
    let seen = server.join().expect("server");
    assert!(has(&seen, "origin: http://acde.local"), "{seen:?}");
    assert!(!seen.iter().any(|l| l.contains("forged") || l.starts_with("cookie")), "{seen:?}");
}

#[test]
fn a_websocket_to_the_network_carries_no_header_the_page_chose() {
    let (port, server) = handshake_seen();
    let page = [("Authorization", "Bearer J8PROBE"), ("X-CSRF-Token", "J8PROBE"), ("X-Custom", "J8PROBE"), ("User-Agent", "J8PROBE")];
    let headers = page.iter().map(|(name, value)| vec![name.to_string(), value.to_string()]).collect();
    let upgrade =
        Upgrade::new(Dial::Web { url: format!("ws://127.0.0.1:{port}/ws"), policy: web_policy(Mode::Cors) }, String::new(), headers, vec!["chat".into()])
            .expect("valid");
    let (sender, events) = channel();
    let client = unproxied();
    client.upgrade(upgrade, sender);
    _ = next(&events);
    let seen = server.join().expect("server");
    assert!(!seen.iter().any(|l| l.contains("J8PROBE")), "{seen:?}");
    assert!(has(&seen, "origin: http://acde.local") && has(&seen, "sec-websocket-protocol: chat"), "{seen:?}");
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

fn package() -> Served {
    Served::new("http://acde.local", |url: &url::Url| {
        let file = |body: &[u8], kind: &str| Found::File { body: body.to_vec(), kind: kind.into() };
        match url.path() {
            "/lib.js" => file(b"globalThis.ran = 1", "text/javascript"),
            "/a.png" => file(PNG, "image/png"),
            "/look.css" => file(b"p { color: red }", "text/css"),
            "/data.json" => file(br#"{"secret": "J8PROBE"}"#, "application/json"),
            "/dir" => Found::Moved(url.join("/dir/").expect("a folder URL")),
            "/dir/" => file(b"<p>index</p>", "text/html"),
            _ => Found::Missing,
        }
    })
}

fn from_opaque(mode: Mode, destination: &str) -> Policy {
    Policy { origin: None, destination: Destination::asked(destination), reach: Space::Public, served: Some(package()), ..web_policy(mode) }
}

fn sealed_as(events: &[Event]) -> Option<(Destination, Vec<u8>)> {
    match events {
        [Event::Response { status: 0, tainting: Tainting::Opaque, headers, url, .. }, Event::Sealed { body, destination, .. }, Event::End]
            if headers.is_empty() && url.is_empty() =>
        {
            Some((*destination, body.clone()))
        }
        _ => None,
    }
}

#[test]
fn an_opaque_document_gets_the_apps_package_only_as_sealed_no_cors_bodies() {
    let get = |path: &str, policy: Policy| web_fetch(format!("http://acde.local{path}"), "GET", &[], None, policy);
    let script = get("/lib.js", from_opaque(Mode::NoCors, "script"));
    assert_eq!(sealed_as(&script), Some((Destination::Script, b"globalThis.ran = 1".to_vec())), "{script:?}");
    let image = get("/a.png", from_opaque(Mode::NoCors, "image"));
    assert_eq!(sealed_as(&image), Some((Destination::Image, PNG.to_vec())), "{image:?}");
    let sheet = get("/look.css", from_opaque(Mode::NoCors, "style"));
    assert_eq!(sealed_as(&sheet), Some((Destination::Style, b"p { color: red }".to_vec())), "{sheet:?}");
    for (path, policy, why) in [
        ("/data.json", from_opaque(Mode::Cors, ""), "a CORS read: the package sends no Access-Control-Allow-Origin"),
        ("/lib.js", from_opaque(Mode::Cors, "script"), "a module script is a CORS read too"),
        ("/data.json", from_opaque(Mode::SameOrigin, ""), "another origin"),
        ("/data.json", from_opaque(Mode::NoCors, "script"), "ORB: JSON is no script"),
        ("/data.json", from_opaque(Mode::NoCors, ""), "ORB: JSON is never handed over opaque"),
        ("/missing.js", from_opaque(Mode::NoCors, "script"), "a missing script"),
        ("/dir", from_opaque(Mode::NoCors, "script"), "a folder's page is no script"),
    ] {
        assert_eq!(get(path, policy), vec![Event::Error(BLOCKED.into())], "{path}: {why}");
    }
    let preflighted = web_fetch("http://acde.local/data.json".into(), "GET", &[("x-asked", "1")], None, from_opaque(Mode::Cors, ""));
    assert_eq!(preflighted, vec![Event::Error(BLOCKED.into())], "the package answers no preflight");
}

#[test]
fn the_apps_own_origin_reads_its_package_and_follows_a_folder_to_its_page() {
    let own = || Policy { served: Some(package()), ..web_policy(Mode::Cors) };
    let events = web_fetch("http://acde.local/dir".into(), "GET", &[], None, own());
    let [Event::Response { status: 200, url, redirected: true, tainting: Tainting::Basic, headers, .. }, Event::Chunk(body), Event::End] = &events[..] else {
        panic!("{events:?}")
    };
    assert_eq!((url.as_str(), body.as_slice()), ("http://acde.local/dir/", &b"<p>index</p>"[..]));
    assert!(headers.contains(&("content-type".into(), "text/html".into())), "{headers:?}");
    let head = web_fetch("http://acde.local/lib.js".into(), "HEAD", &[], None, own());
    assert!(matches!(&head[..], [Event::Response { status: 200, .. }, Event::End]), "{head:?}");
    let missing = web_fetch("http://acde.local/nothing".into(), "GET", &[], None, own());
    assert!(matches!(&missing[..], [Event::Response { status: 404, .. }, Event::End]), "{missing:?}");
    let put = web_fetch("http://acde.local/lib.js".into(), "PUT", &[], None, own());
    assert!(matches!(&put[..], [Event::Response { status: 405, .. }, Event::End]), "{put:?}");
}

#[test]
fn the_package_answers_only_http_requests_to_its_own_origin() {
    let served = Policy { served: Some(package()), ..web_policy(Mode::NoCors) };
    let (sender, events) = channel();
    let upgrade = Upgrade::new(Dial::Web { url: "ws://acde.local/socket".into(), policy: served }, String::new(), vec![], vec![]).expect("valid");
    let client = unproxied();
    client.upgrade(upgrade, sender);
    assert_eq!(next(&events), Event::Error(BLOCKED.into()), "no websocket reaches the package");
}
