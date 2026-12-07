use std::collections::BTreeSet;

use acde::gpu::RenderCommand;
use acde::render::Options;

use crate::common;
use common::Doc;

const LABEL: &str = "Chalk & Charcoal";

fn baselines(doc: &Doc) -> usize {
    let ys: BTreeSet<i64> = doc
        .scene()
        .commands
        .iter()
        .filter_map(|c| match c {
            RenderCommand::GlyphRun(run) => run.glyphs.first().map(|g| (run.transform * kurbo::Point::new(g.x.into(), g.y.into())).y.round() as i64),
            _ => None,
        })
        .collect();
    ys.len()
}

fn row(doc: &Doc, list: u32) -> u32 {
    let row = doc.create_element("div").unwrap();
    doc.set_attribute(row, "class", "row").unwrap();
    let span = doc.create_element("span").unwrap();
    let text = doc.create_text(LABEL).unwrap();
    doc.append_child(span, text).unwrap();
    doc.append_child(row, span).unwrap();
    let first = doc.children(list).unwrap().first().copied();
    doc.insert_before(list, row, first).unwrap();
    text
}

#[test]
fn rows_measured_at_their_min_content_width_are_still_painted_on_one_line() {
    let doc = Doc::new(600, 400, 1.0, &Options::default()).unwrap();
    doc.add_stylesheet(
        "html, body { margin: 0 } body { font: 12px/16px monospace }
         .col { display: flex; flex-direction: column } .flex { display: flex }
         .list { display: flex; flex-direction: column; max-height: 40px } .row { display: flex }",
    )
    .unwrap();
    let body = doc.create_element("body").unwrap();
    doc.append_child(0, body).unwrap();
    let mut parent = body;
    for class in ["col", "flex", "list"] {
        let el = doc.create_element("div").unwrap();
        doc.set_attribute(el, "class", class).unwrap();
        doc.append_child(parent, el).unwrap();
        parent = el;
    }
    let list = parent;
    let mut texts = vec![row(&doc, list), row(&doc, list), row(&doc, list)];
    doc.commit();
    for added in 0..3 {
        texts.push(row(&doc, list));
        doc.commit();
        for &text in &texts {
            let lines = doc.text_rects(text, 0, LABEL.len() as u32).unwrap().len();
            assert_eq!(lines, 1, "every label on one line after {} new row(s)", added + 1);
        }
        assert_eq!(baselines(&doc), texts.len(), "one painted baseline per row after {} new row(s)", added + 1);
    }
}

fn block(doc: &Doc, parent: u32, class: &str) -> u32 {
    let el = doc.create_element("div").unwrap();
    doc.set_attribute(el, "class", class).unwrap();
    doc.append_child(parent, el).unwrap();
    el
}

fn labelled(doc: &Doc, parent: u32, label: &str) -> (u32, u32) {
    let el = block(doc, parent, "line");
    let text = doc.create_text(label).unwrap();
    doc.append_child(el, text).unwrap();
    (el, text)
}

#[test]
fn a_shrink_to_fit_line_keeps_its_line_when_a_sibling_text_is_replaced() {
    const SIZE: &str = "1920 x 1080 px - PNG";
    const OUTCOME: &str = "8 bits per channel - sRGB IEC61966-2.1 embedded";
    let doc = Doc::new(800, 300, 1.0, &Options::default()).unwrap();
    doc.add_stylesheet(
        "html, body { margin: 0 } body { font: 12px/16px monospace }
         .grid { display: grid; width: 700px } .row { display: flex }
         .preview { display: flex; flex-direction: column; align-items: center; min-width: 260px }",
    )
    .unwrap();
    let body = doc.create_element("body").unwrap();
    doc.append_child(0, body).unwrap();
    let preview = block(&doc, block(&doc, block(&doc, body, "grid"), "row"), "preview");
    let (_, size) = labelled(&doc, preview, SIZE);
    let (outcome, mut old) = labelled(&doc, preview, OUTCOME);
    doc.commit();
    assert_eq!(doc.text_rects(size, 0, SIZE.len() as u32).unwrap().len(), 1);
    for round in 1..=3 {
        doc.release(old).unwrap();
        let text = doc.create_text(OUTCOME).unwrap();
        doc.append_child(outcome, text).unwrap();
        doc.commit();
        let lines = doc.text_rects(size, 0, SIZE.len() as u32).unwrap();
        assert_eq!(lines.len(), 1, "the size line stays on one line after the outcome text is replaced {round} time(s): {lines:?}");
        assert_eq!(doc.text_rects(text, 0, OUTCOME.len() as u32).unwrap().len(), 1);
        assert_eq!(baselines(&doc), 2, "two painted baselines after {round} replacement(s)");
        old = text;
    }
}
