use acde::render::Options;

use crate::common;
use common::Doc;

const W: u32 = 120;
const H: u32 = 100;

struct Painted {
    rgba: Vec<u8>,
}

impl Painted {
    fn of(css: &str) -> Self {
        let doc = Doc::new(W, H, 1.0, &Options::default()).unwrap();
        doc.add_stylesheet("html, body { margin: 0; height: 100%; background: #fff; }").unwrap();
        doc.add_stylesheet(css).unwrap();
        let body = doc.create_element("body").unwrap();
        doc.append_child(0, body).unwrap();
        let el = doc.create_element("div").unwrap();
        doc.set_attribute(el, "class", "el").unwrap();
        doc.append_child(body, el).unwrap();
        Self { rgba: common::rasterize(doc.scene(), (W, H)) }
    }

    fn at(&self, x: u32, y: u32) -> [u8; 3] {
        let i = ((y * W + x) * 4) as usize;
        [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2]]
    }

    fn count(&self, keep: impl Fn([u8; 3]) -> bool) -> u32 {
        self.rgba.chunks(4).filter(|p| keep([p[0], p[1], p[2]])).count() as u32
    }
}

fn red(p: [u8; 3]) -> bool {
    p[0] > 200 && p[1] < 80 && p[2] < 80
}

fn blue(p: [u8; 3]) -> bool {
    p[0] < 80 && p[1] < 80 && p[2] > 200
}

const CORNER: &str = ".el { position: absolute; left: 50px; top: 40px; width: 20px; height: 20px; border-radius: 100%; box-shadow: 0 0 0 40px #f00; \
                      clip-path: inset(50% -10px 0 50%); }";

#[test]
fn clip_path_clips_the_outer_box_shadow() {
    let painted = Painted::of(CORNER);
    let shown = painted.count(red);
    assert!(shown <= 20 * 10, "{shown} red px: only the clip-path's 20x10 px may show the shadow (the tab corner of Obsidian)");
    assert!(shown >= 20 * 10 / 2, "{shown} red px: the shadow still shows inside the clip-path, around the circle");
    assert!(red(painted.at(77, 55)), "the shadow inside the clip-path, right of the circle: {:?}", painted.at(77, 55));
    assert!(!red(painted.at(65, 55)), "the circle itself has no shadow under it: {:?}", painted.at(65, 55));
    for (x, y) in [(30, 30), (50, 35), (90, 50), (55, 50), (60, 75)] {
        assert_eq!(painted.at(x, y), [255, 255, 255], "({x}, {y}) is outside the clip-path");
    }
}

#[test]
fn clip_path_clips_the_outline() {
    let painted = Painted::of(
        ".el { position: absolute; left: 40px; top: 30px; width: 40px; height: 40px; background: #00f; outline: 10px solid #f00; \
         clip-path: inset(0 0 0 50%); }",
    );
    assert_eq!(painted.count(red), 0, "the outline lies wholly outside the border box the clip-path keeps");
    let shown = painted.count(blue);
    assert!((20 * 40 * 9 / 10..=20 * 40 * 11 / 10).contains(&shown), "{shown} blue px: the right half of the box");
}

#[test]
fn overflow_clip_leaves_the_elements_own_shadow_and_outline() {
    let painted = Painted::of(
        ".el { position: absolute; left: 40px; top: 30px; width: 40px; height: 40px; overflow: hidden; box-shadow: 0 0 0 8px #f00; \
         outline: 4px solid #00f; outline-offset: 10px; }",
    );
    assert!(red(painted.at(36, 50)), "the shadow outside an overflow: hidden box: {:?}", painted.at(36, 50));
    assert!(blue(painted.at(28, 50)), "the outline outside an overflow: hidden box: {:?}", painted.at(28, 50));
}
