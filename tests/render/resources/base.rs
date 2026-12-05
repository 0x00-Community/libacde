use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use acde::render::{Document, Dom, Load, Loader, Ns, Options, Resource};

type Loads = Arc<Mutex<Vec<Load>>>;

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        _ = std::fs::remove_dir_all(&self.0);
    }
}

fn app(name: &str) -> (Dir, Document, Dom, Loads) {
    let dir = Dir(std::env::temp_dir().join(format!("acde-base-{name}-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    std::fs::write(dir.0.join("own.css"), "p { color: red }").unwrap();
    let loads = Loads::default();
    let sink = loads.clone();
    let options = Options {
        resources: Some(vec![Resource { prefix: "/".into(), dirs: vec![dir.0.to_string_lossy().into_owned()] }]),
        loader: Some(Loader::new(move |load| sink.lock().unwrap().push(load))),
        ..Options::default()
    };
    let doc = Document::new(800, 600, 1.0, &options).unwrap();
    let dom = doc.dom();
    (dir, doc, dom, loads)
}

fn asked(loads: &Loads) -> Vec<(String, bool)> {
    loads.lock().unwrap().drain(..).map(|l| (l.url.clone(), l.served)).collect()
}

fn link(dom: &Dom, href: &str) {
    let head = dom.query_selector(dom.document(), "head").unwrap();
    let link = dom.create_element(Ns::Html, "link").unwrap();
    dom.set_attribute(link, "rel", "stylesheet").unwrap();
    dom.set_attribute(link, "href", href).unwrap();
    dom.insert_before(head, link, acde::render::NONE).unwrap();
}

#[test]
fn a_base_of_another_origin_moves_what_relative_urls_resolve_to_but_not_the_document_off_the_app_s_origin() {
    let (_dir, _doc, dom, loads) = app("split");
    dom.set_document_url("http://acde.local/deep/page").unwrap();
    dom.parse_document("<html><head></head><body></body></html>").unwrap();
    dom.set_base_url("https://cdn.example/lib/").unwrap();
    link(&dom, "site.css");
    link(&dom, "http://acde.local/own.css");
    assert_eq!(
        asked(&loads),
        vec![("https://cdn.example/lib/site.css".to_owned(), false), ("http://acde.local/own.css".to_owned(), true)],
        "the relative URL is the base's; the app's own file is still read from disk, as the app's document's"
    );

    dom.set_document_url("app://obsidian.md/index.html").unwrap();
    link(&dom, "http://acde.local/own.css?again");
    assert_eq!(asked(&loads), vec![("http://acde.local/own.css?again".to_owned(), false)], "a document of another origin asks the page for the app's files");
}
