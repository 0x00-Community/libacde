use std::io::{BufRead, Write};
use std::net::{IpAddr, TcpListener};
use std::time::Duration;

use super::*;
use crate::runtime::proxy::{Endpoint, Fixed, Hop};

fn proxied() -> proxy::Shared {
    std::sync::Arc::new(Fixed(vec![Hop::Http(Endpoint { host: "proxy.example".into(), port: 3128 })]))
}

fn policy(reach: Space) -> Policy {
    Policy {
        origin: Some("http://acde.local".into()),
        mode: Mode::Cors,
        destination: Destination::Empty,
        credentials: false,
        redirect: Redirect::Follow,
        reach,
        tainted: false,
        unreachable: vec!["http://acde.local".into()],
        served: None,
        share: Share::default(),
        consumer: None,
    }
}

fn connected(url: &str, reach: Space) -> Result<Option<web::Pinned>, Stop> {
    let url = url::Url::parse(url).expect("a URL");
    let proxies = proxied();
    crate::runtime::rt::block_on(crate::runtime::rt::local(move || async move { web::connect(&url, &policy(reach), &proxies).await }))
        .flatten()
        .expect("the executor")
}

#[test]
fn a_localhost_name_is_dialled_directly_on_this_machine_whatever_the_reach() {
    for url in ["http://app.localhost:9/", "http://localhost:9/", "https://a.b.LOCALHOST.:9/"] {
        let pinned = connected(url, Space::Local).unwrap_or_else(|_| panic!("{url}: refused")).unwrap_or_else(|| panic!("{url}: dialled by name"));
        assert_eq!(pinned.hops, [Hop::Direct], "{url}: never through a proxy");
        let addresses: Vec<IpAddr> = pinned.targets.iter().map(|target| target.pinned.expect("pinned")).collect();
        assert!(!addresses.is_empty() && addresses.iter().all(IpAddr::is_loopback), "{url}: {addresses:?}");
        for reach in [Space::Private, Space::Public] {
            assert!(connected(url, reach).is_err(), "{url}: a {reach:?} document does not reach this machine");
        }
    }
    assert!(matches!(connected("http://example.test:9/", Space::Local), Ok(None)), "other names at Local reach are still dialled by name");
}

fn serve_once(listener: TcpListener, answer: &'static str) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        listener.set_nonblocking(true).expect("nonblocking");
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(_) if std::time::Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                Err(_) => return,
            }
        };
        stream.set_nonblocking(false).expect("blocking");
        let mut reader = std::io::BufReader::new(stream.try_clone().expect("clone"));
        let mut line = String::new();
        while reader.read_line(&mut line).is_ok_and(|read| read > 2) {
            line.clear();
        }
        let reply = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}", answer.len());
        _ = stream.write_all(reply.as_bytes());
    })
}

fn fetched(url: String) -> Vec<Event> {
    let exchange = Exchange::new(
        Dial::Web { policy: Policy { origin: Some(url::Url::parse(&url).expect("a URL").origin().ascii_serialization()), ..policy(Space::Local) }, url },
        "GET".into(),
        String::new(),
        Vec::new(),
        None,
    )
    .expect("a request");
    let (sender, events) = async_channel::bounded(8);
    let client = FetchClient::with_proxies(proxied());
    client.exchange(exchange, sender);
    let mut all = Vec::new();
    loop {
        let receiver = events.clone();
        let next =
            crate::runtime::rt::block_on(crate::runtime::rt::local(move || async move { ntex::time::timeout(Duration::from_secs(10), receiver.recv()).await }));
        let Some(Ok(Ok(event))) = next.flatten() else { break };
        let last = matches!(event, Event::End | Event::Error(_));
        all.push(event);
        if last {
            break;
        }
    }
    all
}

#[test]
fn a_local_document_reaches_a_localhost_server_on_either_loopback() {
    for (bind, answer) in [("127.0.0.1:0", "v4"), ("[::1]:0", "v6")] {
        let Ok(listener) = TcpListener::bind(bind) else { continue };
        let port = listener.local_addr().expect("address").port();
        let server = serve_once(listener, answer);
        let events = fetched(format!("http://localhost:{port}/"));
        server.join().expect("the server");
        let body: Vec<u8> = events.iter().filter_map(|event| if let Event::Chunk(data) = event { Some(data.clone()) } else { None }).flatten().collect();
        assert_eq!(body, answer.as_bytes(), "{bind}: {events:?}");
    }
}
