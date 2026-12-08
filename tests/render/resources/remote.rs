use std::sync::{Arc, Mutex};

use acde::render::{Document, Dom, Load, Loader, NONE, Ns, Options};

const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAADCAYAAAC56t6BAAAAEUlEQVR4nGP4z8DwH4QZMBgAoXkL9U3EmgcAAAAASUVORK5CYII=";

type Loads = Arc<Mutex<Vec<Load>>>;

fn page(html: &str) -> (Document, Dom, Loads) {
    let loads = Loads::default();
    let sink = loads.clone();
    let options = Options { loader: Some(Loader::new(move |load| sink.lock().unwrap().push(load))), ..Options::default() };
    let doc = Document::new(800, 600, 1.0, &options).unwrap();
    let dom = doc.dom();
    dom.parse_document(html).unwrap();
    (doc, dom, loads)
}

fn by_id(dom: &Dom, id: &str) -> u32 {
    let found = dom.get_element_by_id(id);
    assert_ne!(found, NONE, "#{id}");
    found
}

fn take(loads: &Loads, url: &str) -> Load {
    let mut loads = loads.lock().unwrap();
    let i = loads.iter().position(|l| l.url == url).unwrap_or_else(|| panic!("{url} was not asked for"));
    loads.remove(i)
}

fn png() -> Vec<u8> {
    base64::Engine::decode(&base64::engine::general_purpose::STANDARD, PNG).unwrap()
}

#[test]
fn remote_images_load_through_the_loader() {
    let (_doc, dom, loads) = page("<body><img id=a src='https://img.example.com/a.png'><img id=b src='https://img.example.com/b.png'></body>");
    let (a, b) = (by_id(&dom, "a"), by_id(&dom, "b"));
    assert_eq!(dom.take_loaded(), vec![a, b], "both reported as loading, so the page keeps asking");
    assert!(dom.take_loaded().is_empty(), "loading is reported once");
    assert_eq!(dom.image_state(a).unwrap()[2], 0.0, "loading");

    let load = take(&loads, "https://img.example.com/a.png");
    assert_eq!(load.destination, "image");
    load.finish(Some(png()));
    assert_eq!(dom.take_loaded(), vec![a]);
    assert_eq!(dom.image_state(a).unwrap(), [2.0, 3.0, 1.0]);

    drop(take(&loads, "https://img.example.com/b.png"));
    assert_eq!(dom.take_loaded(), vec![b], "a load dropped unanswered fails");
    assert_eq!(dom.image_state(b).unwrap(), [0.0, 0.0, 2.0]);
}

#[test]
fn an_image_is_origin_clean_only_as_its_answer_was_and_keeps_that_through_src_changes() {
    let html = format!(
        "<body><img id=a src='https://img.example.com/a.png'><img id=b src='https://img.example.com/b.png'><img id=d src='data:image/png;base64,{PNG}'></body>"
    );
    let (_doc, dom, loads) = page(&html);
    let (a, b, d) = (by_id(&dom, "a"), by_id(&dom, "b"), by_id(&dom, "d"));
    take(&loads, "https://img.example.com/a.png").finish_opaque(png());
    take(&loads, "https://img.example.com/b.png").finish(Some(png()));
    dom.take_loaded();
    assert!(!dom.image_origin_clean(a).unwrap(), "an opaque answer's pixels are not origin-clean");
    assert!(dom.image_origin_clean(b).unwrap(), "a CORS-same-origin answer's are");
    assert!(dom.image_origin_clean(d).unwrap(), "a data: image's are");
    dom.set_attribute(a, "src", "https://img.example.com/c.png").unwrap();
    assert!(!dom.image_origin_clean(a).unwrap(), "pointing src elsewhere does not clean the pixels it holds");
    let e = dom.create_element(Ns::Html, "img").unwrap();
    dom.set_attribute(e, "src", "https://img.example.com/a.png").unwrap();
    assert!(!dom.image_origin_clean(e).unwrap(), "the cached opaque image stays opaque for another <img>");
    let none = dom.create_element(Ns::Html, "img").unwrap();
    assert!(!dom.image_origin_clean(none).unwrap(), "no decoded image counts as not clean");
}

#[test]
fn an_img_crossorigin_is_fetched_with_cors_cached_apart_and_fetched_again_when_the_attribute_changes() {
    let html = "<body><img id=plain src='https://img.example.com/a.png'><img id=anon crossorigin src='https://img.example.com/a.png'>\
        <img id=creds crossorigin=use-credentials src='https://img.example.com/c.png'><img id=bad crossorigin=anonymous src='https://img.example.com/d.png'></body>";
    let (_doc, dom, loads) = page(html);
    let (plain, anon, creds, bad) = (by_id(&dom, "plain"), by_id(&dom, "anon"), by_id(&dom, "creds"), by_id(&dom, "bad"));
    let mut asked: Vec<(String, &str)> = loads.lock().unwrap().iter().map(|l| (l.url.clone(), l.cors)).collect();
    asked.sort();
    assert_eq!(
        asked,
        vec![
            ("https://img.example.com/a.png".to_owned(), ""),
            ("https://img.example.com/a.png".to_owned(), "anonymous"),
            ("https://img.example.com/c.png".to_owned(), "use-credentials"),
            ("https://img.example.com/d.png".to_owned(), "anonymous"),
        ],
        "one URL is fetched once per CORS mode"
    );
    let take_mode = |url: &str, cors: &str| take_mode(&loads, url, cors);
    take_mode("https://img.example.com/a.png", "").finish_opaque(png());
    assert!(!dom.image_origin_clean(plain).unwrap());
    assert_eq!(dom.image_state(anon).unwrap()[2], 0.0, "the no-cors answer does not stand in for the CORS fetch");
    take_mode("https://img.example.com/a.png", "anonymous").finish(Some(png()));
    take_mode("https://img.example.com/c.png", "use-credentials").finish(Some(png()));
    drop(take_mode("https://img.example.com/d.png", "anonymous"));
    dom.take_loaded();
    assert!(dom.image_origin_clean(anon).unwrap() && dom.image_origin_clean(creds).unwrap(), "CORS-approved images are origin-clean");
    assert_eq!(dom.image_state(bad).unwrap(), [0.0, 0.0, 2.0], "a failed CORS check is a failed image, not a tainted one");
    assert!(!dom.image_origin_clean(plain).unwrap(), "the no-cors <img> still holds its opaque copy");

    dom.set_attribute(plain, "crossorigin", "").unwrap();
    assert!(dom.image_origin_clean(plain).unwrap(), "with crossorigin it takes the cached CORS copy");
    assert!(loads.lock().unwrap().iter().all(|l| l.served), "from the cache, nothing fetched again");
    dom.remove_attribute(anon, "crossorigin").unwrap();
    assert!(!dom.image_origin_clean(anon).unwrap(), "without crossorigin again it takes the cached no-cors copy");
}

fn take_mode(loads: &Loads, url: &str, cors: &str) -> Load {
    let mut loads = loads.lock().unwrap();
    let i = loads.iter().position(|l| l.url == url && l.cors == cors).unwrap_or_else(|| panic!("{url} {cors:?} was not asked for"));
    loads.remove(i)
}

#[test]
fn a_crossorigin_change_whose_cors_fetch_fails_leaves_an_error_not_the_old_picture() {
    let (_doc, dom, loads) = page("<body><img id=i src='https://img.example.com/a.png'></body>");
    let i = by_id(&dom, "i");
    take_mode(&loads, "https://img.example.com/a.png", "").finish_opaque(png());
    dom.take_loaded();
    assert_eq!(dom.image_state(i).unwrap(), [2.0, 3.0, 1.0]);
    dom.set_attribute(i, "crossorigin", "anonymous").unwrap();
    drop(take_mode(&loads, "https://img.example.com/a.png", "anonymous"));
    assert_eq!(dom.take_loaded(), vec![i], "the failed attempt is reported (error)");
    assert_eq!(dom.image_state(i).unwrap(), [0.0, 0.0, 2.0], "failed, without the opaque picture it held before");
    assert!(!dom.image_origin_clean(i).unwrap());
    assert!(dom.take_loaded().is_empty(), "once");
}

#[test]
fn only_the_latest_attempt_of_an_img_lands_on_it() {
    let (_doc, dom, loads) = page("<body><img id=i src='https://img.example.com/a.png'><img id=j src='https://img.example.com/b.png'></body>");
    let (i, j) = (by_id(&dom, "i"), by_id(&dom, "j"));
    dom.take_loaded();

    // a CORS attempt answered first, then the superseded no-cors one late: the late answer is cached, not shown
    dom.set_attribute(i, "crossorigin", "").unwrap();
    take_mode(&loads, "https://img.example.com/a.png", "anonymous").finish(Some(png()));
    take_mode(&loads, "https://img.example.com/a.png", "").finish_opaque(png());
    dom.take_loaded();
    assert!(dom.image_origin_clean(i).unwrap(), "the late opaque answer of the superseded attempt does not land");
    let other = dom.create_element(Ns::Html, "img").unwrap();
    dom.set_attribute(other, "src", "https://img.example.com/a.png").unwrap();
    assert!(!dom.image_origin_clean(other).unwrap(), "but it is cached under its own mode");
    assert!(loads.lock().unwrap().iter().all(|l| l.served || !l.url.ends_with("/a.png")), "so nothing is fetched for it");

    // a CORS attempt that fails, then the superseded no-cors one answered late: still an error, no picture
    dom.set_attribute(j, "crossorigin", "").unwrap();
    drop(take_mode(&loads, "https://img.example.com/b.png", "anonymous"));
    take_mode(&loads, "https://img.example.com/b.png", "").finish_opaque(png());
    dom.take_loaded();
    assert_eq!(dom.image_state(j).unwrap(), [0.0, 0.0, 2.0], "the late answer does not undo the failure");

    // the same for src: the answer for an old src that comes after the new one's does not replace it
    dom.set_attribute(j, "src", "https://img.example.com/old.png").unwrap();
    dom.set_attribute(j, "src", "https://img.example.com/new.png").unwrap();
    take_mode(&loads, "https://img.example.com/new.png", "anonymous").finish(Some(png()));
    take_mode(&loads, "https://img.example.com/old.png", "anonymous").finish_opaque(png());
    dom.take_loaded();
    assert!(dom.image_origin_clean(j).unwrap(), "the picture is the new src's");
}

#[test]
fn an_empty_src_is_an_error_at_once_and_a_removed_one_ends_with_no_event() {
    let (_doc, dom, loads) = page("<body><img id=e src='https://img.example.com/e.png'><img id=r src='https://img.example.com/r.png'></body>");
    let (e, r) = (by_id(&dom, "e"), by_id(&dom, "r"));
    dom.take_loaded();
    take(&loads, "https://img.example.com/r.png").finish(Some(png()));
    dom.take_loaded();
    dom.set_attribute(r, "src", "https://img.example.com/r2.png").unwrap();
    dom.take_loaded();

    dom.set_attribute(e, "src", "").unwrap();
    dom.remove_attribute(r, "src").unwrap();
    assert_eq!(dom.take_loaded(), vec![e], "the empty src ends in an error; removing src reports nothing");
    assert_eq!(dom.image_state(e).unwrap(), [0.0, 0.0, 2.0]);
    assert_eq!(dom.image_state(r).unwrap(), [0.0, 0.0, 2.0], "the picture it had is gone");
    take(&loads, "https://img.example.com/e.png").finish(Some(png()));
    take(&loads, "https://img.example.com/r2.png").finish(Some(png()));
    assert!(dom.take_loaded().is_empty(), "the answers of the dropped attempts land on nothing");
    assert_eq!(dom.image_state(e).unwrap(), [0.0, 0.0, 2.0]);
    assert_eq!(dom.image_state(r).unwrap(), [0.0, 0.0, 2.0]);
}

#[test]
fn the_app_s_own_files_and_backend_images_are_its_own_origin() {
    let dir = std::env::temp_dir().join(format!("acde-own-images-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("own.png"), png()).unwrap();
    let loads = Loads::default();
    let sink = loads.clone();
    let options = Options {
        resources: Some(vec![acde::render::Resource { prefix: "/".into(), dirs: vec![dir.to_string_lossy().into_owned()] }]),
        loader: Some(Loader::new(move |load| sink.lock().unwrap().push(load))),
        ..Options::default()
    };
    let doc = Document::new(800, 600, 1.0, &options).unwrap();
    let dom = doc.dom();
    dom.parse_document("<body><img id=own src='/own.png'><img id=cors crossorigin src='/own.png'><img id=api src='/api/pic.png'></body>").unwrap();
    take(&loads, "http://acde.local/api/pic.png").finish(Some(png()));
    dom.take_loaded();
    for id in ["own", "cors", "api"] {
        assert!(dom.image_origin_clean(by_id(&dom, id)).unwrap(), "{id}: the app's file or its backend's answer is its own origin");
    }
    _ = std::fs::remove_dir_all(dir);
}

#[test]
fn remote_stylesheets_apply_when_they_arrive_and_ask_for_their_fonts() {
    let (_doc, dom, loads) = page("<head><link rel=stylesheet href='https://cdn.example.com/css/site.css'></head><body><p id=p>x</p></body>");
    let p = by_id(&dom, "p");
    let load = take(&loads, "https://cdn.example.com/css/site.css");
    assert_eq!(load.destination, "style");
    load.finish(Some(b"@font-face { font-family: Remote; src: url(../fonts/r.woff2) } p { color: rgb(255, 0, 0) }".to_vec()));
    assert_eq!(dom.computed_style(p, "", "color").unwrap(), "rgb(255, 0, 0)");
    assert_eq!(take(&loads, "https://cdn.example.com/fonts/r.woff2").destination, "font");
}

fn icon(entries: &[(u8, u8, u16, Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0, 0, 1, 0];
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * entries.len();
    for (width, height, bits, data) in entries {
        out.extend_from_slice(&[*width, *height, 0, 0, 1, 0]);
        out.extend_from_slice(&bits.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += data.len();
    }
    for (.., data) in entries {
        out.extend_from_slice(data);
    }
    out
}

fn bmp_entry(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::new();
    for value in [40, width, height * 2] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    for _ in 0..width * height {
        out.extend_from_slice(&[0, 0, 255, 255]);
    }
    let mask_row = (width.div_ceil(32) * 4) as usize;
    out.extend(std::iter::repeat_n(0, mask_row * height as usize));
    out
}

#[test]
fn icons_load_from_their_largest_entry_in_png_or_bmp() {
    let (_doc, dom, loads) = page("<body><img id=png src='https://site.example.com/favicon.ico'><img id=bmp src='https://site.example.com/bmp.ico'></body>");
    let (png_icon, bmp_icon) = (by_id(&dom, "png"), by_id(&dom, "bmp"));
    take(&loads, "https://site.example.com/favicon.ico").finish(Some(icon(&[(1, 1, 32, bmp_entry(1, 1)), (2, 3, 32, png())])));
    take(&loads, "https://site.example.com/bmp.ico").finish(Some(icon(&[(4, 2, 32, bmp_entry(4, 2)), (1, 1, 32, png())])));
    let mut loaded = dom.take_loaded();
    loaded.sort();
    let mut both = vec![png_icon, bmp_icon];
    both.sort();
    assert_eq!(loaded, both);
    assert_eq!(dom.image_state(png_icon).unwrap(), [2.0, 3.0, 1.0], "the 2x3 PNG entry, not the 1x1 bitmap");
    assert_eq!(dom.image_state(bmp_icon).unwrap(), [4.0, 2.0, 1.0], "the 4x2 bitmap entry, not the 1x1 PNG");
}

#[test]
fn a_cursor_file_loads_from_its_largest_entry() {
    let (_doc, dom, loads) = page("<body><img id=cur src='https://site.example.com/pointer.cur'></body>");
    let cur = by_id(&dom, "cur");
    let mut file = icon(&[(4, 2, 32, bmp_entry(4, 2)), (1, 1, 32, bmp_entry(1, 1))]);
    file[2] = 2;
    for (entry, (x, y)) in [(0, (300u16, 290u16)), (1, (0, 0))] {
        let at = 6 + 16 * entry + 4;
        file[at..at + 2].copy_from_slice(&x.to_le_bytes());
        file[at + 2..at + 4].copy_from_slice(&y.to_le_bytes());
    }
    take(&loads, "https://site.example.com/pointer.cur").finish(Some(file));
    assert_eq!(dom.take_loaded(), vec![cur]);
    assert_eq!(dom.image_state(cur).unwrap(), [4.0, 2.0, 1.0], "a hotspot over 256 does not stop the decoder");
}

#[test]
fn local_and_data_urls_never_reach_the_loader() {
    let (_doc, dom, loads) = page(&format!("<body><img id=a src='data:image/png;base64,{PNG}'><img src='file:///nowhere/x.png'></body>"));
    assert_eq!(dom.image_state(by_id(&dom, "a")).unwrap()[2], 1.0);
    assert!(loads.lock().unwrap().is_empty());
}

const SITE: &str = "https://cdn.example.com/site.css";

fn linked(body: &str) -> (Document, Dom, Loads, u32, u32) {
    let (doc, dom, loads) = page(&format!("<head><link id=l rel=stylesheet href='{SITE}'></head><body><p id=p>x</p>{body}</body>"));
    let (link, p) = (by_id(&dom, "l"), by_id(&dom, "p"));
    (doc, dom, loads, link, p)
}

fn color(dom: &Dom, id: u32) -> String {
    dom.computed_style(id, "", "color").unwrap()
}

#[test]
fn a_link_reports_its_stylesheet_once_it_is_fetched_and_applied() {
    let (_doc, dom, loads, link, p) = linked("");
    assert_eq!(dom.sheet_state(link).unwrap(), 0, "loading");
    assert_eq!(dom.sheet_rule_count(link).unwrap(), None, "no sheet yet");
    assert!(!dom.take_loaded().contains(&link));
    take(&loads, SITE).finish(Some(b"p { color: rgb(255, 0, 0) }".to_vec()));
    assert_eq!(dom.take_loaded(), vec![link]);
    assert_eq!(dom.sheet_state(link).unwrap(), 1, "loaded");
    assert_eq!(dom.sheet_rule_count(link).unwrap(), Some(1));
    assert_eq!(color(&dom, p), "rgb(255, 0, 0)");
    assert!(dom.take_loaded().is_empty(), "reported once");
    assert_eq!(dom.sheet_state(p).unwrap(), 3, "not a link");
}

#[test]
fn an_empty_stylesheet_loads_and_an_unanswered_one_fails() {
    let (_doc, dom, loads, link, p) = linked("");
    take(&loads, SITE).finish(Some(Vec::new()));
    assert_eq!(dom.take_loaded(), vec![link]);
    assert_eq!((dom.sheet_state(link).unwrap(), dom.sheet_rule_count(link).unwrap()), (1, Some(0)));

    dom.set_attribute(link, "href", "https://cdn.example.com/b.css").unwrap();
    assert_eq!(dom.sheet_state(link).unwrap(), 0);
    assert_eq!(dom.sheet_rule_count(link).unwrap(), Some(0), "the old sheet stays until the new answer");
    drop(take(&loads, "https://cdn.example.com/b.css"));
    assert_eq!(dom.take_loaded(), vec![link]);
    assert_eq!((dom.sheet_state(link).unwrap(), dom.sheet_rule_count(link).unwrap()), (2, None), "failed, and the old sheet is gone");
    assert_eq!(color(&dom, p), "rgb(0, 0, 0)");
}

#[test]
fn only_the_current_fetch_of_a_link_counts() {
    let (_doc, dom, loads, link, p) = linked("");
    let first = take(&loads, SITE);
    dom.set_attribute(link, "href", "https://cdn.example.com/b.css").unwrap();
    take(&loads, "https://cdn.example.com/b.css").finish(Some(b"p { color: rgb(0, 0, 255) }".to_vec()));
    assert_eq!(dom.take_loaded(), vec![link]);
    first.finish(Some(b"p { color: rgb(255, 0, 0) }".to_vec()));
    assert!(dom.take_loaded().is_empty(), "the answer to the earlier href is dropped");
    assert_eq!((dom.sheet_state(link).unwrap(), color(&dom, p)), (1, "rgb(0, 0, 255)".to_owned()));

    dom.set_attribute(link, "href", "https://cdn.example.com/c.css").unwrap();
    let pending = take(&loads, "https://cdn.example.com/c.css");
    let holder = dom.create_element(acde::render::Ns::Html, "div").unwrap();
    dom.insert_before(holder, link, NONE).unwrap();
    assert!(dom.sheet_state(link).is_ok_and(|state| state == 3), "a link out of the document has no fetch");
    assert_eq!(color(&dom, p), "rgb(0, 0, 0)");
    pending.finish(Some(b"p { color: rgb(255, 0, 0) }".to_vec()));
    assert!(dom.take_loaded().is_empty(), "nothing is reported for a link that left");
    assert_eq!(color(&dom, p), "rgb(0, 0, 0)", "and its sheet does not apply");
}

#[test]
fn a_link_without_a_sheet_can_lose_its_href_and_rel() {
    let (_doc, dom, loads, link, p) = linked("");
    dom.remove_attribute(link, "href").unwrap();
    assert_eq!(dom.sheet_state(link).unwrap(), 3);
    take(&loads, SITE).finish(Some(b"p { color: rgb(255, 0, 0) }".to_vec()));
    assert!(dom.take_loaded().is_empty());
    assert_eq!(color(&dom, p), "rgb(0, 0, 0)");

    dom.set_attribute(link, "href", SITE).unwrap();
    take(&loads, SITE).finish(Some(b"p { color: rgb(255, 0, 0) }".to_vec()));
    assert_eq!((dom.take_loaded(), color(&dom, p)), (vec![link], "rgb(255, 0, 0)".to_owned()));
    dom.set_attribute(link, "rel", "alternate").unwrap();
    assert_eq!((dom.sheet_state(link).unwrap(), dom.sheet_rule_count(link).unwrap(), color(&dom, p)), (3, None, "rgb(0, 0, 0)".to_owned()));
}

#[test]
fn a_link_waits_for_the_sheets_its_stylesheet_imports() {
    let import = "https://cdn.example.com/more.css";
    let (_doc, dom, loads) = page(&format!(
        "<head><link id=l rel=stylesheet href='data:text/css,@import url({import}); p {{ margin-left: 3px }}'></head><body><p id=p>x</p></body>"
    ));
    let (link, p) = (by_id(&dom, "l"), by_id(&dom, "p"));
    assert_eq!(dom.sheet_state(link).unwrap(), 0, "the import is still out");
    assert!(dom.take_loaded().is_empty());
    assert_eq!(dom.computed_style(p, "", "margin-left").unwrap(), "3px", "its own rules apply already");
    let load = take(&loads, import);
    assert_eq!(load.destination, "style");
    load.finish(Some(b"p { color: rgb(255, 0, 0) }".to_vec()));
    assert_eq!(dom.take_loaded(), vec![link]);
    assert_eq!((dom.sheet_state(link).unwrap(), color(&dom, p)), (1, "rgb(255, 0, 0)".to_owned()));

    dom.set_attribute(link, "href", &format!("data:text/css,@import url({import}); p {{ margin-left: 5px }}")).unwrap();
    assert_eq!(dom.sheet_state(link).unwrap(), 0, "the new sheet is in and its import is out");
    drop(take(&loads, import));
    assert_eq!(dom.take_loaded(), vec![link]);
    assert_eq!(dom.sheet_state(link).unwrap(), 2, "a failed import fails the link");
    assert_eq!(dom.computed_style(p, "", "margin-left").unwrap(), "5px", "what did load applies");
}

#[test]
fn a_sheet_lists_the_font_faces_its_imports_bring() {
    let import = "https://cdn.example.com/fonts.css";
    let (_doc, dom, loads) = page(&format!(
        "<head><link id=l rel=stylesheet href='data:text/css,@import url({import}); @font-face {{ font-family: Own; src: local(A) }}'></head><body></body>"
    ));
    let link = by_id(&dom, "l");
    assert_eq!(dom.sheet_state(link).unwrap(), 0, "the import is still out");
    take(&loads, import).finish(Some(b"@font-face { font-family: Imported; src: local(B) } p { color: rgb(255, 0, 0) }".to_vec()));
    assert_eq!(dom.sheet_state(link).unwrap(), 1);
    let faces = dom.sheet_font_faces(link).unwrap();
    assert_eq!(faces.len(), 2, "{faces:?}");
    assert!(faces[0].contains("Imported") && faces[1].contains("Own"), "imported faces come first, in rule order: {faces:?}");
}

#[test]
fn the_media_attribute_decides_whether_a_sheet_applies() {
    let (_doc, dom, loads) = page(&format!(
        "<head><link id=l rel=stylesheet media=print href='{SITE}'><style id=s media=print>p {{ margin-left: 7px }}</style></head><body><p id=p>x</p></body>"
    ));
    let (link, style, p) = (by_id(&dom, "l"), by_id(&dom, "s"), by_id(&dom, "p"));
    take(&loads, SITE).finish(Some(b"p { color: rgb(255, 0, 0) }".to_vec()));
    assert_eq!(dom.take_loaded(), vec![link], "fetched and reported whatever its media");
    assert_eq!((dom.sheet_state(link).unwrap(), dom.sheet_rule_count(link).unwrap()), (1, Some(1)));
    assert_eq!(
        (color(&dom, p), dom.computed_style(p, "", "margin-left").unwrap()),
        ("rgb(0, 0, 0)".to_owned(), "0px".to_owned()),
        "print sheets do not apply on a screen"
    );
    dom.set_attribute(link, "media", "all").unwrap();
    dom.remove_attribute(style, "media").unwrap();
    assert_eq!((color(&dom, p), dom.computed_style(p, "", "margin-left").unwrap()), ("rgb(255, 0, 0)".to_owned(), "7px".to_owned()));
    assert!(loads.lock().unwrap().is_empty(), "a media change does not fetch again");
    dom.set_attribute(link, "media", "(min-width: 5000px)").unwrap();
    assert_eq!(color(&dom, p), "rgb(0, 0, 0)");
}

#[test]
fn the_crossorigin_attribute_makes_the_fetch_a_cors_one() {
    let (_doc, dom, loads, link, p) = linked("");
    let first = take(&loads, SITE);
    assert_eq!(first.cors, "", "no attribute: not a CORS request");
    dom.set_attribute(link, "crossorigin", "").unwrap();
    let anonymous = take(&loads, SITE);
    assert_eq!((anonymous.destination, anonymous.cors), ("style", "anonymous"), "fetched again under the new settings");
    dom.set_attribute(link, "crossorigin", "Use-Credentials").unwrap();
    let credentialed = take(&loads, SITE);
    assert_eq!(credentialed.cors, "use-credentials");
    first.finish(Some(b"p { color: rgb(255, 0, 0) }".to_vec()));
    anonymous.finish(Some(b"p { color: rgb(255, 0, 0) }".to_vec()));
    assert!(dom.take_loaded().is_empty(), "the answers under the earlier settings are dropped");
    assert_eq!(color(&dom, p), "rgb(0, 0, 0)");
    dom.remove_attribute(link, "crossorigin").unwrap();
    drop(credentialed);
    let plain = take(&loads, SITE);
    assert_eq!(plain.cors, "");
    plain.finish(Some(b"p { color: rgb(0, 0, 255) }".to_vec()));
    assert_eq!((dom.take_loaded(), color(&dom, p)), (vec![link], "rgb(0, 0, 255)".to_owned()));
}

#[test]
fn a_sheet_is_closed_to_the_page_by_the_response_it_was_made_from() {
    let (_doc, dom, loads, link, _p) = linked("");
    assert_eq!((dom.sheet_url(link).unwrap(), dom.sheet_opaque(link).unwrap()), (None, false), "no sheet yet");
    take(&loads, SITE).finish_opaque(b"p { color: rgb(255, 0, 0) }".to_vec());
    assert_eq!(dom.take_loaded(), vec![link]);
    assert_eq!((dom.sheet_url(link).unwrap().as_deref(), dom.sheet_opaque(link).unwrap()), (Some(SITE), true));

    let own = "https://cdn.example.com/own.css";
    dom.set_attribute(link, "crossorigin", "").unwrap();
    let again = take(&loads, SITE);
    dom.set_attribute(link, "href", own).unwrap();
    drop(again);
    assert_eq!(
        (dom.sheet_url(link).unwrap().as_deref(), dom.sheet_opaque(link).unwrap()),
        (Some(SITE), true),
        "the sheet it still has, not what its attributes say now"
    );
    let first = dom.sheet_serial(link).unwrap();
    assert!(first.is_some());
    take(&loads, own).finish(Some(b"p { color: rgb(0, 0, 255) }".to_vec()));
    assert_eq!(dom.take_loaded(), vec![link]);
    assert_ne!(dom.sheet_serial(link).unwrap(), first, "another sheet");
    assert_eq!((dom.sheet_url(link).unwrap().as_deref(), dom.sheet_opaque(link).unwrap()), (Some(own), false));

    dom.set_attribute(link, "href", SITE).unwrap();
    drop(take(&loads, SITE));
    assert_eq!(dom.take_loaded(), vec![link]);
    assert_eq!((dom.sheet_url(link).unwrap(), dom.sheet_opaque(link).unwrap()), (None, false), "a failed fetch leaves no sheet");
    assert_eq!(dom.sheet_serial(link).unwrap(), None);
}

#[test]
fn an_image_taken_from_the_cache_is_still_reported_to_the_loader() {
    let (_doc, dom, loads) = page("<body id=body><img id=a src='https://img.example.com/a.png'></body>");
    take(&loads, "https://img.example.com/a.png").finish(Some(png()));
    dom.take_loaded();
    let b = dom.create_element(Ns::Html, "img").unwrap();
    dom.set_attribute(b, "src", "https://img.example.com/a.png").unwrap();
    dom.insert_before(by_id(&dom, "body"), b, NONE).unwrap();
    dom.take_loaded();
    let again = take(&loads, "https://img.example.com/a.png");
    assert!(again.served && again.cached, "taken from the cache, so only reported, as a cache hit");
    assert_eq!(again.destination, "image");
    assert!(loads.lock().unwrap().is_empty(), "inserting the image that has its picture asks for nothing more");
}

#[test]
fn a_new_image_out_of_the_document_loads_through_the_loader() {
    let (_doc, dom, loads) = page("<body></body>");
    let img = dom.create_element(Ns::Html, "img").unwrap();
    dom.set_attribute(img, "src", "https://img.example.com/new.png").unwrap();
    let load = take(&loads, "https://img.example.com/new.png");
    assert!(!load.served);
    assert_eq!(load.destination, "image");
    load.finish(Some(png()));
    assert_eq!(dom.take_loaded(), vec![img]);
    assert_eq!(dom.image_state(img).unwrap(), [2.0, 3.0, 1.0]);
}

#[test]
fn an_image_that_failed_out_of_the_document_is_not_loaded_again_when_inserted() {
    let (_doc, dom, loads) = page("<body id=body></body>");
    let img = dom.create_element(Ns::Html, "img").unwrap();
    dom.set_attribute(img, "src", "https://img.example.com/gone.png").unwrap();
    drop(take(&loads, "https://img.example.com/gone.png"));
    assert_eq!(dom.take_loaded(), vec![img], "the error is reported");
    assert_eq!(dom.image_state(img).unwrap(), [0.0, 0.0, 2.0]);
    dom.insert_before(by_id(&dom, "body"), img, NONE).unwrap();
    assert!(dom.take_loaded().is_empty(), "no second error");
    assert!(loads.lock().unwrap().is_empty(), "no second request");
    assert_eq!(dom.image_state(img).unwrap(), [0.0, 0.0, 2.0]);
    dom.set_attribute(img, "src", "https://img.example.com/other.png").unwrap();
    drop(take(&loads, "https://img.example.com/other.png"));
}

#[test]
fn setting_the_same_src_again_after_a_failure_loads_the_image_again() {
    let (_doc, dom, loads) = page("<body><img id=a src='https://img.example.com/flaky.png'></body>");
    let a = by_id(&dom, "a");
    drop(take(&loads, "https://img.example.com/flaky.png"));
    dom.take_loaded();
    assert_eq!(dom.image_state(a).unwrap(), [0.0, 0.0, 2.0]);
    dom.set_attribute(a, "src", "https://img.example.com/flaky.png").unwrap();
    take(&loads, "https://img.example.com/flaky.png").finish(Some(png()));
    assert_eq!(dom.take_loaded(), vec![a]);
    assert_eq!(dom.image_state(a).unwrap(), [2.0, 3.0, 1.0]);
    dom.set_attribute(a, "alt", "x").unwrap();
    dom.set_attribute(a, "alt", "x").unwrap();
    assert!(loads.lock().unwrap().is_empty(), "other attributes keep the same-value shortcut and load nothing");
}

#[test]
fn every_load_attempt_is_reported_once_even_when_its_state_does_not_change() {
    let (_doc, dom, loads) = page("<body id=body><img id=a src='https://img.example.com/flaky.png'><img id=b src='https://img.example.com/ok.png'></body>");
    let (a, b) = (by_id(&dom, "a"), by_id(&dom, "b"));
    dom.take_loaded();
    drop(take(&loads, "https://img.example.com/flaky.png"));
    take(&loads, "https://img.example.com/ok.png").finish(Some(png()));
    assert_eq!(dom.take_loaded(), vec![a, b]);

    dom.set_attribute(a, "src", "https://img.example.com/flaky.png").unwrap();
    drop(take(&loads, "https://img.example.com/flaky.png"));
    assert_eq!(dom.take_loaded(), vec![a], "a second failure fires a second error");
    assert_eq!(dom.image_state(a).unwrap(), [0.0, 0.0, 2.0]);

    dom.set_attribute(b, "src", "https://img.example.com/ok.png").unwrap();
    assert_eq!(dom.take_loaded(), vec![b], "the same src again, from the cache, fires a second load");
    assert_eq!(dom.image_state(b).unwrap(), [2.0, 3.0, 1.0]);

    let copy = dom.clone(b, false).unwrap();
    assert!(dom.take_loaded().is_empty(), "a clone out of the document has not tried yet");
    dom.insert_before(by_id(&dom, "body"), copy, NONE).unwrap();
    assert_eq!(dom.take_loaded(), vec![copy], "the clone loads when it is inserted");
    assert_eq!(dom.image_state(copy).unwrap(), [2.0, 3.0, 1.0]);
    assert!(dom.take_loaded().is_empty(), "and only once");
}

const PRELOAD: &str = "https://cdn.example.com/later.css";

fn preloaded(attrs: &str) -> (Document, Dom, Loads, u32, u32) {
    let (doc, dom, loads) = page(&format!("<head><link id=l rel=preload {attrs} href='{PRELOAD}'></head><body><p id=p>x</p></body>"));
    let (link, p) = (by_id(&dom, "l"), by_id(&dom, "p"));
    (doc, dom, loads, link, p)
}

fn asked(loads: &Loads) -> Vec<(String, &'static str, bool)> {
    loads.lock().unwrap().iter().map(|l| (l.url.clone(), l.destination, l.preload)).collect()
}

#[test]
fn a_preload_link_fetches_for_its_as_and_reports_the_answer_without_using_it() {
    let (_doc, dom, loads, link, p) = preloaded("as=style");
    assert_eq!(asked(&loads), [(PRELOAD.to_owned(), "style", true)]);
    assert_eq!(dom.sheet_state(link).unwrap(), 0, "loading");
    take(&loads, PRELOAD).finish(Some(b"p { color: rgb(255, 0, 0) }".to_vec()));
    assert_eq!(dom.take_loaded(), vec![link]);
    assert_eq!(dom.sheet_state(link).unwrap(), 1, "loaded");
    assert_eq!(dom.sheet_rule_count(link).unwrap(), None, "a preload has no sheet");
    assert_eq!(color(&dom, p), "rgb(0, 0, 0)", "and its rules do not apply");
    assert!(dom.take_loaded().is_empty(), "reported once");

    dom.set_attribute(link, "href", "https://cdn.example.com/gone.css").unwrap();
    assert_eq!(dom.sheet_state(link).unwrap(), 0);
    drop(take(&loads, "https://cdn.example.com/gone.css"));
    assert_eq!((dom.take_loaded(), dom.sheet_state(link).unwrap()), (vec![link], 2), "no answer is an error");
}

#[test]
fn a_preload_link_fetches_only_for_an_as_a_type_and_a_media_it_can_use() {
    for (attrs, destination) in [("as=script", "script"), ("as=FONT", "font"), ("as=image type=image/png", "image"), ("as=fetch", ""), ("as=track", "track")] {
        let (_doc, _dom, loads, _link, _p) = preloaded(attrs);
        assert_eq!(asked(&loads), [(PRELOAD.to_owned(), destination, true)], "{attrs}");
    }
    for attrs in ["", "as=audio", "as=document", "as=bogus", "as=style type=text/plain", "as=image type=image/foobar", "as=style media=print"] {
        let (_doc, dom, loads, link, _p) = preloaded(attrs);
        assert!(asked(&loads).is_empty(), "{attrs}: nothing is fetched");
        assert_eq!(dom.sheet_state(link).unwrap(), 3, "{attrs}: and nothing is reported");
    }
    let (_doc, dom, loads) = page("<head><link id=l rel=preload as=style href=''></head><body></body>");
    assert!(asked(&loads).is_empty(), "an empty href fetches nothing");
    assert_eq!(dom.sheet_state(by_id(&dom, "l")).unwrap(), 3);
}

#[test]
fn changing_rel_as_type_or_media_of_a_connected_link_fetches_again() {
    let (_doc, dom, loads, link, p) = preloaded("as=bogus");
    assert!(asked(&loads).is_empty());
    dom.set_attribute(link, "as", "style").unwrap();
    take(&loads, PRELOAD).finish(Some(Vec::new()));
    assert_eq!((dom.take_loaded(), dom.sheet_state(link).unwrap()), (vec![link], 1), "as became one it preloads");
    dom.set_attribute(link, "as", "style").unwrap();
    assert!(asked(&loads).is_empty(), "the same as again changes nothing");
    dom.set_attribute(link, "as", "image").unwrap();
    assert_eq!(asked(&loads), [(PRELOAD.to_owned(), "image", true)]);
    dom.set_attribute(link, "type", "text/plain").unwrap();
    assert_eq!(dom.sheet_state(link).unwrap(), 3, "a type it cannot use forgets the fetch");
    drop(take(&loads, PRELOAD));
    assert!(dom.take_loaded().is_empty(), "and nothing is reported for it");
    dom.remove_attribute(link, "type").unwrap();
    assert_eq!(asked(&loads), [(PRELOAD.to_owned(), "image", true)], "a type removed allows it again");
    dom.set_attribute(link, "media", "print").unwrap();
    assert_eq!(dom.sheet_state(link).unwrap(), 3, "a media that does not match forgets it");
    drop(take(&loads, PRELOAD));
    dom.remove_attribute(link, "media").unwrap();
    take(&loads, PRELOAD).finish(Some(png()));
    assert_eq!(dom.take_loaded(), vec![link]);

    dom.set_attribute(link, "rel", "stylesheet").unwrap();
    assert_eq!(asked(&loads), [(PRELOAD.to_owned(), "style", false)], "now a stylesheet, whatever its as");
    take(&loads, PRELOAD).finish(Some(b"p { color: rgb(255, 0, 0) }".to_vec()));
    assert_eq!((dom.take_loaded(), color(&dom, p)), (vec![link], "rgb(255, 0, 0)".to_owned()));
    dom.set_attribute(link, "rel", "preload").unwrap();
    assert_eq!((dom.sheet_rule_count(link).unwrap(), color(&dom, p)), (None, "rgb(0, 0, 0)".to_owned()), "back to a preload: the sheet goes");
    assert_eq!(asked(&loads), [(PRELOAD.to_owned(), "image", true)]);

    let holder = dom.create_element(Ns::Html, "div").unwrap();
    dom.insert_before(holder, link, NONE).unwrap();
    assert_eq!(dom.sheet_state(link).unwrap(), 3, "a link out of the document has no fetch");
    take(&loads, PRELOAD).finish(Some(png()));
    assert!(dom.take_loaded().is_empty());
    let head = dom.query_selector(dom.document(), "head").unwrap();
    dom.insert_before(head, link, NONE).unwrap();
    assert_eq!(asked(&loads), [(PRELOAD.to_owned(), "image", true)], "inserted again, it fetches again");
}
