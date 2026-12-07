use std::time::{Duration, Instant};

use acde::render::Options;
use base64::Engine;

use crate::common;
use common::Doc;

fn page() -> (Doc, u32) {
    let doc = Doc::new(400, 300, 1.0, &Options::default()).unwrap();
    let body = doc.create_element("body").unwrap();
    doc.append_child(0, body).unwrap();
    (doc, body)
}

fn settle(doc: &Doc, done: impl Fn(&acde::render::Stats) -> bool) -> acde::render::Stats {
    settle_for(doc, Duration::from_secs(5), done)
}

fn settle_for(doc: &Doc, at_most: Duration, done: impl Fn(&acde::render::Stats) -> bool) -> acde::render::Stats {
    let start = Instant::now();
    loop {
        doc.scene();
        let s = doc.stats();
        if done(&s) || start.elapsed() > at_most {
            return s;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn same_font_face_registers_once() {
    let (doc, body) = page();
    let font = base64::engine::general_purpose::STANDARD.encode(acde::render::acdom::BULLET_FONT);
    for round in 0..5 {
        let style = doc.create_element("style").unwrap();
        let css = doc
            .create_text(&format!("@font-face {{ font-family: Bullet; src: url(data:font/ttf;base64,{font}) }} .r{round} {{ font-family: Bullet }}"))
            .unwrap();
        doc.append_child(style, css).unwrap();
        doc.append_child(body, style).unwrap();
        settle(&doc, |s| s.fonts >= 1);
        doc.remove(style).unwrap();
        doc.release(css).unwrap();
        doc.release(style).unwrap();
    }
    let s = settle_for(&doc, Duration::from_millis(300), |_| false);
    assert_eq!(s.fonts, 1, "{s:?}");
}

#[test]
fn image_cache_is_bounded() {
    let (doc, body) = page();
    const CAPACITY: u32 = 256;
    for round in 0..300 {
        let img = doc.create_element("img").unwrap();
        let svg = format!(
            "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'><rect width='8' height='8' fill='%23{:06x}'/></svg>",
            round * 4099
        );
        doc.set_attribute(img, "src", &svg).unwrap();
        doc.append_child(body, img).unwrap();
        let started = Instant::now();
        loop {
            let state = doc.image_state(img).unwrap();
            if state == [8.0, 8.0, 1.0] {
                break;
            }
            assert!(state[2] == 0.0 && started.elapsed() < Duration::from_secs(5), "image {round} did not load: {state:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(doc.stats().images, (round + 1).min(CAPACITY), "cache after loading image {round}");
        doc.remove(img).unwrap();
        doc.release(img).unwrap();
    }
}
