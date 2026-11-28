use acde::render::Options;

use crate::common;
use common::Doc;

const W: u32 = 120;
const H: u32 = 80;

fn count(doc: &Doc, keep: impl Fn(&[u8]) -> bool) -> u32 {
    common::rasterize(doc.scene(), (W, H)).chunks(4).filter(|p| keep(p)).count() as u32
}

#[test]
fn a_negative_z_index_child_paints_in_its_fixed_parents_stacking_context() {
    let doc = Doc::new(W, H, 1.0, &Options::default()).unwrap();
    doc.add_stylesheet(
        "html, body { margin: 0; height: 100%; background: #fff; }
         .bar { position: fixed; z-index: 20; top: 0; left: 0; width: 40px; height: 20px; background: #00f; }
         .bar::before { content: ''; position: fixed; z-index: -1; top: 0; left: 0; right: 0; height: 20px; background: #f00; }",
    )
    .unwrap();
    let body = doc.create_element("body").unwrap();
    doc.append_child(0, body).unwrap();
    let bar = doc.create_element("div").unwrap();
    doc.set_attribute(bar, "class", "bar").unwrap();
    doc.append_child(body, bar).unwrap();
    let red = count(&doc, |p| p[0] > 200 && p[1] < 80 && p[2] < 80);
    let blue = count(&doc, |p| p[0] < 80 && p[1] < 80 && p[2] > 200);
    assert!(red >= W * 20 * 9 / 10, "{red} red px: the band must show above the page background and the bar's own background");
    assert!(red <= W * 20 * 11 / 10, "{red} red px: the band is only as tall as the bar");
    assert!(blue < 40 * 20 / 10, "{blue} blue px: the bar's background paints below its negative z-index child");
}
