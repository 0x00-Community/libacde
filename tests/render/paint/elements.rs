use acde::gpu::RenderCommand;
use acde::render::{Options, Rect};

use crate::common;
use common::{Doc, near};

const W: u32 = 480;
const H: u32 = 320;

fn page(html: &str) -> Doc {
    let doc = Doc::new(W, H, 1.0, &Options::default()).unwrap();
    doc.dom.parse_document(html).unwrap();
    doc.commit();
    doc
}

fn rect(doc: &Doc, id: &str) -> Rect {
    doc.rect(doc.dom.get_element_by_id(id)).unwrap()
}

fn pixels(doc: &Doc) -> Vec<u8> {
    common::rasterize(doc.scene(), (W, H))
}

fn rgb(pixels: &[u8], x: f64, y: f64) -> [u8; 3] {
    let i = ((y as usize) * W as usize + x as usize) * 4;
    [pixels[i], pixels[i + 1], pixels[i + 2]]
}

const FIELDSET: &str = "<!doctype html><style>
    body { margin: 0; font: 16px/20px monospace; }
    fieldset { margin: 10px; padding: 8px; border: 4px solid rgb(255, 0, 0); width: 300px; }
    legend { padding: 0 2px; }
    .item { width: 50px; height: 30px; }
</style>";

#[test]
fn legend_of_a_flex_fieldset_sits_on_the_border_not_in_the_row() {
    let doc = page(&format!(
        "{FIELDSET}<style>fieldset {{ display: flex; gap: 6px; }}</style>
        <fieldset id=f><legend id=l>Title</legend><div class=item id=a></div><div class=item id=b></div></fieldset>"
    ));
    let (f, l, a, b) = (rect(&doc, "f"), rect(&doc, "l"), rect(&doc, "a"), rect(&doc, "b"));
    assert!(near(l.y, f.y), "the legend's top is the fieldset's: {l:?} {f:?}");
    assert!(near(l.height, 20.0), "{l:?}");
    assert!(near(l.x, f.x + 4.0 + 8.0), "the legend starts at the content edge: {l:?} {f:?}");
    assert!(l.width < 100.0, "the legend shrinks to fit: {l:?}");
    assert!(near(a.x, f.x + 4.0 + 8.0), "the first item starts the row: {a:?} {f:?}");
    assert!(near(b.x, a.x + 50.0 + 6.0), "the items share one row: {a:?} {b:?}");
    assert!(near(a.y, b.y), "{a:?} {b:?}");
    assert!(near(a.y, f.y + 20.0 + 8.0), "the row starts below the legend: {a:?} {f:?}");
    assert!(near(f.height, 20.0 + 8.0 + 30.0 + 8.0 + 4.0), "{f:?}");
}

#[test]
fn legend_of_a_block_fieldset_is_above_the_content() {
    let doc = page(&format!("{FIELDSET}<fieldset id=f><legend id=l>Title</legend><div class=item id=a></div></fieldset>"));
    let (f, l, a) = (rect(&doc, "f"), rect(&doc, "l"), rect(&doc, "a"));
    assert!(near(l.y, f.y), "{l:?} {f:?}");
    assert!(l.width < 100.0, "the legend shrinks to fit: {l:?}");
    assert!(near(a.y, f.y + 20.0 + 8.0), "{a:?} {f:?}");
    assert!(near(f.height, 20.0 + 8.0 + 30.0 + 8.0 + 4.0), "{f:?}");
}

#[test]
fn a_thick_border_centres_the_legend() {
    let doc = page(&format!(
        "{FIELDSET}<style>fieldset {{ border-width: 30px; }}</style>
        <fieldset id=f><legend id=l>Title</legend><div class=item id=a></div></fieldset>"
    ));
    let (f, l, a) = (rect(&doc, "f"), rect(&doc, "l"), rect(&doc, "a"));
    assert!(near(l.y, f.y + 5.0), "{l:?} {f:?}");
    assert!(near(a.y, f.y + 30.0 + 8.0), "{a:?} {f:?}");
}

#[test]
fn floated_or_positioned_legends_are_not_rendered_legends() {
    let doc = page(&format!(
        "{FIELDSET}<style>#l {{ float: left; }}</style>
        <fieldset id=f><legend id=l>Title</legend><div class=item id=a></div></fieldset>"
    ));
    let (f, l) = (rect(&doc, "f"), rect(&doc, "l"));
    assert!(near(l.y, f.y + 4.0 + 8.0), "a floated legend is in the content: {l:?} {f:?}");
}

#[test]
fn a_definite_height_keeps_the_border_box() {
    let doc = page(&format!(
        "{FIELDSET}<style>fieldset {{ height: 100px; }}</style>
        <fieldset id=f><legend id=l>Title</legend><div class=item id=a></div></fieldset>"
    ));
    let f = rect(&doc, "f");
    assert!(near(f.height, 100.0 + 8.0 + 8.0 + 4.0 + 4.0), "{f:?}");
}

#[test]
fn the_border_is_centred_on_the_legend_and_open_behind_it() {
    let doc = page(&format!(
        "{FIELDSET}<style>legend {{ color: transparent; }}</style>
        <fieldset id=f><legend id=l>Title</legend><div class=item id=a></div></fieldset>"
    ));
    let (f, l) = (rect(&doc, "f"), rect(&doc, "l"));
    let px = pixels(&doc);
    let mid = l.y + l.height / 2.0;
    let red = |p: [u8; 3]| p[0] > 200 && p[1] < 60 && p[2] < 60;
    assert!(red(rgb(&px, f.x + 1.0, mid)), "the left border reaches the legend's middle");
    assert!(!red(rgb(&px, f.x + 1.0, f.y + 1.0)), "nothing above the border line");
    assert!(red(rgb(&px, l.x + l.width + 10.0, mid)), "the top border runs at the legend's middle");
    assert!(!red(rgb(&px, l.x + l.width / 2.0, mid)), "no border behind the legend");
}

fn glyph_xs(doc: &Doc) -> Vec<f64> {
    doc.scene()
        .commands
        .iter()
        .filter_map(|c| match c {
            RenderCommand::GlyphRun(run) => run.glyphs.first().map(|g| (run.transform * kurbo::Point::new(g.x.into(), g.y.into())).x),
            _ => None,
        })
        .collect()
}

#[test]
fn ordered_markers_keep_their_space_before_the_text() {
    let doc = page(
        "<!doctype html><style>body { margin: 0; font: 20px monospace; } ol, ul { margin: 0; padding-left: 100px; }</style>
        <span id=probe>1. </span><ol id=o><li>abc</li></ol>",
    );
    let probe = doc.dom.first_child(doc.dom.get_element_by_id("probe")).unwrap();
    let advance = doc.text_rects(probe, 0, 2).unwrap()[0].width / 2.0;
    let xs = glyph_xs(&doc);
    let (text, marker) = (xs[xs.len() - 2], xs[xs.len() - 1]);
    assert!(near(text, 100.0), "{xs:?}");
    assert!(near(text - marker, 3.0 * advance), "\"1. \" ends where the text starts: {xs:?}, advance {advance}");
}

#[test]
fn the_gap_follows_the_legend_when_it_changes() {
    let doc = Doc::new(W, H, 1.0, &Options { verify_paint: Some(true), ..Options::default() }).unwrap();
    let rows: String = (0..16).map(|i| format!("<div>row {i}</div>")).collect();
    doc.dom
        .parse_document(&format!(
            "{FIELDSET}<style>legend {{ color: transparent; }} div {{ height: 4px; overflow: hidden; }}</style>
            <fieldset id=f><legend id=l>T</legend>{rows}</fieldset>"
        ))
        .unwrap();
    doc.commit();
    let before = rect(&doc, "l");
    pixels(&doc);
    let text = doc.dom.first_child(doc.dom.get_element_by_id("l")).unwrap();
    doc.set_data(text, "A much longer title").unwrap();
    doc.commit();
    let (f, l) = (rect(&doc, "f"), rect(&doc, "l"));
    assert!(l.width > before.width + 50.0, "{before:?} {l:?}");
    let px = pixels(&doc);
    assert_eq!(doc.stats().paint_mismatches, 0, "incremental frame differs from a full recording");
    let red = |p: [u8; 3]| p[0] > 200 && p[1] < 60 && p[2] < 60;
    let mid = l.y + l.height / 2.0;
    assert!(!red(rgb(&px, l.x + l.width - 4.0, mid)), "no border behind the longer legend");
    assert!(red(rgb(&px, f.x + f.width - 10.0, mid)), "the border after it");
}

#[test]
fn css_supports_answers_from_the_parser() {
    let doc = page("<!doctype html><p>x</p>");
    let dom = &doc.dom;
    assert!(dom.css_supports("(display: grid)").unwrap());
    assert!(dom.css_supports("display: grid").unwrap(), "a bare declaration");
    assert!(dom.css_supports("(display: grid) and (not (display: nope))").unwrap());
    assert!(dom.css_supports("selector(:hover)").unwrap());
    assert!(!dom.css_supports("selector(:nope)").unwrap());
    assert!(!dom.css_supports("(no-such-property: zzz)").unwrap());
    assert!(!dom.css_supports("").unwrap());
    assert!(dom.css_supports_declaration("display", "grid").unwrap());
    assert!(dom.css_supports_declaration("--anything", "1 2 3").unwrap());
    assert!(!dom.css_supports_declaration("no-such-property", "zzz").unwrap());
    assert!(!dom.css_supports_declaration("display", "nope").unwrap());
    assert!(!dom.css_supports_declaration("color", "red !important").unwrap(), "no !important in the two-argument form");
    assert!(!dom.css_supports_declaration(" color", "red").unwrap());
    for property in ["", "123", "color:", "(color"] {
        assert!(!dom.css_supports_declaration(property, "red").unwrap(), "{property:?} is not a property name");
    }
}

#[test]
fn the_root_element_measures_the_viewport() {
    let root = |doc: &Doc| doc.dom.metrics(doc.dom.query_selector(doc.dom.document(), "html").unwrap()).unwrap().unwrap();
    let tall = page("<!doctype html><style>body { margin: 0; }</style><div style='height: 1000px'></div>");
    let m = root(&tall);
    assert_eq!((m.client_width, m.client_height), (480.0, 320.0), "clientHeight of the root is the viewport's, not the content's");
    assert_eq!((m.scroll_width, m.scroll_height), (480.0, 1000.0));
    let short = page("<!doctype html><style>body { margin: 0; }</style><div style='height: 100px'></div>");
    let m = root(&short);
    assert_eq!((m.client_width, m.client_height), (480.0, 320.0));
    assert_eq!((m.scroll_width, m.scroll_height), (480.0, 320.0), "scrollHeight of the root is at least the viewport's");
}

#[test]
fn a_text_input_keeps_its_text_out_of_its_ancestors_overflow() {
    let doc = page(
        "<!doctype html><style>body { margin: 0; } #box { width: 200px; overflow: hidden; } \
         input { box-sizing: border-box; width: 100%; padding: 0 11px; }</style>\
         <div id=box><input value='a long value that is far wider than the two hundred pixels of its field'></div>",
    );
    let metrics = |selector: &str| doc.dom.metrics(doc.dom.query_selector(doc.dom.document(), selector).unwrap()).unwrap().unwrap();
    let field = metrics("#box");
    assert_eq!((field.client_width, field.scroll_width), (200.0, 200.0), "the input clips its text to its own box");
    assert_eq!(metrics("html").scroll_width, 480.0);
}

#[test]
fn noscript_takes_no_room_because_scripts_run() {
    let doc = page("<!doctype html><style>body { margin: 0; }</style><noscript><p>Enable JavaScript</p></noscript><div id='after' style='height: 10px'></div>");
    assert_eq!(rect(&doc, "after").y, 0.0, "<noscript> is display: none when scripting is enabled, as browsers do");
}

#[test]
fn a_noscript_outside_the_html_namespace_is_displayed() {
    let doc = page("<!doctype html><style>body { margin: 0; font: 16px/20px monospace; }</style><math><noscript>x</noscript></math><div id='after'></div>");
    assert!(rect(&doc, "after").y > 0.0, "the UA rule hides only the HTML <noscript>, as browsers do");
}

const TABLE_PARTS: &str = "<!doctype html><style>body { margin: 0; font: 16px/20px monospace; }</style>";

#[test]
fn a_table_cell_outside_a_table_is_as_wide_as_its_text_in_a_zero_width_box() {
    let doc = page(&format!(
        "{TABLE_PARTS}<span id='text' style='white-space: nowrap'>Hello world</span>
         <div style='width: 0'><div id='cell' style='display: table-cell; white-space: nowrap'>Hello world</div></div>"
    ));
    let (cell, text) = (rect(&doc, "cell"), rect(&doc, "text"));
    let shrunk = cell.width > 0.0 && near(cell.width, text.width);
    assert!(shrunk, "an anonymous table shrinks to its cell's text, as browsers do: {} vs {}", cell.width, text.width);
}

#[test]
fn table_parts_outside_a_table_share_one_anonymous_table() {
    let doc = page(&format!(
        "{TABLE_PARTS}<div><span id='a' style='display: table-cell'>a</span> <span id='b' style='display: table-cell'>b</span></div>
         <div><div style='display: table-row'><div id='c' style='display: table-cell'>c</div><div id='d' style='display: table-cell'>d</div></div></div>"
    ));
    let [a, b, c, d] = ["a", "b", "c", "d"].map(|id| rect(&doc, id));
    assert!(near(a.y, b.y) && b.x > a.x, "consecutive cells are one row of one table");
    assert!(near(c.y, d.y) && d.x > c.x, "a row outside a table is wrapped in a table too");
}

#[test]
fn a_scroll_area_table_around_blocks_is_as_tall_as_its_items() {
    let doc = page(&format!(
        "{TABLE_PARTS}<style>.item {{ height: 30px; }}</style>
         <div style='position: relative; overflow: hidden; width: 220px; height: 200px'>
         <div id='viewport' style='overflow-x: hidden; overflow-y: scroll; width: 100%; height: 100%'>
         <div id='content' style='min-width: 100%; display: table'><div>{}</div></div></div></div>
         <div id='plain' style='display: table; background: rgb(0, 128, 0)'><div style='height: 40px'>x</div></div>",
        (0..20).map(|i| format!("<div class='item' id='item{i}'>Conversation {i}</div>")).collect::<String>()
    ));
    let content = rect(&doc, "content");
    assert_eq!((content.width, content.height), (220.0, 600.0), "block children of a table get an anonymous row and cell, as in browsers");
    let item = rect(&doc, "item19");
    assert_eq!((item.y, item.width), (570.0, 220.0));
    let viewport = doc.dom.get_element_by_id("viewport");
    assert_eq!(doc.dom.metrics(viewport).unwrap().unwrap().scroll_height, 600.0);
    doc.dom.scroll_to(viewport, 0.0, 100.0, false).unwrap();
    doc.commit();
    assert_eq!(doc.dom.hit_test(50.0, 45.0), Some(doc.dom.get_element_by_id("item4")), "y 145 in the list is the fifth item");
    let plain = rect(&doc, "plain");
    assert_eq!(plain.height, 40.0);
    assert_eq!(rgb(&pixels(&doc), 2.0, plain.y + 30.0), [0, 128, 0], "the table's background is painted");
}

#[test]
fn a_flex_table_cell_lays_out_its_icons() {
    let doc = page(&format!(
        "{TABLE_PARTS}<style>table {{ border-collapse: collapse; }} td {{ padding: 0; }} svg {{ display: block; }}
         .icon {{ width: 24px; height: 24px; }} button {{ padding: 0; border: 0; background: none; }}</style>
         <table><tr><td>job</td><td id='cell' style='display: flex; flex-direction: row; gap: 16px'>
         <a id='view' href='#'><svg id='eye' class='icon' viewBox='0 0 24 24'><path d='M2 12h20' stroke='blue'/></svg></a>
         <form id='form' style='display: inline'><button id='delete'><svg id='bin' class='icon' viewBox='0 0 24 24'><path d='M2 12h20' stroke='blue'/></svg></button></form>
         </td></tr></table>"
    ));
    let [cell, eye, form, bin] = ["cell", "eye", "form", "bin"].map(|id| rect(&doc, id));
    assert_eq!((eye.width, eye.height), (24.0, 24.0), "a td with display: flex is a flex container in an anonymous cell, as in Chrome");
    assert_eq!((bin.width, bin.height), (24.0, 24.0));
    assert!(near(eye.x, cell.x) && near(form.x, eye.x + 24.0 + 16.0), "the icons are laid out in a row with the gap: {eye:?} {form:?}");
    assert!(near(bin.x, form.x));
    assert!(near(cell.width, 24.0 + 16.0 + 24.0), "{cell:?}");
}

#[test]
fn a_mermaid_label_in_a_foreign_object_is_as_wide_as_its_text() {
    let doc = page(&format!(
        "{TABLE_PARTS}<span id='text' style='white-space: nowrap'>Start here</span>
         <svg width='300' height='100'><foreignObject width='0' height='0'>
         <div xmlns='http://www.w3.org/1999/xhtml' id='label'
         style='display: table-cell; white-space: nowrap; line-height: 1.5; max-width: 200px; text-align: center'>
         <span>Start here</span></div></foreignObject></svg>"
    ));
    let (label, text) = (rect(&doc, "label"), rect(&doc, "text"));
    let rounded_up = label.width >= text.width && label.width < text.width + 1.0;
    assert!(rounded_up, "Mermaid sizes its nodes by this width, whole pixels inside the SVG: {} vs {}", label.width, text.width);
}

#[test]
fn element_from_point_follows_the_viewport_scroll() {
    let doc = page(
        "<!doctype html><style>body { margin: 0; } #sp { height: 1000px; } button { display: block; width: 100px; height: 40px; }</style>
        <div id=sp></div><button id=far>Far</button>",
    );
    let (sp, far) = (doc.dom.get_element_by_id("sp"), doc.dom.get_element_by_id("far"));
    assert_eq!(doc.dom.hit_test(10.0, 110.0), Some(sp));
    doc.dom.scroll_to(doc.dom.document(), 0.0, 700.0, false).unwrap();
    doc.commit();
    assert_eq!(doc.dom.hit_test(10.0, 310.0), Some(far), "page y 1010 is the button once the viewport is scrolled by 700");
    assert_eq!(doc.dom.hit_test(10.0, 110.0), Some(sp));
    assert_eq!(doc.dom.hit_test_all(10.0, 310.0).first(), Some(&far));
}

#[test]
fn an_inline_svg_without_a_view_box_draws_in_css_pixels() {
    let doc = page(
        "<!doctype html><style>body { margin: 0; background: #fff; } svg { display: block; width: 100px; height: 100px; }</style>
        <svg><rect id=r x=10 y=10 width=30 height=30 fill=red /><circle cx=150 cy=50 r=20 fill=red /></svg>",
    );
    let px = pixels(&doc);
    assert_eq!(rgb(&px, 25.0, 25.0), [255, 0, 0]);
    assert_eq!(rgb(&px, 45.0, 45.0), [255, 255, 255], "not stretched to the 100px box");
    assert_eq!(rgb(&px, 135.0, 50.0), [255, 255, 255], "clipped to the svg's box");
    let r = rect(&doc, "r");
    assert!([(r.x, 10.0), (r.y, 10.0), (r.width, 30.0), (r.height, 30.0)].iter().all(|&(a, b)| near(a, b)), "{r:?}");
}

#[test]
fn simple_svg_images_paint_as_backgrounds_and_masks() {
    let svg = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 10 10'%3E%3Crect width='10' height='10' fill='red'/%3E%3C/svg%3E";
    let doc = page(&format!(
        "<!doctype html><style>body {{ margin: 0; background: #fff; }} div {{ width: 40px; height: 40px; }}
        #bg {{ background: url(\"{svg}\") no-repeat; background-size: 20px 20px; }}
        #mask {{ background: blue; mask-image: url(\"{svg}\"); mask-size: 20px 20px; mask-repeat: no-repeat; }}</style>
        <div id=bg></div><div id=mask></div>"
    ));
    doc.sync();
    doc.commit();
    let px = pixels(&doc);
    assert_eq!(rgb(&px, 10.0, 10.0), [255, 0, 0], "background");
    assert_eq!(rgb(&px, 30.0, 30.0), [255, 255, 255], "background-size");
    assert_eq!(rgb(&px, 10.0, 50.0), [0, 0, 255], "mask lets the blue through");
    assert_eq!(rgb(&px, 30.0, 70.0), [255, 255, 255], "outside the mask");
}

#[test]
fn parsed_scripts_keep_the_line_their_text_starts_on() {
    let doc = page("<!doctype html>\n<head>\n<script id=a>one()</script>\n<script\n  id=b>\ntwo()\n</script></head><body><p id=p>x</p></body>");
    let dom = &doc.dom;
    assert_eq!(dom.script_line(dom.get_element_by_id("a")).unwrap(), 3);
    assert_eq!(dom.script_line(dom.get_element_by_id("b")).unwrap(), 5, "the line the start tag ends on");
    assert_eq!(dom.script_line(dom.get_element_by_id("p")).unwrap(), 0, "not a script");
    let made = dom.create_element(acde::render::Ns::Html, "script").unwrap();
    assert_eq!(dom.script_line(made).unwrap(), 0, "not from the parser");
}
