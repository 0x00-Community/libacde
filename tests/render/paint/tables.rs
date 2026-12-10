use acde::render::Options;

use crate::common::{self, Doc, WaitFrame};

const W: u32 = 300;
const H: u32 = 200;

// 0x00-Community/libacde#65: rows had no box (a zero rect at the origin), so a click on a row failed
// with "the element is not displayed"; Chrome 158 gives the boxes below for the same page
const PAGE: &str = "<!doctype html><style>html, body { margin: 0; background: #fff; font: 14px sans-serif }
    table { border-spacing: 4px; margin: 10px } td { padding: 4px; width: 60px; height: 20px; background: #eee }
    tr:hover { background: #0f0 } tr:hover td { background: transparent }</style>
    <table id=t><tbody id=tb><tr id=r1><td id=c11>a</td><td id=c12>bb</td></tr><tr id=r2><td id=c21>c</td><td id=c22>d</td></tr></tbody></table>";

fn page() -> Doc {
    let doc = Doc::new(W, H, 1.0, &Options::default()).unwrap();
    doc.dom.parse_document(PAGE).unwrap();
    doc.commit();
    doc
}

fn rect(doc: &Doc, id: &str) -> [f64; 4] {
    let r = doc.rect(doc.dom.get_element_by_id(id)).unwrap();
    [r.x, r.y, r.width, r.height]
}

fn green(doc: &Doc, (x0, y0, x1, y1): (u32, u32, u32, u32)) -> usize {
    let rgba = common::rasterize(doc.scene(), (W, H));
    (y0..y1)
        .flat_map(|y| (x0..x1).map(move |x| (x, y)))
        .filter(|&(x, y)| matches!(&rgba[((y * W + x) * 4) as usize..][..3], [r, g, b] if *r < 80 && *g > 200 && *b < 80))
        .count()
}

#[test]
fn table_rows_and_row_groups_have_the_boxes_chrome_gives_them() {
    let doc = page();
    assert_eq!(rect(&doc, "t"), [10.0, 10.0, 148.0, 68.0]);
    assert_eq!(rect(&doc, "tb"), [14.0, 14.0, 140.0, 60.0], "the row group spans its rows");
    assert_eq!(rect(&doc, "r1"), [14.0, 14.0, 140.0, 28.0], "a row spans the columns over its own track");
    assert_eq!(rect(&doc, "r2"), [14.0, 46.0, 140.0, 28.0]);
    assert_eq!(rect(&doc, "c12"), [86.0, 14.0, 68.0, 28.0]);
}

#[test]
fn table_rows_and_cells_are_offset_from_their_table_as_in_chrome() {
    // offsetLeft / offsetTop were measured from the page ([14, 14] for r1)
    let doc = page();
    let t = doc.dom.get_element_by_id("t");
    for (name, offset) in [
        ("tb", [4.0, 4.0, 140.0, 60.0]),
        ("r1", [4.0, 4.0, 140.0, 28.0]),
        ("r2", [4.0, 36.0, 140.0, 28.0]),
        ("c11", [4.0, 4.0, 68.0, 28.0]),
        ("c22", [76.0, 36.0, 68.0, 28.0]),
    ] {
        let m = doc.metrics(doc.dom.get_element_by_id(name)).unwrap();
        assert_eq!([m.offset_left, m.offset_top, m.offset_width, m.offset_height], offset, "{name}: offsetLeft / Top / Width / Height");
        assert_eq!(m.offset_parent, Some(t), "{name}: offsetParent");
    }
}

#[test]
fn a_point_on_a_table_row_hits_the_row_and_hovers_it() {
    let doc = page();
    let row = doc.dom.get_element_by_id("r1");
    // the points a click on the row tries (js/page dev/inspect.ts `point`): its centre is in the
    // border-spacing between the cells, where Chrome hits the table, then a quarter in
    let [x, y, width, height] = rect(&doc, "r1");
    assert_eq!(doc.dom.hit_test(x + width / 2.0, y + height / 2.0), Some(doc.dom.get_element_by_id("t")), "as in Chrome");
    let hit = doc.dom.hit_test(x + width / 4.0, y + height / 2.0).unwrap();
    assert_eq!(hit, doc.dom.get_element_by_id("c11"));
    assert!(doc.dom.ancestors(hit).unwrap().contains(&row), "the cell hit is in the row");

    let handle = doc.handle();
    handle.commit();
    handle.wait_frame();
    assert_eq!(green(&doc, (14, 14, 154, 74)), 0);
    handle.pointer((x + width / 4.0) as f32, (y + height / 2.0) as f32);
    handle.wait_frame();
    assert_eq!(doc.dom.computed_style(row, "", "background-color").unwrap(), "rgb(0, 255, 0)", "tr:hover matches");
    let row_green = green(&doc, (14, 14, 154, 42));
    assert!(row_green >= 2 * 68 * 28 * 8 / 10, "{row_green} green px: the row's background shows behind both its cells");
    assert_eq!(green(&doc, (14, 46, 154, 74)), 0, "the other row is not hovered");
}

#[test]
fn a_table_row_hidden_later_has_no_box() {
    let doc = page();
    let row = doc.dom.get_element_by_id("r2");
    assert_eq!(rect(&doc, "r2"), [14.0, 46.0, 140.0, 28.0]);
    doc.set_attribute(row, "style", "display: none").unwrap();
    doc.commit();
    assert_eq!(rect(&doc, "r2"), [0.0; 4], "as in Chrome");
    assert_eq!(rect(&doc, "tb"), [14.0, 14.0, 140.0, 28.0]);
}
