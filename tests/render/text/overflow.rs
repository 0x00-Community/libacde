use acde::gpu::RenderCommand;

use crate::common;
use common::{Doc, TEST_FONT_FACE};

const WORDS: [&str; 12] = ["Retry", "Cancel", "Install", "Open", "Update", "Remove", "Settings", "Delete", "Rename", "Share", "Export", "Import"];

fn glyphs(doc: &Doc) -> usize {
    doc.scene()
        .commands
        .iter()
        .map(|c| match c {
            RenderCommand::GlyphRun(run) => run.glyphs.len(),
            _ => 0,
        })
        .sum()
}

fn labels(scale: f32, label: &str) -> usize {
    let doc = Doc::new((900.0 * scale) as u32, (200.0 * scale) as u32, scale, &common::test_font_options()).unwrap();
    let buttons: String = WORDS.iter().map(|w| format!("<button><span class=body><span class=label>{w}</span></span></button>")).collect();
    doc.dom
        .parse_document(&format!(
            "<!doctype html><style>{TEST_FONT_FACE}
                body {{ margin: 3px 0 0 3.3px; display: flex; flex-wrap: wrap; gap: 7.3px; font: 600 13px TestSans }}
                button {{ display: flex; padding: 0 14px; height: 32px; align-items: center; border: 1px solid #ccc; background: #fff;
                          font: inherit; white-space: nowrap; flex: 0 0 auto }}
                .body {{ display: flex; min-width: 0 }}
                .label {{ display: block; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; {label} }}
            </style>{buttons}"
        ))
        .unwrap();
    doc.commit();
    doc.settle_fonts(1);
    doc.commit();
    glyphs(&doc)
}

#[test]
fn a_box_as_wide_as_its_text_does_not_end_in_an_ellipsis_at_any_scale() {
    let letters: usize = WORDS.iter().map(|w| w.len()).sum();
    for scale in [1.0, 1.5, 2.0, 3.0] {
        assert_eq!(labels(scale, ""), letters, "every letter is drawn and no \"…\" at scale {scale}");
    }
}

#[test]
fn a_box_narrower_than_its_text_still_ends_in_an_ellipsis() {
    for scale in [1.0, 1.5, 2.0, 3.0] {
        let drawn = labels(scale, "max-width: 24px");
        assert!(drawn < 6 * WORDS.len(), "each label keeps a few letters and \"…\" at scale {scale}: {drawn}");
        assert!(drawn >= 2 * WORDS.len(), "at least a letter and \"…\" each at scale {scale}: {drawn}");
    }
}
