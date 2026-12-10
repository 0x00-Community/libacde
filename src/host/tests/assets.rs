use std::path::PathBuf;

use super::Assets;
use crate::render::Resource;

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("acde-assets-{name}-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("lent")).unwrap();
        std::fs::create_dir_all(dir.join("outside")).unwrap();
        std::fs::write(dir.join("lent/ok.mp4"), b"ok").unwrap();
        std::fs::write(dir.join("outside/secret"), b"secret").unwrap();
        Self(dir)
    }

    fn assets(&self) -> Assets {
        Assets::new(vec![Resource { prefix: "/media/".into(), dirs: vec![self.0.join("lent").to_string_lossy().into_owned()] }])
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_lent_file_is_found_and_dot_dot_is_not() {
    let scratch = Scratch::new("plain");
    let assets = scratch.assets();
    assert!(assets.file("http://acde.local/media/ok.mp4", false, true).is_some());
    assert!(assets.file("http://acde.local/media/../outside/secret", false, true).is_none());
    assert!(assets.file("http://other.example/media/ok.mp4", false, true).is_none());
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_out_of_the_lent_folder_is_not_followed() {
    let scratch = Scratch::new("link");
    std::os::unix::fs::symlink(scratch.0.join("outside/secret"), scratch.0.join("lent/escape")).unwrap();
    std::os::unix::fs::symlink(scratch.0.join("outside"), scratch.0.join("lent/dir")).unwrap();
    std::os::unix::fs::symlink(scratch.0.join("lent/ok.mp4"), scratch.0.join("lent/alias.mp4")).unwrap();
    let assets = scratch.assets();
    assert!(assets.file("http://acde.local/media/escape", false, true).is_none());
    assert!(assets.file("http://acde.local/media/dir/secret", false, true).is_none());
    assert!(assets.file("http://acde.local/media/alias.mp4", false, true).is_some(), "a link that stays inside is fine");
}

#[test]
fn icons_and_sounds_are_read_only_by_the_apps_own_realms() {
    use crate::host::origin::{self, Realm, Sandbox};
    let scratch = Scratch::new("system");
    let icons = scratch.0.join("share/icons");
    std::fs::create_dir_all(&icons).unwrap();
    std::fs::write(icons.join("j8probe.svg"), b"<svg/>").unwrap();
    let url = format!("http://acde.local/acde-icons{}", icons.join("j8probe.svg").display());
    super::ASSETS
        .with(|a| *a.borrow_mut() = Assets { roots: Vec::new(), system: crate::render::SystemFiles { icons: vec![icons.clone()], sounds: Vec::new() } });
    let read_in = |realm: Realm| {
        origin::adopt(realm.held());
        let read = super::read_asset(&url);
        origin::clear();
        read
    };
    let window = |url: &str| Realm::window(&serde_json::json!({ "kind": "window", "url": url }));
    assert_eq!(read_in(window("http://acde.local/")).as_deref(), Some(&b"<svg/>"[..]), "the app's own page");
    assert_eq!(read_in(window("https://site.example/")), None, "a page, frame or worker of another origin");
    assert_eq!(read_in(window("http://acde.local/").frame(Some(Sandbox::parse(["allow-scripts"])))), None, "an opaque frame");
    super::ASSETS.with(|a| *a.borrow_mut() = Assets::default());
}

#[test]
fn an_opaque_frame_at_the_apps_url_draws_no_system_icons() {
    use crate::host::origin::{self, Origin, Realm, Sandbox};
    let scratch = Scratch::new("drawn");
    let icons = scratch.0.join("share/icons");
    std::fs::create_dir_all(&icons).unwrap();
    std::fs::write(icons.join("j8probe.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    let icon = format!("http://acde.local/acde-icons{}", std::fs::canonicalize(icons.join("j8probe.png")).unwrap().display());
    let drawn = |realm: Realm| {
        super::ASSETS
            .with(|a| *a.borrow_mut() = Assets { roots: Vec::new(), system: crate::render::SystemFiles { icons: vec![icons.clone()], sounds: Vec::new() } });
        origin::adopt(realm.held());
        let loads = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = loads.clone();
        let loader = crate::render::Loader::new(move |load: crate::render::Load| sink.lock().unwrap().push((load.url.clone(), load.destination, load.served)));
        let options = crate::render::Options { base_url: Some("http://acde.local/".into()), loader: Some(loader), ..Default::default() };
        super::open_document(400, 300, 1.0, &options, Box::new(|| {})).expect("a document");
        let dom = super::with_dom(Clone::clone).expect("its dom");
        dom.set_base_url("http://acde.local/frame.html", super::abroad()).unwrap();
        dom.parse_document(&format!("<body><img id=a src='{icon}'><div id=b style='width:10px;height:10px;background-image:url({icon})'></div></body>"))
            .unwrap();
        let b = dom.get_element_by_id("b");
        _ = dom.computed_style(b, "", "background-image");
        _ = dom.layout_rect(b);
        super::close_document();
        origin::clear();
        super::ASSETS.with(|a| *a.borrow_mut() = Assets::default());
        let read: Vec<&'static str> =
            loads.lock().unwrap().iter().filter(|(url, _, served)| *url == icon && *served).map(|(_, destination, _)| *destination).collect();
        read
    };
    let app = Realm::window(&serde_json::json!({ "kind": "window", "url": "http://acde.local/" }));
    let own = drawn(app.clone());
    assert!(own.len() >= 2, "the app's page draws the icon in <img> and as a CSS background: {own:?}");
    let sandboxed = app.frame(Some(Sandbox::parse(["allow-scripts"]))).with_origin(Origin::home(), true);
    assert!(sandboxed.origin().is_opaque());
    assert_eq!(drawn(sandboxed), Vec::<&str>::new(), "a sandboxed frame at the app's URL reads no system file");
}

#[test]
fn a_file_larger_than_the_read_budget_is_not_read_whole() {
    let scratch = Scratch::new("budget");
    std::fs::File::create(scratch.0.join("lent/huge.bin")).unwrap().set_len((256 << 20) + 1).unwrap();
    super::adopt_resources(vec![Resource { prefix: "/media/".into(), dirs: vec![scratch.0.join("lent").to_string_lossy().into_owned()] }]);
    let huge = super::read_asset("http://acde.local/media/huge.bin").map(|bytes| bytes.len());
    let small = super::read_asset("http://acde.local/media/ok.mp4");
    super::adopt_resources(Vec::new());
    assert_eq!(huge, None, "a realm without a heap budget reads at most 256 MiB at once");
    assert_eq!(small.as_deref(), Some(&b"ok"[..]));
}

#[test]
fn a_sealed_body_finishes_its_load_as_opaque_and_only_for_its_destination() {
    use crate::host::sealed::{self, Sealed};
    use crate::runtime::FetchDestination;
    let (tx, rx) = std::sync::mpsc::channel();
    let start = |destination: &'static str| {
        let tx = tx.clone();
        let load = crate::render::Load::probe("https://img.example/a.png", destination, move |bytes, opaque| tx.send((bytes, opaque)).unwrap());
        super::LOADS.with(|l| l.borrow_mut().pending.add(load))
    };
    let hold = |destination| {
        sealed::hold(Sealed {
            body: sealed::Body::Whole(b"PNG".to_vec()),
            destination,
            encoding: encoding_rs::UTF_8,
            consumer: None,
            _held: crate::runtime::FetchShare::default().hold(),
        })
        .unwrap()
    };
    super::finish_load(start("image"), super::Arrived::Sealed(hold(FetchDestination::Image)));
    assert_eq!(rx.recv().unwrap(), (Some(b"PNG".to_vec()), true), "a sealed body is opaque whatever the page says");
    super::finish_load(start("style"), super::Arrived::Sealed(hold(FetchDestination::Image)));
    assert_eq!(rx.recv().unwrap(), (None, false), "an image's body is no style sheet");
    let spent = hold(FetchDestination::Image);
    super::finish_load(start("image"), super::Arrived::Sealed(spent));
    super::finish_load(start("image"), super::Arrived::Sealed(spent));
    assert_eq!((rx.recv().unwrap().1, rx.recv().unwrap()), (true, (None, false)), "a handle is used once");
    super::finish_load(start("image"), super::Arrived::Given(Some(b"own".to_vec()), false));
    assert_eq!(rx.recv().unwrap(), (Some(b"own".to_vec()), false), "bytes the page holds need no taint");
    super::finish_load(start("image"), super::Arrived::Given(Some(b"own".to_vec()), true));
    assert_eq!(rx.recv().unwrap(), (Some(b"own".to_vec()), true), "the page may ask for more taint");
    sealed::clear();
    super::clear_loads();
}
