use acde::render::Options;

use crate::common;
use common::Doc;

const CARD: &str = "<!doctype html><style>
    body { margin: 0; background: #fff; }
    .overlay { position: fixed; left: 0; top: 0; width: 320px; height: 200px; background: rgb(255, 255, 0); display: flex; align-items: center;
               justify-content: center; z-index: 100001; backdrop-filter: blur(4px); }
    .modal { background: rgb(0, 128, 0); border-radius: 24px; width: 200px; height: 150px; overflow: auto; position: relative; scrollbar-width: none; }
    .header { position: sticky; top: 0; z-index: 10; height: 30px; background: rgb(0, 0, 255); }
    .modal > :not(.header) { display: block; box-sizing: border-box; width: 200px; height: 40px; margin: 0 0 4px; padding: 0; border: 0;
               background: rgb(255, 0, 0); }
</style>
<div class=overlay><div class=modal id=m><div class=header></div>
<div style='position: relative; z-index: 1'></div><img src='RED'><input value=x><div style='transform: translateX(0)'></div>
<div></div><div></div><div></div></div></div>";

fn red_png() -> String {
    use base64::Engine;
    let rgba: Vec<u8> = (0..200 * 40).flat_map(|_| [255, 0, 0, 255]).collect();
    let png = acde::render::encode_png(200, 40, &rgba).unwrap();
    format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png))
}

#[test]
fn a_rounded_scroller_clips_its_scrolled_content_and_header_layer_to_its_corners() {
    let (w, h) = (320, 200);
    let options = Options { verify_paint: Some(true), ..Options::default() };
    let doc = Doc::new(w, h, 1.0, &options).unwrap();
    doc.dom.parse_document(&CARD.replace("RED", &red_png())).unwrap();
    doc.commit();
    let modal = doc.dom.get_element_by_id("m");
    let at = |rgba: &[u8], x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        [rgba[i], rgba[i + 1], rgba[i + 2]]
    };
    let start = std::time::Instant::now();
    while at(&common::rasterize(doc.scene(), (w, h)), 160, 125) != [255, 0, 0] {
        assert!(start.elapsed() < std::time::Duration::from_secs(10), "the image loads");
        std::thread::sleep(std::time::Duration::from_millis(20));
        doc.commit();
    }
    let yellow = [255, 255, 0];
    for step in 0..19 {
        if step > 0 {
            doc.scroll_by(modal, 0.0, 10.0).unwrap();
            doc.commit();
        }
        let rgba = common::rasterize(doc.scene(), (w, h));
        assert_eq!(doc.stats().paint_mismatches, 0, "step {step}: the incremental frame is the full recording");
        let top = doc.metrics(modal).unwrap().scroll_top;
        assert_eq!(top, f64::from(step * 10).min(188.0));
        for (x, y) in [(61, 26), (64, 29), (258, 26), (255, 29), (61, 173), (64, 170), (258, 173), (255, 170)] {
            assert_eq!(at(&rgba, x, y), yellow, "scrolled to {top}: ({x}, {y}) is outside the card's rounded corner, as in Chrome");
        }
        if top <= 10.0 {
            assert_eq!(at(&rgba, 160, 40), [0, 0, 255], "scrolled to {top}: the header layer");
        }
        assert_eq!(at(&rgba, 160, 190), yellow, "scrolled to {top}: content below the card is clipped");
    }
}
