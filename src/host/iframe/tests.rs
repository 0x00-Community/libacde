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
    Realm::at(url)
}

fn load(parent: &Realm, url: &str, srcdoc: Option<&str>) -> Load {
    Load {
        url: url.into(),
        srcdoc: srcdoc.map(str::to_owned),
        initiator: Authority::of(parent),
        user_agent: None,
        package: Vec::new(),
        ancestors: vec![parent.clone().held()],
        share: crate::runtime::FetchShare::default(),
    }
}

struct Package(std::path::PathBuf);

impl Package {
    fn new(name: &str) -> Self {
        let root = std::path::PathBuf::from(format!("/tmp/j8probe/or/frame-{name}-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("jz/sub")).expect("folder");
        std::fs::write(root.join("jz/sb.html"), "<p>sandboxed</p>").expect("file");
        std::fs::write(root.join("jz/sub/index.html"), "<p>sub</p>").expect("file");
        Self(root)
    }

    fn roots(&self) -> Vec<Resource> {
        vec![Resource { prefix: "/".into(), dirs: vec![format!("{}/", self.0.display())] }]
    }

    fn load(&self, parent: &Realm, url: &str) -> Load {
        Load { package: self.roots(), ..load(parent, url, None) }
    }
}

impl Drop for Package {
    fn drop(&mut self) {
        _ = std::fs::remove_dir_all(&self.0);
    }
}

fn opened(parent: &Realm, sandbox: Option<Sandbox>, load: Load) -> (Document, Realm) {
    let child = parent.frame(sandbox).held();
    let document = load.run(&child, &crate::runtime::FetchClient::default());
    (document, origin::read(&child))
}

#[test]
fn a_sandboxed_frame_of_an_app_page_loads_it_on_the_parents_authority_with_an_opaque_origin() {
    let package = Package::new("sandboxed");
    let app = window("http://acde.local/jz/index.html");
    let scripts = || Some(Sandbox::parse(["allow-scripts"]));
    let (document, child) = opened(&app, scripts(), package.load(&app, "http://acde.local/jz/sb.html"));
    let Document::Fetched { url, status, kind, bytes, .. } = document else { panic!("the document from the app's package, got {document:?}") };
    assert_eq!((url.as_str(), status, kind.as_deref(), bytes.as_slice()), ("http://acde.local/jz/sb.html", 200, Some("text/html"), &b"<p>sandboxed</p>"[..]));
    assert!(child.origin().is_opaque() && !child.is_app_owned() && child.is_from_app(), "{child:?}");
    let entitled = crate::host::j8web::entitled::Entitled::frame(child.origin(), child.is_from_app(), package.roots());
    assert!(entitled.resources.is_empty() && entitled.package.len() == 1, "no readable roots, the package for no-cors requests");
    let (document, child) = opened(&app, scripts(), package.load(&app, "http://acde.local/jz/sub"));
    assert!(matches!(&document, Document::Fetched { url, bytes, .. } if url == "http://acde.local/jz/sub/" && bytes == b"<p>sub</p>"), "{document:?}");
    assert!(child.origin().is_opaque());
    let (document, child) = opened(&app, scripts(), package.load(&app, "http://acde.local/jz/served-by-the-backend"));
    assert!(matches!(document, Document::Failed { .. }), "an opaque frame does not reach the app's backend: {document:?}");
    assert!(child.origin().is_opaque());
    let (document, child) = opened(&app, None, package.load(&app, "http://acde.local/jz/sb.html"));
    assert!(matches!(&document, Document::Fetched { bytes, .. } if bytes == b"<p>sandboxed</p>"), "{document:?}");
    assert_eq!(child.origin(), &Origin::home());
    let (document, child) = opened(&app, None, package.load(&app, "http://acde.local/jz/served-by-the-backend"));
    assert_eq!((document, child.origin()), (Document::Page { url: "http://acde.local/jz/served-by-the-backend".into() }, &Origin::home()));
}

#[test]
fn a_sandboxed_app_frame_may_open_the_apps_pages_but_a_remote_frame_may_not() {
    let package = Package::new("nested");
    let app = window("http://acde.local/jz/index.html");
    let sandboxed = app.frame(Some(Sandbox::parse(["allow-scripts"]))).with_origin(Origin::home(), true);
    let (document, child) = opened(&sandboxed, None, package.load(&sandboxed, "http://acde.local/jz/sb.html"));
    assert!(matches!(&document, Document::Fetched { bytes, .. } if bytes == b"<p>sandboxed</p>"), "{document:?}");
    assert!(child.origin().is_opaque() && child.is_from_app(), "the sandbox carries over: {child:?}");
    assert!(Authority::of(&sandboxed).may_go_to("http://acde.local/jz/other.html"), "it may ask to go to another of the app's pages");
    let (document, child) = opened(&sandboxed, None, Load { srcdoc: Some("<p>x</p>".into()), ..package.load(&sandboxed, "") });
    assert!(matches!(document, Document::Inline { .. }) && child.origin().is_opaque() && child.is_from_app());
    let remote = window("https://example.com/");
    let (document, child) = opened(&remote, None, package.load(&remote, "http://acde.local/jz/sb.html"));
    assert!(matches!(document, Document::Failed { .. }) && !child.is_from_app(), "{document:?}");
    assert!(!Authority::of(&remote).may_go_to("http://acde.local/jz/sb.html"));
    let met = Authority::of(&sandboxed).meet(Some(&Authority::of(&remote)));
    assert!(!met.is_from_app(), "a relay through a remote frame loses the app's say");
}

#[test]
fn a_frame_that_fails_to_load_shows_nothing_the_runtime_saw() {
    let (port, server) =
        site(|_| "HTTP/1.1 302 Found\r\nlocation: ftp://j8probe-location.internal/secret\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".into());
    let app = window("http://acde.local/");
    let (document, _) = opened(&app, None, load(&app, &format!("http://127.0.0.1:{port}/"), None));
    server.join().expect("server");
    let Document::Failed { error, .. } = document else { panic!("a failed load: {document:?}") };
    assert!(!error.contains("j8probe"), "the redirect target stays in the runtime: {error}");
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
    let realm = origin::read(&child);
    let resources = crate::host::j8web::entitled::Entitled::frame(realm.origin(), realm.is_from_app(), roots).resources;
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

#[test]
fn a_sandboxed_frame_navigates_only_itself_unless_its_sandbox_says_more() {
    let app = window("http://acde.local/index.html");
    let asks = |tokens: &[&str], kind: &str, url: &str| {
        let (listener, got) = heard();
        origin::adopt(app.clone().held());
        link::listen_frames(Some(listener));
        let child = app.frame(Some(Sandbox::parse(tokens.iter().copied()))).with_origin(Origin::home(), true);
        let frame = linked(1, 1, child.clone().held(), load(&app, "http://acde.local/sb.html", None));
        link::listen_frames(None);
        origin::adopt(child.held());
        link::enter(frame);
        link::to_parent(asked(kind, url), None);
        link::clear();
        origin::clear();
        let passed = !got.lock().expect("lock").is_empty();
        passed
    };
    let page = "http://acde.local/other.html";
    assert!(asks(&["allow-scripts"], "navigate", page), "a sandboxed app frame may go to another of the app's pages itself");
    for kind in ["top", "parent", "open"] {
        assert!(!asks(&["allow-scripts"], kind, page), "{kind} without its sandbox flag");
        assert!(!asks(&["allow-scripts"], kind, "https://example.com/"), "{kind} elsewhere without its sandbox flag");
    }
    assert!(asks(&["allow-scripts", "allow-top-navigation"], "top", page));
    assert!(asks(&["allow-scripts", "allow-top-navigation"], "parent", page), "the parent of a frame one deep is the top");
    assert!(asks(&["allow-scripts", "allow-popups"], "open", page));
}

#[test]
fn a_data_frame_of_the_app_may_open_the_apps_pages_at_the_apps_origin() {
    let app = window("http://acde.local/index.html");
    let data = app.frame(None).with_origin(Origin::opaque(), true);
    let (document, child) = opened(&data, None, load(&data, "http://acde.local/page.html", None));
    assert_eq!((document, child.origin()), (Document::Page { url: "http://acde.local/page.html".into() }, &Origin::home()));
    let remote = app.frame(None).with_origin(Origin::opaque(), false);
    let (document, _) = opened(&remote, None, load(&remote, "http://acde.local/page.html", None));
    assert!(matches!(document, Document::Failed { .. }), "an opaque document from the network may not: {document:?}");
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
    origin::settle(&child, Origin::home(), true);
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
    assert!(super::genuine(&pointer("pointerdown", 5.0), 1).is_none(), "a page cannot make up input for a frame");
    super::record(&[pointer("pointerdown", 40.0), pointer("pointerup", 41.0), Event { kind: "resize".into(), ..Default::default() }], |_| Some(1));
    let taken = super::genuine(&pointer("pointerdown", 900.0), 1).expect("the pumped press");
    assert_eq!(taken.x, Some(40.0), "the window's coordinates, not the page's");
    assert!(super::genuine(&pointer("pointerdown", 40.0), 1).is_none(), "each received input is forwarded at most once");
    assert!(super::genuine(&Event { kind: "resize".into(), ..Default::default() }, 1).is_none());
    super::pumped(&[]);
    super::pumped(&[]);
    assert!(super::genuine(&pointer("pointerup", 41.0), 1).is_none(), "input not forwarded soon after it arrived expires");
}

#[test]
fn a_press_reaches_only_the_frame_rust_found_under_it() {
    super::record(&[pointer("pointerdown", 40.0), pointer("pointerdown", 60.0)], |event| (event.x == Some(40.0)).then_some(1));
    assert!(super::genuine(&pointer("pointerdown", 40.0), 2).is_none(), "a press on frame 1 is not relayed to frame 2");
    assert!(super::genuine(&pointer("pointerdown", 60.0), 2).is_none(), "nor one that landed on the parent, its overlays included");
    assert!(super::genuine(&pointer("pointerdown", 40.0), 1).is_some());
    super::pumped(&[]);
    super::pumped(&[]);
}

fn framed_with(parent: &Realm, headers: &'static str) -> Document {
    let (port, server) =
        site(move |_| format!("HTTP/1.1 200 OK\r\ncontent-type: text/html\r\n{headers}content-length: 8\r\nconnection: close\r\n\r\n<p>f</p>"));
    let (document, _, _) = framed(parent, None, &format!("http://127.0.0.1:{port}/f"), None);
    server.join().expect("server");
    document
}

#[test]
fn a_document_that_forbids_this_embedding_is_not_shown_in_the_frame() {
    let app = window("http://acde.local/index.html");
    let refused = [
        "x-frame-options: DENY\r\n",
        "x-frame-options: sameorigin\r\n",
        "x-frame-options: SAMEORIGIN, DENY\r\n",
        "x-frame-options: allowall\r\nx-frame-options: other\r\n",
        "content-security-policy: frame-ancestors 'none'\r\n",
        "content-security-policy: frame-ancestors 'self'\r\n",
        "content-security-policy: frame-ancestors https:\r\n",
        "content-security-policy: frame-ancestors http://*.acde.local\r\n",
        "content-security-policy: frame-ancestors *\r\ncontent-security-policy: frame-ancestors https://example.com\r\n",
        "content-security-policy: default-src *, FRAME-ANCESTORS https://example.com\r\nx-frame-options: allowall\r\n",
    ];
    for headers in refused {
        let document = framed_with(&app, headers);
        assert!(matches!(document, Document::Failed { .. }), "{headers:?} keeps it out of the app's frame: {document:?}");
    }
    let shown = [
        "",
        "x-frame-options: allowall\r\n",
        "x-frame-options: invalid, also-invalid\r\n",
        "x-frame-options: DENY\r\ncontent-security-policy: frame-ancestors http://acde.local\r\n",
        "content-security-policy: frame-ancestors *\r\n",
        "content-security-policy: frame-ancestors http:\r\n",
        "content-security-policy: frame-ancestors 'none' acde.local:80\r\n",
        "content-security-policy: default-src 'none'\r\n",
        "content-security-policy-report-only: frame-ancestors 'none'\r\nx-frame-options: invalid\r\n",
    ];
    for headers in shown {
        let document = framed_with(&app, headers);
        assert!(matches!(document, Document::Fetched { status: 200, .. }), "{headers:?} lets the app frame it: {document:?}");
    }
}

#[test]
fn a_same_origin_document_may_ask_to_be_framed_only_by_its_own_origin() {
    let (port, server) =
        site(|_| "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\nx-frame-options: SAMEORIGIN\r\ncontent-length: 8\r\nconnection: close\r\n\r\n<p>f</p>".into());
    let parent = window(&format!("http://127.0.0.1:{port}/index.html"));
    let (document, _, _) = framed(&parent, None, &format!("http://127.0.0.1:{port}/f"), None);
    server.join().expect("server");
    assert!(matches!(document, Document::Fetched { status: 200, .. }), "{document:?}");
}

#[test]
fn keys_reach_a_frame_only_through_the_focus_rust_keeps_not_the_parents_relay() {
    super::pumped(&[]);
    let key = |kind: &'static str| Event { kind: kind.into(), code: Some(47), key: Some("v".into()), ..Default::default() };
    super::pumped(&[key("keydown"), key("keyup")]);
    assert!(super::genuine(&key("keydown"), 1).is_none(), "a parent cannot relay a key it received to a frame of its choice");
    assert!(super::genuine(&key("keyup"), 1).is_none());
}

#[test]
fn framing_opt_outs_are_checked_against_every_ancestor() {
    let embeddable = |headers: &[(&str, &str)], landed: &str, ancestors: &[Origin]| {
        let headers: Vec<(String, String)> = headers.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
        super::framing::embeddable(&headers, &url::Url::parse(landed).expect("url"), ancestors).is_ok()
    };
    let site = |origin: &str| Origin::Tuple(origin.to_owned());
    let (own, other) = (site("https://a.example"), site("https://b.example"));
    let landed = "https://a.example/page";
    let same = [("X-Frame-Options", "sameorigin")];
    assert!(embeddable(&same, landed, &[own.clone(), own.clone()]));
    assert!(!embeddable(&same, landed, &[own.clone(), other.clone()]), "the top window counts, not only the parent");
    assert!(!embeddable(&same, landed, &[Origin::opaque()]));
    assert!(embeddable(&[("x-frame-options", "DENY")], landed, &[]), "a top-level document is not framed");
    assert!(embeddable(&[("x-frame-options", "DENY")], "data:text/html,x", &[own.clone()]));
    assert!(!embeddable(&[("x-frame-options", "ALLOWALL, ")], landed, &[own.clone()]), "an empty value conflicts too");
    assert!(embeddable(&[("x-frame-options", "deny, deny")], landed, &[]) && !embeddable(&[("x-frame-options", "deny, deny")], landed, &[own.clone()]));
    let ancestors = |sources: &str, chain: &[Origin]| embeddable(&[("content-security-policy", sources)], landed, chain);
    assert!(ancestors("frame-ancestors 'self'", &[own.clone(), own.clone()]));
    assert!(!ancestors("frame-ancestors 'self'", &[own.clone(), other.clone()]));
    assert!(ancestors("frame-ancestors 'self' https://b.example", &[own.clone(), other.clone()]));
    assert!(!ancestors("frame-ancestors *", &[Origin::opaque()]), "an opaque ancestor matches no source");
    assert!(ancestors("frame-ancestors 'self'", &[site("https://a.example")]));
    assert!(!embeddable(&[("content-security-policy", "frame-ancestors 'self'")], "http://a.example/", &[site("https://a.example:8443")]));
    assert!(
        embeddable(&[("content-security-policy", "frame-ancestors 'self'")], "http://a.example/", &[site("https://a.example")]),
        "'self' takes the upgrade"
    );
    assert!(ancestors("frame-ancestors *.example", &[other.clone()]) && !ancestors("frame-ancestors *.example", &[site("https://example")]));
    assert!(ancestors("frame-ancestors b.example", &[other.clone()]), "no scheme: the document's own");
    assert!(!ancestors("frame-ancestors b.example", &[site("http://b.example")]), "no downgrade");
    assert!(!ancestors("frame-ancestors https://b.example", &[site("https://b.example:8443")]));
    assert!(ancestors("frame-ancestors https://b.example:*", &[site("https://b.example:8443")]));
    assert!(ancestors("frame-ancestors https://b.example:443/", &[other.clone()]));
    assert!(!ancestors("frame-ancestors https://b.example/deep/path", &[other.clone()]), "an ancestor is an origin, its path is /");
    assert!(!ancestors("frame-ancestors https://127.0.0.1", &[site("https://127.0.0.1")]), "IP literals match no host-source");
    assert!(!ancestors("frame-ancestors 'none'; frame-ancestors *", &[other.clone()]), "the first of a duplicate directive counts");
    assert!(ancestors("script-src 'none'; FRAME-ANCESTORS HTTPS:", &[other.clone()]));
    assert!(!embeddable(&[("content-security-policy", "frame-ancestors https:"), ("x-frame-options", "deny")], landed, &[own.clone(), Origin::opaque()]));
}

#[test]
fn a_frame_knows_every_ancestor_from_the_realm_records() {
    let top = window("http://acde.local/index.html");
    origin::adopt(top.clone().held());
    assert_eq!(link::ancestors().iter().map(|held| origin::read(held).origin().clone()).collect::<Vec<_>>(), [Origin::home()]);
    let middle = window("https://middle.example/").held();
    let frame = linked(1, 1, middle.clone(), Load { ancestors: link::ancestors(), ..load(&top, "https://middle.example/", None) });
    origin::adopt(middle);
    link::enter(frame);
    let chain: Vec<Origin> = link::ancestors().iter().map(|held| origin::read(held).origin().clone()).collect();
    assert_eq!(chain, [Origin::Tuple("https://middle.example".into()), Origin::home()]);
    link::clear();
    origin::clear();
}

#[test]
fn keys_and_typed_text_go_to_the_focused_frame_and_the_parent_never_sees_them() {
    use std::sync::Arc;
    let named = |kind: &'static str| Event { kind: kind.into(), code: Some(30), key: Some("a".into()), ..Default::default() };
    let kinds = |events: &[Event]| events.iter().map(|event| event.kind.to_string()).collect::<Vec<_>>();
    let focused = || super::focused().map(|(frame, _)| frame);
    let page = Arc::new(crate::model::Inbox::default());
    super::set_focus(Some(super::Focused { frame: 3, page: page.clone() }));
    let (kept, routed) = super::route(vec![named("keydown"), pointer("pointermove", 1.0), named("imecommit"), named("keyup")]);
    assert_eq!(kinds(&kept), ["pointermove"], "the parent gets the pointer, not the keys");
    assert_eq!(kinds(&routed), ["keydown", "imecommit", "keyup"]);
    let delivered = page.drain();
    assert_eq!(kinds(&delivered), ["keydown", "imecommit", "keyup"]);
    assert_eq!(delivered[0].key.as_deref(), Some("a"));
    super::route(vec![Event::named("deactivate")]);
    super::relayed_focus(3, "deactivate");
    assert_eq!(focused(), Some(3), "the window going to the background keeps the frame focused");
    super::route(vec![Event::named("activate")]);
    super::relayed_focus(3, "deactivate");
    assert_eq!(focused(), None, "the parent moving its focus elsewhere takes it back, as browsers allow");
    let (kept, routed) = super::route(vec![named("keydown")]);
    assert_eq!((kinds(&kept), routed.len()), (vec!["keydown".to_owned()], 0));
    super::set_focus(Some(super::Focused { frame: 3, page: page.clone() }));
    super::route(vec![pointer("pointerdown", 5.0)]);
    assert_eq!(focused(), None, "a press that lands in no frame focuses the parent");
    super::clear();
}

#[test]
fn a_page_and_all_its_frames_hold_at_most_their_apps_seats_at_once() {
    let family = std::sync::Arc::new(crate::host::family::Family::new(crate::host::family::SEATS, Some(16)));
    let page = crate::host::family::Branch::root(|| {});
    crate::host::family::adopt(family.clone(), page.clone());
    let mut seats: Vec<_> = (0..crate::host::family::SEATS).map(|_| super::room().expect("a seat")).collect();
    assert!(
        seats.iter().all(|room| room.heap.as_ref().is_some_and(|heap| heap.bytes() == crate::host::worker::FRAME_HEAP)),
        "every seat starts its frame with a heap of its own, even when the app's shared heap is small"
    );
    assert!(super::room().is_none(), "one frame too many");
    let child = (family.clone(), page.sprout(|| {}));
    let nested = std::thread::spawn(move || {
        crate::host::family::adopt(child.0, child.1);
        super::room().is_some()
    });
    assert!(!nested.join().expect("the frame's thread"), "a frame's own frames count against its page");
    seats.pop();
    let first = super::room();
    assert!(first.is_some(), "a closed frame frees its seat");
    drop((seats, first));
    crate::host::family::clear();
}

#[test]
fn a_frame_document_counts_in_its_pages_share_until_the_frame_has_taken_it() {
    const KIB: usize = 1 << 10;
    let pool: &'static crate::runtime::FetchPool = Box::leak(Box::new(crate::runtime::FetchPool::new(0)));
    let share = crate::runtime::FetchShare::new(pool, 1 << 20, 1 << 20, crate::runtime::FetchPatience::default());
    let app = window("http://acde.local/index.html");
    let served = |size: usize| {
        site(move |_| format!("HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {size}\r\nconnection: close\r\n\r\n{}", "x".repeat(size)))
    };
    let fetch = |port: u16| {
        let load = Load { share: share.clone(), ..load(&app, &format!("http://127.0.0.1:{port}/f"), None) };
        load.run(&app.frame(None).held(), &crate::runtime::FetchClient::default())
    };
    let (port, server) = served(700 * KIB);
    let first = fetch(port);
    server.join().expect("server");
    assert!(matches!(&first, Document::Fetched { bytes, .. } if bytes.len() == 700 * KIB), "{first:?}");
    assert_eq!(share.held(), 700 * KIB, "a fetched frame document counts in its page's share until the frame takes it");
    let (port, server) = served(700 * KIB);
    let second = fetch(port);
    _ = server.join();
    assert!(matches!(&second, Document::Failed { .. }), "the page's share has no room for a second one: {second:?}");
    drop(first);
    assert_eq!(share.held(), 0, "a document the frame has taken no longer counts");
    let package = Package::new("held");
    std::fs::write(package.0.join("jz/big.html"), "y".repeat(700 * KIB)).expect("file");
    let packaged = Load { share: share.clone(), ..package.load(&app, "http://acde.local/jz/big.html") }
        .run(&app.frame(None).held(), &crate::runtime::FetchClient::default());
    assert!(matches!(&packaged, Document::Fetched { bytes, .. } if bytes.len() == 700 * KIB), "{packaged:?}");
    assert_eq!(share.held(), 700 * KIB, "a document read from the app's package counts too");
    drop(packaged);
    assert_eq!(share.held(), 0);
}
