use std::time::{Duration, Instant};

use acde::render::Options;

mod common;
use common::Doc;

const W: u32 = 240;
const H: u32 = 160;

struct Page {
    doc: Doc,
    body: u32,
}

impl Page {
    fn new(css: &str) -> Self {
        Self::with(css, &Options::default())
    }

    fn with(css: &str, options: &Options) -> Self {
        let doc = Doc::new(W, H, 1.0, options).unwrap();
        doc.add_stylesheet(&format!("html, body {{ margin: 0; background: #fff; }} {css}")).unwrap();
        let body = doc.create_element("body").unwrap();
        doc.append_child(0, body).unwrap();
        Self { doc, body }
    }

    fn element(&self, tag: &str, attrs: &[(&str, &str)]) -> u32 {
        let id = self.doc.create_element(tag).unwrap();
        for (k, v) in attrs {
            self.doc.set_attribute(id, k, v).unwrap();
        }
        self.doc.append_child(self.body, id).unwrap();
        id
    }

    fn pixels(&self) -> Vec<u8> {
        common::rasterize(self.doc.scene(), (W, H))
    }

    fn settled(&self, loaded: impl Fn(&Self, &[u8]) -> bool) -> Vec<u8> {
        let start = Instant::now();
        loop {
            let rgba = self.pixels();
            if loaded(self, &rgba) || start.elapsed() > Duration::from_secs(3) {
                return rgba;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn at(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * W + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

fn red(p: [u8; 4]) -> bool {
    p[0] > 200 && p[1] < 80 && p[2] < 80
}

fn white(p: [u8; 4]) -> bool {
    p[0] > 240 && p[1] > 240 && p[2] > 240
}

fn any_red(rgba: &[u8]) -> bool {
    rgba.chunks(4).any(|p| red([p[0], p[1], p[2], p[3]]))
}

fn data_url(svg: &str) -> String {
    let mut out = String::from("data:image/svg+xml,");
    for c in svg.chars() {
        match c {
            '%' | '#' | '<' | '>' | '"' | '\'' | ' ' => out.push_str(&format!("%{:02X}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

const SQUARE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><rect x="10" y="10" width="20" height="20" fill="#f00"/></svg>"##;

#[test]
fn svg_background_repeats_over_the_box() {
    let page = Page::new(&format!(
        ".bg {{ position: absolute; left: 0; top: 0; width: 200px; height: 120px; background-size: 40px 40px; background-image: url(\"{}\") }}",
        data_url(SQUARE)
    ));
    page.element("div", &[("class", "bg")]);
    let rgba = page.settled(|_, rgba| any_red(rgba));
    for row in 0..3 {
        for col in 0..5 {
            let (x, y) = (20 + 40 * col, 20 + 40 * row);
            assert!(red(at(&rgba, x, y)), "tile {col},{row} not painted: {:?}", at(&rgba, x, y));
            assert!(white(at(&rgba, x - 15, y - 15)), "tile {col},{row} corner: {:?}", at(&rgba, x - 15, y - 15));
        }
    }
    assert!(white(at(&rgba, 220, 20)), "painted outside the box");
}

#[test]
fn svg_background_tiles_follow_repeat_and_position() {
    let page = Page::new(&format!(
        ".bg {{ position: absolute; left: 0; top: 0; width: 200px; height: 120px; background: url(\"{}\") 20px 0 / 40px 40px repeat-x }}",
        data_url(SQUARE)
    ));
    page.element("div", &[("class", "bg")]);
    let rgba = page.settled(|_, rgba| any_red(rgba));
    assert!(red(at(&rgba, 0, 20)), "the tile left of the positioned one: {:?}", at(&rgba, 0, 20));
    for x in [40, 80, 120, 160] {
        assert!(red(at(&rgba, x, 20)), "tile at {x}: {:?}", at(&rgba, x, 20));
        assert!(white(at(&rgba, x, 60)), "repeat-x painted a second row at {x}");
    }
}

#[test]
fn svg_background_tile_is_clipped_to_its_size() {
    let overflowing = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><rect x="30" y="10" width="40" height="20" fill="#f00"/></svg>"##;
    let page = Page::new(&format!(
        ".bg {{ position: absolute; left: 0; top: 0; width: 200px; height: 120px; background: url(\"{}\") no-repeat }}",
        data_url(overflowing)
    ));
    page.element("div", &[("class", "bg")]);
    let rgba = page.settled(|_, rgba| any_red(rgba));
    assert!(red(at(&rgba, 35, 20)), "{:?}", at(&rgba, 35, 20));
    assert!(white(at(&rgba, 50, 20)), "drawn past the image's edge: {:?}", at(&rgba, 50, 20));
}

#[test]
fn tiny_tiles_of_a_complex_svg_stay_bounded() {
    let rects: String = (0..50).map(|i| format!(r##"<rect x="{}" y="0" width="0.1" height="4" fill="#f00"/>"##, f64::from(i) * 0.08)).collect();
    let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4">{rects}</svg>"#);
    let url = data_url(&svg);
    let page = Page::new(&format!(
        ".bg {{ position: absolute; left: 0; top: 0; width: 240px; height: 160px; background: url(\"{url}\") 0 0 / 4px 4px }} img {{ position: absolute; left: 0; top: 0; width: 40px; height: 40px }}"
    ));
    page.element("div", &[("class", "bg")]);
    page.element("img", &[("src", &url)]);
    page.settled(|_, rgba| red(at(rgba, 20, 20)));
    let commands = page.doc.scene().commands.len();
    assert!(commands < 20_000, "{commands} commands for 2400 tiles of 50 rects");
}
