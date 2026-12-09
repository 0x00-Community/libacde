use acde::render::Options;

use crate::common;
use common::Doc;

const W: u32 = 320;
const H: u32 = 200;

fn page(html: &str) -> Doc {
    let options = Options { verify_paint: Some(true), ..Options::default() };
    let doc = Doc::new(W, H, 1.0, &options).unwrap();
    doc.dom.parse_document(html).unwrap();
    doc.commit();
    doc
}

fn pixels(doc: &Doc) -> Vec<u8> {
    let pixels = common::rasterize(doc.scene(), (W, H));
    assert_eq!(doc.stats().paint_mismatches, 0, "the incremental frame is the full recording");
    pixels
}

fn rgb(pixels: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * W + x) * 4) as usize;
    [pixels[i], pixels[i + 1], pixels[i + 2]]
}

fn count(pixels: &[u8], keep: impl Fn([u8; 3]) -> bool) -> usize {
    pixels.chunks(4).filter(|p| keep([p[0], p[1], p[2]])).count()
}

fn red(p: [u8; 3]) -> bool {
    p[0] > 200 && p[1] < 80 && p[2] < 80
}

fn blue(p: [u8; 3]) -> bool {
    p[0] < 80 && p[1] < 80 && p[2] > 200
}

fn id(doc: &Doc, id: &str) -> Option<u32> {
    Some(doc.dom.get_element_by_id(id))
}

const BOXES: &str = "<!doctype html><html id=root><style>
    body { margin: 0; background: #fff; }
    #p { visibility: hidden; position: absolute; left: 10px; top: 10px; width: 100px; height: 60px; background: red;
         border: 4px solid red; box-shadow: 0 0 0 6px red; outline: 3px solid red; }
    #c { visibility: visible; margin: 20px; width: 40px; height: 20px; background: blue; }
</style>";

#[test]
fn a_visible_child_of_a_hidden_box_is_painted_and_hit() {
    let doc = page(&format!("{BOXES}<body id=body><div id=p><div id=c></div></div>"));
    let painted = pixels(&doc);
    assert_eq!(count(&painted, red), 0, "the hidden box paints none of its background, border, shadow and outline");
    assert_eq!(rgb(&painted, 50, 40), [0, 0, 255], "its visible child is painted, as in Chrome");
    assert_eq!(count(&painted, blue), 40 * 20);
    assert_eq!(doc.dom.hit_test(50.0, 40.0), id(&doc, "c"), "the visible child takes the hit");
    assert_eq!(doc.dom.hit_test(100.0, 60.0), id(&doc, "root"), "the hidden box itself is not hit (the body is empty, as in Chrome)");
    let all = doc.dom.hit_test_all(50.0, 40.0);
    assert_eq!(all.first().copied(), id(&doc, "c"));
    assert!(!all.contains(&doc.dom.get_element_by_id("p")), "{all:?}: elementsFromPoint leaves out the hidden box");
}

#[test]
fn a_visible_layer_of_a_hidden_stacking_context_is_painted_and_hit() {
    let doc = page(
        "<!doctype html><style>
            body { margin: 0; background: #fff; }
            #overlay { position: absolute; inset: 0; z-index: 10; background: rgb(0, 128, 0); }
            #layer { visibility: hidden; position: absolute; left: 20px; top: 20px; width: 200px; height: 100px; z-index: 20;
                     background: red; }
            #tip { visibility: visible; position: absolute; left: 10px; top: 10px; width: 60px; height: 30px; background: blue; }
            #go { position: absolute; left: 5px; top: 5px; width: 20px; height: 20px; border: 0; background: blue; }
        </style>
        <div id=overlay></div><div id=layer><div id=tip><button id=go></button></div></div>",
    );
    let painted = pixels(&doc);
    assert_eq!(count(&painted, red), 0);
    assert_eq!(rgb(&painted, 60, 45), [0, 0, 255], "the intro.js tooltip inside its hidden reference layer is painted");
    assert_eq!(rgb(&painted, 150, 100), [0, 128, 0], "the overlay shows where the hidden layer is");
    assert_eq!(doc.dom.hit_test(60.0, 45.0), id(&doc, "tip"));
    assert_eq!(doc.dom.hit_test(40.0, 40.0), id(&doc, "go"), "the tooltip's button takes the click");
    assert_eq!(doc.dom.hit_test(150.0, 100.0), id(&doc, "overlay"), "the hidden layer lets the point through");
}

const TEXT: &str = "<!doctype html><style>
    body { margin: 0; background: #fff; font: 24px/30px sans-serif; }
    div { width: 300px; height: 30px; }
    .hidden { visibility: hidden; color: red; background: red; }
    .shown { visibility: visible; color: blue; }
    #h2 .hidden { background: red; }
</style>";

#[test]
fn visible_text_in_a_hidden_inline_formatting_context_is_painted_and_hit() {
    let doc = page(&format!("{TEXT}<body id=body><div class=hidden id=b>XXXX<span class=shown id=s>WWWW</span>XXXX</div>"));
    let painted = pixels(&doc);
    assert_eq!(count(&painted, red), 0, "the hidden block's own text and background are not painted");
    assert!(count(&painted, blue) > 200, "the visible span's text is painted");
    let span = doc.rect(doc.dom.get_element_by_id("s")).unwrap();
    let (x, y) = (span.x + span.width / 2.0, span.y + span.height / 2.0);
    assert_eq!(doc.dom.hit_test(x, y), id(&doc, "s"), "the visible span's text takes the hit");
    assert_eq!(doc.dom.hit_test(span.x - 20.0, y), id(&doc, "body"), "the hidden text around it does not");
}

#[test]
fn hidden_text_in_a_visible_inline_formatting_context_is_not_painted_or_hit() {
    let doc = page(&format!("{TEXT}<div id=b style='color: blue'>WWWW<span class=hidden id=s>XXXX</span>WWWW</div>"));
    let painted = pixels(&doc);
    assert_eq!(count(&painted, red), 0, "the hidden span's text and background are not painted");
    assert!(count(&painted, blue) > 200);
    let span = doc.rect(doc.dom.get_element_by_id("s")).unwrap();
    let (x, y) = (span.x + span.width / 2.0, span.y + span.height / 2.0);
    assert_eq!(doc.dom.hit_test(x, y), id(&doc, "b"), "a point on the hidden span's text hits the block around it");
}

#[test]
fn showing_and_hiding_a_box_repaints_it_and_keeps_its_visible_child() {
    let doc = page(&format!("{BOXES}<body id=body><div id=p><div id=c></div></div>"));
    let p = doc.dom.get_element_by_id("p");
    assert_eq!(count(&pixels(&doc), red), 0);
    doc.dom.set_attribute(p, "style", "visibility: visible").unwrap();
    doc.commit();
    let shown = pixels(&doc);
    assert_eq!(rgb(&shown, 100, 60), [255, 0, 0], "the box shows once visible");
    assert_eq!(rgb(&shown, 50, 40), [0, 0, 255]);
    doc.dom.set_attribute(p, "style", "").unwrap();
    doc.commit();
    let hidden = pixels(&doc);
    assert_eq!(count(&hidden, red), 0, "and is hidden again");
    assert_eq!(count(&hidden, blue), 40 * 20, "the visible child stays");
}
