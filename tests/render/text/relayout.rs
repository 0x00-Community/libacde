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
