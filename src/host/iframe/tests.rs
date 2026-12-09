use std::io::{BufRead, BufReader, Write};

use super::document::{Document, Load};
use super::link::{self, Letter, addressed};
use crate::host::binding::Value;
use crate::host::origin::{self, Authority, Origin, Realm, Sandbox};
use crate::model::Event;
use crate::render::Resource;

fn site(reply: impl FnOnce(u16) -> String + Send + 'static) -> (u16, std::thread::JoinHandle<String>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let (mut head, mut line) = (String::new(), String::new());
        while reader.read_line(&mut line).expect("read") > 2 {
            head.push_str(&line.to_ascii_lowercase());
            line.clear();
        }
        let mut stream = stream;
        stream.write_all(reply(port).as_bytes()).expect("write");
        head
    });
    (port, server)
}

fn window(url: &str) -> Realm {
    Realm::window(&serde_json::json!({ "kind": "window", "url": url }))
}

fn load(parent: &Realm, url: &str, srcdoc: Option<&str>) -> Load {
    Load { url: url.into(), srcdoc: srcdoc.map(str::to_owned), initiator: Authority::of(parent), user_agent: None }
}

fn linked(frame: u32, depth: u32, child: origin::Held, load: Load) -> std::sync::Arc<link::Link> {
    let step = load.begin(&child);
    link::Link::new(frame, depth, child, load, step)
}

fn framed(parent: &Realm, sandbox: Option<Sandbox>, url: &str, srcdoc: Option<&str>) -> (Document, Vec<Resource>, Origin) {
    let child = parent.frame(sandbox).held();
    let client = crate::runtime::FetchClient::default();
    let document = load(parent, url, srcdoc).run(&child, &client);
    let roots = vec![Resource { prefix: "/".into(), dirs: vec!["/tmp/j8probe/app".into()] }];
    let resources = crate::host::j8web::entitled::Entitled::frame(origin::read(&child).origin(), roots).resources;
    (document, resources, origin::read(&child).origin().clone())
}

#[test]
fn a_frame_takes_the_origin_of_the_url_its_redirects_land_on() {
    let (last, landed) = site(|_| "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: 8\r\nconnection: close\r\n\r\n<p>b</p>".into());
    let (first, asked) =
        site(move |_| format!("HTTP/1.1 302 Found\r\nlocation: http://127.0.0.1:{last}/doc\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"));
    let parent = window("http://acde.local/index.html");
    let url = format!("http://127.0.0.1:{first}/start");
    let (document, resources, child) = framed(&parent, None, &url, None);
    asked.join().expect("first");
    landed.join().expect("last");
    let Document::Fetched { url: at, status, bytes, .. } = document else { panic!("a fetched document, got {document:?}") };
    assert_eq!((at.as_str(), status, bytes.as_slice()), (format!("http://127.0.0.1:{last}/doc").as_str(), 200, &b"<p>b</p>"[..]));
    assert_eq!(child, Origin::Tuple(format!("http://127.0.0.1:{last}")), "the frame's origin is the one its document landed on, not the src's");
    assert_ne!(child, Origin::of_url(&url, &[]));
    assert!(resources.is_empty(), "a frame of another origin gets none of the app's resource folders");
}

#[test]
fn a_sandbox_without_allow_same_origin_keeps_the_frame_opaque() {
    let parent = window("http://acde.local/index.html");
    let (document, resources, child) = framed(&parent, Some(Sandbox::parse(["allow-scripts"])), "", Some("<p>x</p>"));
    assert_eq!(document, Document::Inline { url: String::new(), text: "<p>x</p>".into() });
    assert!(child.is_opaque() && resources.is_empty());
    let (_, resources, child) = framed(&parent, Some(Sandbox::parse(["allow-scripts", "allow-same-origin"])), "http://acde.local/a.html", Some("<p>x</p>"));
    assert_eq!(child, Origin::home(), "srcdoc inherits the parent's origin");
    assert_eq!(resources.len(), 1, "a frame of the app's own origin keeps the app's resources");
}

#[test]
fn about_blank_inherits_and_data_is_opaque() {
    let parent = window("http://acde.local/index.html");
    let (document, _, child) = framed(&parent, None, "about:blank", None);
    assert_eq!((document, child), (Document::Inline { url: "about:blank".into(), text: String::new() }, Origin::home()));
    let (document, resources, child) = framed(&parent, None, "data:text/html,<p>x</p>", None);
    assert_eq!(document, Document::Page { url: "data:text/html,<p>x</p>".into() });
    assert!(child.is_opaque() && resources.is_empty());
}

#[test]
fn a_page_of_another_origin_cannot_frame_the_apps_pages_or_private_addresses() {
    let remote = window("https://example.com/");
    let (document, resources, child) = framed(&remote, None, "http://acde.local/secret.html", None);
    assert!(matches!(document, Document::Failed { .. }), "{document:?}");
    assert!(child.is_opaque() && resources.is_empty());
    let (document, _, child) = framed(&remote, None, "blob:http://acde.local/1234", None);
    assert!(matches!(document, Document::Failed { .. }) && child.is_opaque(), "{document:?}");
    let (document, _, child) = framed(&remote, None, "http://127.0.0.1:9/", None);
    assert!(matches!(document, Document::Failed { .. }) && child.is_opaque(), "{document:?}");
    let home = window("http://acde.local/index.html");
    let (document, resources, child) = framed(&home, None, "http://acde.local/page.html", None);
    assert_eq!((document, child, resources.len()), (Document::Page { url: "http://acde.local/page.html".into() }, Origin::home(), 1));
}

fn navigated(app: &Realm, by: Option<(&str, &str)>, url: &str) -> Option<Document> {
    const ELEMENT: u32 = 7;
    if let Some((page, wanted)) = by {
        let (listener, got) = heard();
        origin::adopt(app.clone().held());
        link::listen_frames(Some(listener));
        let child = window(page).held();
        let frame = linked(1, 1, child.clone(), load(app, page, None));
        link::listen_frames(None);
        origin::adopt(child);
        link::enter(frame.clone());
        link::to_parent(asked("navigate", wanted), None);
        link::clear();
        super::remember(ELEMENT, &frame);
        if got.lock().expect("lock").is_empty() {
            origin::clear();
            return None;
        }
    }
    origin::adopt(app.clone().held());
    let initiator = super::initiator(ELEMENT, app);
    origin::clear();
    let child = app.frame(None).held();
    let client = crate::runtime::FetchClient::default();
    let mut opened = load(app, url, None);
    opened.initiator = initiator;
    Some(opened.run(&child, &client))
}

#[test]
fn a_frame_that_navigates_itself_has_its_own_authority_not_its_parents() {
    let app = window("http://acde.local/index.html");
    let remote = "https://remote.example/";
    let (port, _unasked) = site(|_| "HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".into());
    let private = format!("http://127.0.0.1:{port}/");
    assert_eq!(navigated(&app, Some((remote, &private)), &private), None, "the parent is never asked to send a remote frame to this machine");
    assert_eq!(navigated(&app, Some((remote, "http://acde.local/secret.html")), "http://acde.local/secret.html"), None);
    let swapped = navigated(&app, Some((remote, "https://example.com/")), &private);
    assert!(matches!(swapped, Some(Document::Failed { .. })), "the reopened frame keeps the remote frame's authority: {swapped:?}");
    let swapped = navigated(&app, Some((remote, "https://example.com/")), "http://acde.local/secret.html");
    assert!(matches!(swapped, Some(Document::Failed { .. })), "{swapped:?}");
    let (port, server) = site(|_| "HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".into());
    let document = navigated(&app, None, &format!("http://127.0.0.1:{port}/"));
    assert!(matches!(document, Some(Document::Fetched { status: 200, .. })), "the app page navigating its frame keeps its authority: {document:?}");
    server.join().expect("server");
    let document = navigated(&app, None, "http://acde.local/page.html");
    assert_eq!(document, Some(Document::Page { url: "http://acde.local/page.html".into() }));
}

fn heard() -> (crate::host::binding::Callback, std::sync::Arc<std::sync::Mutex<Vec<Vec<Value>>>>) {
    let got = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let kept = got.clone();
    let listener = crate::host::binding::Callback::new(
        move |delivery| {
            kept.lock().expect("lock").extend((delivery.make)());
            true
        },
        || true,
        || {},
    );
    (listener, got)
}

fn asked(kind: &str, url: &str) -> Letter {
    Letter { kind: kind.into(), target: "*".into(), data: Some(url.as_bytes().to_vec()) }
}

#[test]
fn a_frame_asking_its_ancestors_to_navigate_has_only_its_own_authority() {
    let app = window("http://acde.local/index.html");
    let (listener, got) = heard();
    origin::adopt(app.clone().held());
    link::listen_frames(Some(listener));
    let middle = linked(1, 1, app.clone().held(), load(&app, "http://acde.local/m.html", None));
    link::listen_frames(None);
    let grandchild = window("https://remote.example/");
    origin::adopt(grandchild.clone().held());
    let below = linked(2, 2, grandchild.clone().held(), load(&app, "https://remote.example/", None));
    link::enter(middle.clone());
    for (kind, url) in [
        ("top", "http://127.0.0.1:8080/"),
        ("parent", "http://acde.local/secret.html"),
        ("open", "http://acde.local/secret.html"),
        ("top", "http://192.168.1.1/"),
    ] {
        link::to_parent(asked(kind, url), None);
    }
    assert!(got.lock().expect("lock").is_empty(), "a remote page cannot send its ancestors to this machine or the app's pages");
    link::to_parent(asked("parent", "https://example.com/next"), None);
    assert_eq!(got.lock().expect("lock").len(), 1, "a public address it may go to is passed on");
    middle.take_ancestor();
    link::enter(below.clone());
    link::to_parent(asked("parent", "https://example.com/next"), None);
    let relayed = super::relayed([&*below]);
    origin::adopt(app.clone().held());
    link::enter(middle.clone());
    link::to_parent(asked("navigate", "http://acde.local/secret.html"), relayed.as_ref());
    assert_eq!(got.lock().expect("lock").len(), 1, "a relay for a remote frame has no more authority than that frame");
    link::to_parent(asked("navigate", "http://acde.local/next.html"), None);
    assert_eq!(got.lock().expect("lock").len(), 2, "the app frame navigating on its own keeps its authority");
    link::clear();
    origin::clear();
}

fn as_text(value: &Value) -> &str {
    match value {
        Value::String(text) => text,
        _ => panic!("a string"),
    }
}

#[test]
fn a_letter_carries_its_senders_origin_whatever_the_page_claims() {
    let parent = window("http://acde.local/index.html").held();
    let child = window("https://evil.example/").held();
    origin::adopt(child);
    let forged = Letter { kind: "message".into(), target: "https://bank.example".into(), data: None };
    assert!(addressed(forged, &parent).is_none(), "a target origin that is not the receiver's is not delivered");
    let any = Letter { kind: "message".into(), target: "*".into(), data: None };
    let sent = addressed(any, &parent).expect("delivered");
    assert_eq!(as_text(&sent[1]), "https://evil.example", "the origin comes from the sender's realm");
    let named = Letter { kind: "message".into(), target: "http://acde.local/any".into(), data: None };
    assert!(addressed(named, &parent).is_some());
    let own = Letter { kind: "message".into(), target: "/".into(), data: None };
    assert!(addressed(own, &parent).is_none(), "'/' is the sender's own origin");
    origin::clear();
}

#[test]
fn a_letter_sent_before_the_frame_loads_is_checked_against_the_origin_it_settles_to() {
    let home = window("http://acde.local/index.html");
    origin::adopt(home.clone().held());
    let child = home.frame(None).held();
    let frame = linked(1, 1, child.clone(), load(&home, "http://acde.local/a.html", None));
    for target in ["/", "https://other.example", "http://acde.local/a.html"] {
        frame.to_child(Letter { kind: "message".into(), target: target.into(), data: None });
    }
    origin::settle(&child, Origin::home());
    let got = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let kept = got.clone();
    let listener = crate::host::binding::Callback::new(
        move |delivery| {
            kept.lock().expect("lock").extend((delivery.make)());
            true
        },
        || true,
        || {},
    );
    link::enter(frame);
    link::listen_parent(listener);
    link::clear();
    origin::clear();
    let got = got.lock().expect("lock");
    assert_eq!(got.len(), 2, "the letter for another origin is dropped, the others wait for the document");
    assert!(got.iter().all(|letter| as_text(&letter[1]) == "http://acde.local"));
}

fn pointer(kind: &'static str, x: f64) -> Event {
    Event { kind: kind.into(), x: Some(x), y: Some(x), button: Some(0), ..Default::default() }
}

#[test]
fn a_frame_gets_only_input_its_window_received_and_each_once() {
    super::pumped(&[]);
    assert!(super::genuine(&pointer("pointerdown", 5.0)).is_none(), "a page cannot make up input for a frame");
    super::pumped(&[pointer("pointerdown", 40.0), pointer("pointerup", 41.0), Event { kind: "resize".into(), ..Default::default() }]);
    let taken = super::genuine(&pointer("pointerdown", 900.0)).expect("the pumped press");
    assert_eq!(taken.x, Some(40.0), "the window's coordinates, not the page's");
    assert!(super::genuine(&pointer("pointerdown", 40.0)).is_none(), "each received input is forwarded at most once");
    assert!(super::genuine(&Event { kind: "resize".into(), ..Default::default() }).is_none());
    super::pumped(&[]);
    super::pumped(&[]);
    assert!(super::genuine(&pointer("pointerup", 41.0)).is_none(), "input not forwarded soon after it arrived expires");
}
