use std::collections::HashMap;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use crate::render::{Document, Dom, Load, Loader, Options};

const WAIT: Duration = Duration::from_secs(10);

struct Page {
    _doc: Document,
    dom: Dom,
    loads: Receiver<Load>,
    held: HashMap<String, Load>,
}

fn png(rgba: [u8; 4]) -> Vec<u8> {
    crate::render::encode_png(2, 2, &rgba.repeat(4)).expect("a PNG")
}

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];

impl Page {
    fn new(html: &str) -> Self {
        let (tx, loads) = std::sync::mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        let loader = Loader::new(move |load| tx.lock().unwrap().send(load).unwrap());
        let doc = Document::new(400, 300, 1.0, &Options { loader: Some(loader), ..Options::default() }).unwrap();
        let dom = doc.dom();
        dom.parse_document(html).unwrap();
        Self { _doc: doc, dom, loads, held: HashMap::new() }
    }

    fn id(&self, id: &str) -> u32 {
        self.dom.get_element_by_id(id)
    }

    fn take(&mut self, url: &str) -> Load {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(load) = self.held.remove(url) {
                return load;
            }
            let load = self.loads.recv_timeout(deadline.saturating_duration_since(Instant::now())).unwrap_or_else(|_| panic!("{url} was never asked for"));
            if load.served {
                continue;
            }
            self.held.insert(load.url.clone(), load);
        }
    }

    fn opaque(&mut self, url: &str, rgba: [u8; 4]) {
        self.take(url).finish_opaque(png(rgba));
    }

    fn clean(&mut self, url: &str, rgba: [u8; 4]) {
        self.take(url).finish(Some(png(rgba)));
    }

    fn shown(&self, img: u32, loads: u32) {
        let deadline = Instant::now() + WAIT;
        while self.dom.image_state(img).ok().is_none_or(|[w, ..]| w == 0.0) || self.loads_of(img) < loads {
            assert!(Instant::now() < deadline, "image {img} never showed");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn loads_of(&self, img: u32) -> u32 {
        self.dom.read(|e| Ok(e.ids.node(img).ok().and_then(|n| e.doc.get_node(n)?.element_data().map(|el| el.image_loads)).unwrap_or(0))).unwrap_or(0)
    }

    fn draw(&self, canvas: u32, kind: u8, id: u32) {
        let mut ops = vec![45, kind];
        ops.extend(id.to_le_bytes());
        [0f32, 0.0, 2.0, 2.0, 0.0, 0.0, 2.0, 2.0].iter().for_each(|v| ops.extend(v.to_le_bytes()));
        self.dom.canvas(canvas, &ops).unwrap();
    }

    fn pattern(&self, canvas: u32, kind: u8, id: u32) {
        let mut ops = vec![4, 3, kind];
        ops.extend(id.to_le_bytes());
        ops.push(0);
        [1f32, 0.0, 0.0, 1.0, 0.0, 0.0].iter().for_each(|v| ops.extend(v.to_le_bytes()));
        ops.extend([43, 0]);
        [0f32, 0.0, 2.0, 2.0].iter().for_each(|v| ops.extend(v.to_le_bytes()));
        self.dom.canvas(canvas, &ops).unwrap();
    }

    fn refused(&self, canvas: u32) -> bool {
        let refused = |text: String| text.starts_with("SecurityError");
        let data = self.dom.get_image_data(canvas, 0.0, 0.0, 2.0, 2.0).map_err(|e| e.to_string());
        let url = self.dom.to_data_url(canvas, "image/png", 1.0).map_err(|e| e.to_string());
        let pixels = self.dom.image_pixels(canvas).map(|_| ()).map_err(|e| e.to_string());
        match (data, url, pixels) {
            (Err(a), Err(b), Err(c)) if refused(a.clone()) && refused(b.clone()) && refused(c.clone()) => true,
            (Ok(_), Ok(_), Ok(())) => false,
            other => panic!("canvas {canvas}: some reads refused, some not: {other:?}"),
        }
    }

    fn image_refused(&self, img: u32) -> bool {
        self.dom.image_pixels(img).is_err_and(|e| e.to_string().starts_with("SecurityError"))
    }

    fn read(&self, canvas: u32) -> Vec<u8> {
        self.dom.get_image_data(canvas, 0.0, 0.0, 1.0, 1.0).expect("readable")
    }
}

const CANVASES: &str = "<canvas id=a width=2 height=2></canvas><canvas id=b width=2 height=2></canvas><canvas id=c width=2 height=2></canvas>";

#[test]
fn a_canvas_that_drew_an_image_of_another_origin_cannot_be_read_and_passes_that_on() {
    let mut page =
        Page::new(&format!("<!doctype html><img id=far src='https://cdn.example/far.png'><img id=near src='https://cdn.example/near.png'>{CANVASES}"));
    page.opaque("https://cdn.example/far.png", RED);
    page.clean("https://cdn.example/near.png", GREEN);
    let (far, near) = (page.id("far"), page.id("near"));
    page.shown(far, 1);
    page.shown(near, 1);
    assert!(page.image_refused(far), "an opaque image's own pixels");
    assert!(!page.image_refused(near), "a CORS-approved image's own pixels");

    let (a, b, c) = (page.id("a"), page.id("b"), page.id("c"));
    page.draw(b, 0, near);
    assert!(!page.refused(b), "a canvas that drew a CORS-approved image");
    if page.dom.to_data_url(b, "image/png", 1.0).is_ok_and(|url| url != "data:,") {
        assert_eq!(page.read(b), GREEN);
    }

    page.draw(a, 0, far);
    assert!(page.refused(a), "a canvas that drew an opaque image");
    page.draw(b, 1, a);
    assert!(page.refused(b), "a canvas that drew a foreign canvas");
    page.pattern(c, 0, far);
    assert!(page.refused(c), "a canvas filled with a pattern of an opaque image");

    page.dom.set_attribute(a, "width", "3").unwrap();
    page.dom.set_attribute(a, "height", "3").unwrap();
    assert!(page.refused(a), "resizing does not make it clean");
}

#[test]
fn a_decode_that_reaches_an_img_after_its_source_changed_keeps_its_origin() {
    let mut page = Page::new(&format!("<!doctype html><img id=img src='https://cdn.example/far.png'>{CANVASES}"));
    let img = page.id("img");
    let far = page.take("https://cdn.example/far.png");
    page.dom.set_attribute(img, "src", "https://cdn.example/near.png").unwrap();
    let near = page.take("https://cdn.example/near.png");
    far.finish_opaque(png(RED));
    page.shown(img, 1);
    page.draw(page.id("a"), 0, img);
    assert!(page.refused(page.id("a")), "the <img> shows the opaque decode though its src is another URL");
    near.finish(Some(png(GREEN)));
    page.shown(img, 2);
    page.draw(page.id("b"), 0, img);
    assert!(!page.refused(page.id("b")), "the clean decode that came next");
}

#[test]
fn an_opaque_decode_nobody_waited_for_stays_foreign_when_taken_from_the_cache() {
    let mut page = Page::new(&format!("<!doctype html><img id=gone src='https://cdn.example/far.png'><img id=late><img id=flip><img id=own>{CANVASES}"));
    let gone = page.id("gone");
    let far = page.take("https://cdn.example/far.png");
    page.dom.remove(gone).unwrap();
    far.finish_opaque(png(RED));
    page.dom.set_attribute(page.id("own"), "src", "https://cdn.example/own.png").unwrap();
    page.clean("https://cdn.example/own.png", GREEN);
    page.shown(page.id("own"), 1);

    let late = page.id("late");
    page.dom.set_attribute(late, "src", "https://cdn.example/far.png").unwrap();
    page.shown(late, 1);
    page.draw(page.id("a"), 0, late);
    assert!(page.refused(page.id("a")), "an <img> that took the opaque decode from the cache");

    let flip = page.id("flip");
    page.dom.set_attribute(flip, "src", "https://cdn.example/far.png").unwrap();
    page.dom.set_attribute(flip, "src", "https://cdn.example/slow.png").unwrap();
    page.draw(page.id("b"), 0, flip);
    assert!(page.refused(page.id("b")), "the cached opaque decode, though the <img> now asks for another URL");
}

#[test]
fn the_same_url_asked_for_with_cors_after_an_opaque_load_is_still_the_opaque_decode() {
    let mut page = Page::new(&format!("<!doctype html><img id=plain src='https://cdn.example/far.png'><img id=cors crossorigin=anonymous>{CANVASES}"));
    page.opaque("https://cdn.example/far.png", RED);
    page.shown(page.id("plain"), 1);
    let cors = page.id("cors");
    page.dom.set_attribute(cors, "src", "https://cdn.example/far.png").unwrap();
    page.shown(cors, 1);
    page.draw(page.id("a"), 0, cors);
    assert!(page.refused(page.id("a")), "acdom's image cache is keyed by URL alone, so this is the opaque decode");
}

#[test]
fn same_origin_and_cors_approved_images_stay_readable() {
    let data = format!("data:image/png;base64,{}", base64::Engine::encode(&base64::engine::general_purpose::STANDARD, png(GREEN)));
    let mut page = Page::new(&format!(
        "<!doctype html><img id=approved crossorigin=anonymous src='https://cdn.example/ok.png'><img id=inline src='{data}'><img id=again><img id=gone src='https://cdn.example/pre.png'><img id=after>{CANVASES}"
    ));
    let ok = page.take("https://cdn.example/ok.png");
    assert_eq!(ok.cors, "anonymous", "an <img crossorigin> is fetched in CORS mode");
    ok.finish(Some(png(GREEN)));
    let (approved, inline) = (page.id("approved"), page.id("inline"));
    page.shown(approved, 1);
    page.shown(inline, 1);
    page.draw(page.id("a"), 0, approved);
    page.draw(page.id("a"), 0, inline);
    assert!(!page.refused(page.id("a")));

    let again = page.id("again");
    page.dom.set_attribute(again, "src", "https://cdn.example/ok.png").unwrap();
    page.shown(again, 1);
    page.draw(page.id("b"), 0, again);
    assert!(!page.refused(page.id("b")), "a second <img> of a clean URL, from the cache");

    let gone = page.id("gone");
    let pre = page.take("https://cdn.example/pre.png");
    page.dom.remove(gone).unwrap();
    pre.finish(Some(png(GREEN)));
    page.opaque_settled();
    let after = page.id("after");
    page.dom.set_attribute(after, "src", "https://cdn.example/pre.png").unwrap();
    page.shown(after, 1);
    page.draw(page.id("c"), 0, after);
    assert!(!page.refused(page.id("c")), "a clean decode nobody waited for, taken later from the cache");
}

impl Page {
    fn opaque_settled(&self) {
        _ = self.dom.take_loaded();
    }
}

#[test]
fn an_img_is_fetched_with_the_cors_mode_its_requesters_agree_on() {
    let mut page = Page::new(&format!(
        "<!doctype html><img src='https://cdn.example/plain.png'><img crossorigin src='https://cdn.example/cors.png'><img crossorigin=use-credentials src='https://cdn.example/creds.png'>\
         <img src='https://cdn.example/mixed.png'><img crossorigin src='https://cdn.example/mixed.png'>{CANVASES}"
    ));
    assert_eq!(page.take("https://cdn.example/plain.png").cors, "");
    assert_eq!(page.take("https://cdn.example/cors.png").cors, "anonymous");
    assert_eq!(page.take("https://cdn.example/creds.png").cors, "use-credentials");
    assert_eq!(page.take("https://cdn.example/mixed.png").cors, "", "acdom makes one request for both: no-cors, so the CORS one is foreign");
}
