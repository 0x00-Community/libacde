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

fn parsed_at(name: &str, url: &str, html: &str) -> (Dir, Document, Dom, Loads) {
    let (dir, doc, dom, loads) = app(name);
    dom.set_document_url(url).unwrap();
    dom.set_base_url(url).unwrap();
    dom.parse_document(html).unwrap();
    (dir, doc, dom, loads)
}

fn urls(loads: &Loads) -> Vec<String> {
    let mut urls: Vec<String> = asked(loads).into_iter().map(|(url, _)| url).collect();
    urls.sort();
    urls
}

#[test]
fn links_and_images_written_in_the_html_resolve_against_the_first_base_href() {
    let (_dir, _doc, _dom, loads) = parsed_at(
        "parse",
        "http://acde.local/a/b",
        "<html><head><base target=_blank><base href='/root/'><base href='/second/'><link rel=stylesheet href='s.css'></head>\
         <body><img src='i.png'><template><base href='/template/'></template></body></html>",
    );
    assert_eq!(urls(&loads), vec!["http://acde.local/root/i.png".to_owned(), "http://acde.local/root/s.css".to_owned()]);
}

#[test]
fn a_relative_base_is_frozen_against_the_document_url_and_a_data_or_javascript_one_falls_back_to_it() {
    let (_dir, _doc, dom, loads) = parsed_at("relative", "http://acde.local/app/index.html", "<head><base href='sub/'></head><body><img src='i.png'></body>");
    assert_eq!(urls(&loads), vec!["http://acde.local/app/sub/i.png".to_owned()]);
    dom.set_document_url("http://acde.local/x/y/z").unwrap();
    link(&dom, "later.css");
    assert_eq!(urls(&loads), vec!["http://acde.local/app/sub/later.css".to_owned()], "a later document URL does not move the frozen base");

    for (name, href) in [("data", "data:text/html,x"), ("javascript", "javascript:void 0")] {
        let (_dir, _doc, _dom, loads) = parsed_at(name, "http://acde.local/a/b", &format!("<head><base href='{href}'></head><body><img src='i.png'></body>"));
        assert_eq!(urls(&loads), vec!["http://acde.local/a/i.png".to_owned()], "{name}");
    }
}

#[test]
fn a_new_page_parses_against_its_document_url_and_a_domparser_document_leaves_the_page_s_base_alone() {
    let (_dir, _doc, dom, loads) = parsed_at("again", "http://acde.local/a/b", "<head><base href='/old/'></head><body></body>");
    dom.set_base_url("http://acde.local/a/b").unwrap();
    dom.parse_document("<head><link rel=stylesheet href='s.css'></head><body></body>").unwrap();
    assert_eq!(urls(&loads), vec!["http://acde.local/a/s.css".to_owned()]);
    dom.parse_inert("<head><base href='/inert/'></head><body></body>", "http://acde.local/a/b").unwrap();
    link(&dom, "t.css");
    assert_eq!(urls(&loads), vec!["http://acde.local/a/t.css".to_owned()]);
}
