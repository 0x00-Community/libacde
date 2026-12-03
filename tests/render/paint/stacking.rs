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

#[test]
fn a_negative_z_index_child_paints_under_its_stacking_roots_in_flow_content() {
    let doc = Doc::new(W, H, 1.0, &Options::default()).unwrap();
    doc.add_stylesheet(
        "html, body { margin: 0; height: 100%; background: #fff; }
         .bar { position: fixed; z-index: 20; top: 0; left: 0; width: 40px; height: 20px; background: #00f; }
         .bar::before { content: ''; position: fixed; z-index: -1; top: 0; left: 0; right: 0; height: 20px; background: #f00; }
         .ink { width: 10px; height: 20px; background: #0f0; }",
    )
    .unwrap();
    let body = doc.create_element("body").unwrap();
    doc.append_child(0, body).unwrap();
    let bar = doc.create_element("div").unwrap();
    doc.set_attribute(bar, "class", "bar").unwrap();
    doc.append_child(body, bar).unwrap();
    let ink = doc.create_element("div").unwrap();
    doc.set_attribute(ink, "class", "ink").unwrap();
    doc.append_child(bar, ink).unwrap();
    let green = count(&doc, |p| p[0] < 80 && p[1] > 200 && p[2] < 80);
    let red = count(&doc, |p| p[0] > 200 && p[1] < 80 && p[2] < 80);
    assert!(green >= 10 * 20 * 9 / 10, "{green} green px: the bar's in-flow child paints above its negative z-index child");
    assert!(red >= (W - 10) * 20 * 9 / 10, "{red} red px: the band shows beside the child");
}

#[test]
fn a_negative_z_index_child_paints_under_its_stacking_roots_own_text() {
    let dark = |band: &str| {
        let doc = Doc::new(W, H, 1.0, &Options::default()).unwrap();
        doc.add_stylesheet(&format!(
            "html, body {{ margin: 0; height: 100%; background: #fff; }}
             .bar {{ position: fixed; z-index: 20; top: 0; left: 0; width: 100px; height: 40px; color: #000; font: 30px sans-serif; }} {band}"
        ))
        .unwrap();
        let body = doc.create_element("body").unwrap();
        doc.append_child(0, body).unwrap();
        let bar = doc.create_element("div").unwrap();
        doc.set_attribute(bar, "class", "bar").unwrap();
        doc.append_child(body, bar).unwrap();
        doc.append_child(bar, doc.create_text("MMMM").unwrap()).unwrap();
        let red = count(&doc, |p| p[0] > 200 && p[1] < 80 && p[2] < 80);
        (count(&doc, |p| p[0] < 60 && p[1] < 60 && p[2] < 60), red)
    };
    let (alone, _) = dark("");
    let (over, red) = dark(".bar::before { content: ''; position: fixed; z-index: -1; top: 0; left: 0; right: 0; height: 40px; background: #f00; }");
    assert!(alone > 100, "{alone} dark px: the bar's text paints");
    assert_eq!(over, alone, "the bar's text paints above its negative z-index child");
    assert!(red > W * 40 / 2, "{red} red px: the band shows around the text");
}

#[test]
fn a_fixed_submenu_of_a_scrolling_fixed_menu_is_not_clipped_by_the_menu() {
    let doc = Doc::new(W, H, 1.0, &Options::default()).unwrap();
    doc.add_stylesheet(
        "html, body { margin: 0; height: 100%; background: #fff; }
         .menu { position: fixed; z-index: 50; top: 0; left: 0; width: 40px; height: 30px; overflow-y: auto; background: #ccc; }
         .item { position: relative; height: 10px; }
         .sub { position: fixed; z-index: 50; top: 40px; left: 60px; width: 40px; height: 30px; background: #00f; }",
    )
    .unwrap();
    let body = doc.create_element("body").unwrap();
    doc.append_child(0, body).unwrap();
    let mut parent = body;
    for class in ["menu", "item", "sub"] {
        let el = doc.create_element("div").unwrap();
        doc.set_attribute(el, "class", class).unwrap();
        doc.append_child(parent, el).unwrap();
        parent = el;
    }
    let blue = count(&doc, |p| p[0] < 80 && p[1] < 80 && p[2] > 200);
    assert!(blue >= 40 * 30 * 9 / 10, "{blue} blue px: the submenu (containing block: the viewport) shows outside the menu's scrollport");
}
