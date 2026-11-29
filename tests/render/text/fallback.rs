//! A character no font of the page has and the script's font does not have either falls back
//! through the system's cascade list, as in Chrome (#60): ⌘ ⌥ ⌃ ⌫ ✓ ☀ ⎋ are not drawn as the
//! missing-glyph box.

use acde::gpu::RenderCommand;
use acde::render::Options;

use crate::common;
use common::Doc;

fn glyph_ids(html: &str) -> Vec<u32> {
    let doc = Doc::new(800, 200, 1.0, &Options::default()).unwrap();
    doc.dom.parse_document(&format!("<!doctype html><style>body {{ margin: 0; font: 24px sans-serif }}</style>{html}")).unwrap();
    doc.commit();
    doc.scene()
        .commands
        .iter()
        .flat_map(|c| match c {
            RenderCommand::GlyphRun(run) => run.glyphs.iter().map(|g| g.id).collect(),
            _ => Vec::new(),
        })
        .collect()
}

#[cfg(target_os = "macos")]
const SYMBOLS: [&str; 7] = ["⌘", "⌥", "⌃", "⌫", "✓", "☀", "⎋"];

#[cfg(target_os = "macos")]
fn all_drawn(case: &str, html: &str) {
    let ids = glyph_ids(html);
    assert!(!ids.is_empty(), "{case}: something is drawn");
    assert!(ids.iter().all(|&id| id != 0), "{case}: no missing-glyph box: {ids:?}");
}

/// The block holds the symbol alone: its run has script Common
#[cfg(target_os = "macos")]
#[test]
fn a_symbol_alone_comes_from_the_system_cascade() {
    for symbol in SYMBOLS {
        all_drawn(symbol, &format!("<span style=\"font-family: 'PingFang SC', sans-serif\">{symbol}</span>"));
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_symbol_in_latin_text_comes_from_the_system_cascade() {
    for symbol in SYMBOLS {
        all_drawn(symbol, &format!("<p>Hold {symbol} or Shift</p>"));
    }
}

/// Dopame's UI: Han text under the default language (zh-Hans)
#[cfg(target_os = "macos")]
#[test]
fn a_symbol_in_chinese_text_comes_from_the_system_cascade() {
    for symbol in SYMBOLS {
        all_drawn(symbol, &format!("<p>按住 {symbol} 或 Shift 多选</p>"));
    }
}

/// Japanese Han has fallback keys of its own
#[cfg(target_os = "macos")]
#[test]
fn a_symbol_in_japanese_text_comes_from_the_system_cascade() {
    for symbol in SYMBOLS {
        all_drawn(symbol, &format!("<p>Press <span lang=\"ja\">日本語 {symbol} キー</span></p>"));
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_symbol_in_a_text_field_comes_from_the_system_cascade() {
    for symbol in SYMBOLS {
        all_drawn(symbol, &format!("<input value=\"{symbol} K\">"));
    }
}

/// Shaped outside documents: the window's title bar
#[cfg(target_os = "macos")]
#[test]
fn a_symbol_in_a_window_title_comes_from_the_system_cascade() {
    use acde::render::{Bar, Decoration, FrameStyle, FrameTheme};
    for symbol in SYMBOLS {
        let bar = Bar {
            title: format!("{symbol} Shortcuts"),
            width: 800.0,
            height: 32.0,
            scale: 1.0,
            style: FrameStyle::Mac,
            fullscreen: false,
            theme: FrameTheme::default(),
            active: true,
            dark_page: false,
            minimize: true,
            menus: Vec::new(),
            open: None,
        };
        let ids: Vec<u32> = Decoration::new()
            .scene(&bar)
            .commands
            .iter()
            .flat_map(|c| match c {
                RenderCommand::GlyphRun(run) => run.glyphs.iter().map(|g| g.id).collect(),
                _ => Vec::new(),
            })
            .collect();
        assert!(!ids.is_empty() && ids.iter().all(|&id| id != 0), "{symbol}: {ids:?}");
    }
}

#[cfg(target_os = "macos")]
#[test]
fn a_symbol_in_a_list_marker_or_an_option_comes_from_the_system_cascade() {
    for symbol in SYMBOLS {
        all_drawn(&format!("marker {symbol}"), &format!("<ul style=\"list-style-type: '{symbol} '\"><li>Copy</li></ul>"));
        all_drawn(&format!("option {symbol}"), &format!("<select><option>{symbol} Copy</option></select>"));
    }
}

#[test]
fn latin_text_keeps_the_font_of_the_stack() {
    let ids = glyph_ids("<span>Hold or Shift</span>");
    assert!(ids.len() >= "HoldorShift".len(), "the letters are drawn: {ids:?}");
    assert!(ids.iter().all(|&g| g != 0), "every letter has a glyph: {ids:?}");
}
