use acde::render::Options;

use crate::common;
use common::Doc;

const W: u32 = 120;
const H: u32 = 80;

fn red_pixels(doc: &Doc) -> usize {
    let rgba = common::rasterize(doc.scene(), (W, H));
    rgba.chunks(4).filter(|p| p[0] > 200 && p[1] < 80 && p[2] < 80).count()
}

fn page(css: &str, div: bool) -> Doc {
    let doc = Doc::new(W, H, 1.0, &Options::default()).unwrap();
    doc.add_stylesheet(css).unwrap();
    let body = doc.create_element("body").unwrap();
    doc.append_child(0, body).unwrap();
    if div {
        let d = doc.create_element("div").unwrap();
        doc.set_attribute(d, "class", "bg").unwrap();
        doc.append_child(body, d).unwrap();
    }
    doc
}

const STRIPES: &str = "repeating-linear-gradient(90deg, #f00 0 10px, #00f 10px 20px)";

#[test]
fn body_background_image_is_painted() {
    let on_div = page(&format!("html, body {{ margin: 0; height: 100%; }} .bg {{ position: absolute; inset: 0; background: {STRIPES}; }}"), true);
    let reference = red_pixels(&on_div);
    assert!(reference > 1000, "control: {reference}");
    let on_body = page(&format!("html, body {{ margin: 0; height: 100%; }} body {{ background: {STRIPES}, #fff; }}"), false);
    let got = red_pixels(&on_body);
    assert!(got * 10 >= reference * 9, "body background: {got} red px, expected about {reference}");
}

#[test]
fn data_url_image_is_loaded() {
    let doc = page(
        ".bg { position: absolute; inset: 0; background: url(data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAYAAACp8Z5+AAAAEklEQVR4nGP4z8DwHx\
            kzkC4AADxAH+HggXe0AAAAAElFTkSuQmCC); background-size: 100% 100%; }",
        true,
    );
    let start = std::time::Instant::now();
    let mut red = 0;
    while start.elapsed() < std::time::Duration::from_secs(3) {
        red = red_pixels(&doc);
        if red > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(red as u32 > W * H * 9 / 10, "{red} red px");
}

fn pixels(doc: &Doc) -> Vec<u8> {
    common::rasterize(doc.scene(), (W, H))
}

#[test]
fn body_background_image_covers_the_canvas() {
    let doc = page("html, body { margin: 0 } body { background: linear-gradient(#f00, #f00) } .bg { height: 10px }", true);
    assert!(red_pixels(&doc) as u32 > W * H * 9 / 10, "{} red px", red_pixels(&doc));
}

#[test]
fn propagated_background_is_not_painted_twice() {
    let doc = page("html, body { margin: 0 } body { background: rgba(0, 0, 255, .5) } .bg { height: 10px }", true);
    let rgba = pixels(&doc);
    let at = |x: u32, y: u32| &rgba[((y * W + x) * 4) as usize..((y * W + x) * 4 + 4) as usize];
    assert_eq!(at(60, 5), at(60, 60));
    assert!(at(60, 60)[3] > 100 && at(60, 60)[3] < 160, "{:?}", at(60, 60));
}

#[test]
fn empty_input_paints_its_placeholder() {
    let painted = |css: &str, value: Option<&str>| {
        let doc = page(&format!("body {{ margin: 0 }} input {{ font: 30px monospace; width: 110px; border: 0; color: #00f }} {css}"), false);
        let input = doc.create_element("input").unwrap();
        doc.set_attribute(input, "placeholder", "MMMM").unwrap();
        if let Some(v) = value {
            doc.set_attribute(input, "value", v).unwrap();
        }
        doc.append_child(0, input).unwrap();
        let px = pixels(&doc);
        let count = |f: &dyn Fn(&[u8]) -> bool| px.chunks(4).filter(|p| f(p)).count();
        (count(&|p| p[0] > 200 && p[1] < 80 && p[2] < 80), count(&|p| p[2] > 200 && p[0] < 80), count(&|p| p[0] > 200 && p[1] > 90 && p[1] < 200 && p[2] < 200))
    };
    let (red, ..) = painted("input::placeholder { color: #f00; opacity: 1 }", None);
    assert!(red > 50, "placeholder: {red} red pixels");
    let (red, blue, _) = painted("input::placeholder { color: #f00; opacity: 1 }", Some("MMMM"));
    assert!(red == 0 && blue > 50, "value: {red} red, {blue} blue pixels");
    let (red, ..) = painted("input::placeholder { color: #f00 }", None);
    assert!(red > 50, "page colour: {red} red pixels");
    let (red, _, pale) = painted("input { color: #f00 }", None);
    assert!(red < 10 && pale > 50, "default: {red} red, {pale} pale red pixels");
}

#[test]
fn gradient_stops_outside_the_line() {
    let at = |px: &[u8], x: u32, y: u32| -> [u8; 4] {
        let i = ((y * W + x) * 4) as usize;
        [px[i], px[i + 1], px[i + 2], px[i + 3]]
    };
    let masked = page(
        "html, body { margin: 0; background: #fff } .bg { position: absolute; inset: 0; background: #f00;
         mask-image: linear-gradient(to bottom, #000 -32px, transparent 0px) }",
        true,
    );
    assert_eq!(red_pixels(&masked), 0);
    let wide = page("html, body { margin: 0 } .bg { position: absolute; inset: 0; background: linear-gradient(to right, #f00 -100%, #00f 200%) }", true);
    let [r, g, b, _] = at(&pixels(&wide), W / 2, H / 2);
    assert!((118..=138).contains(&r) && g < 8 && (118..=138).contains(&b), "{r} {g} {b}");
}

#[test]
fn inline_padding_takes_space_and_rounds_the_background() {
    let doc = Doc::new(W, H, 1.0, &Options::default()).unwrap();
    doc.add_stylesheet(
        "body { margin: 0; font: 16px sans-serif; background: #fff }
         .k { background: #f00; } .k.pad { padding: 0 6px; border-radius: 6px; }",
    )
    .unwrap();
    let body = doc.create_element("body").unwrap();
    doc.append_child(0, body).unwrap();
    let line = |class: &str| {
        let div = doc.create_element("div").unwrap();
        doc.append_child(body, div).unwrap();
        let k = doc.create_element("span").unwrap();
        doc.set_attribute(k, "class", class).unwrap();
        doc.append_child(div, k).unwrap();
        doc.append_child(k, doc.create_text("Esc").unwrap()).unwrap();
        let after = doc.create_element("span").unwrap();
        doc.append_child(div, after).unwrap();
        doc.append_child(after, doc.create_text("x").unwrap()).unwrap();
        (k, after)
    };
    let (plain, plain_after) = line("k");
    let (padded, padded_after) = line("k pad");
    let (a, b) = (doc.rect(plain).unwrap(), doc.rect(padded).unwrap());
    assert!((b.width - a.width - 12.0).abs() < 0.01, "{a:?} {b:?}");
    let shift = doc.rect(padded_after).unwrap().x - doc.rect(plain_after).unwrap().x;
    assert!((shift - 12.0).abs() < 0.01, "{shift}");
    let px = pixels(&doc);
    let red = |x: f64, y: f64| {
        let i = ((y as u32 * W + x as u32) * 4) as usize;
        px[i] > 200 && px[i + 1] < 80 && px[i + 2] < 80
    };
    let mid = b.y + b.height / 2.0;
    assert!(red(b.x + 2.0, mid));
    assert!(!red(b.x, b.y + 1.0));
}

#[test]
fn inline_percent_padding_and_border_sides() {
    let doc = Doc::new(W, H, 1.0, &Options::default()).unwrap();
    doc.add_stylesheet(
        "body { margin: 0; font: 16px sans-serif; background: #fff } div { width: 100px }
         .k { padding: 0 10%; border: 3px solid #f00; border-left-color: #00f; }",
    )
    .unwrap();
    let body = doc.create_element("body").unwrap();
    doc.append_child(0, body).unwrap();
    let div = doc.create_element("div").unwrap();
    doc.append_child(body, div).unwrap();
    let k = doc.create_element("span").unwrap();
    doc.set_attribute(k, "class", "k").unwrap();
    doc.append_child(div, k).unwrap();
    doc.append_child(k, doc.create_text("ab").unwrap()).unwrap();
    let plain = doc.create_element("span").unwrap();
    doc.append_child(div, plain).unwrap();
    doc.append_child(plain, doc.create_text("ab").unwrap()).unwrap();
    let (a, b) = (doc.rect(k).unwrap(), doc.rect(plain).unwrap());
    assert!((a.width - b.width - 26.0).abs() < 0.01, "{a:?} {b:?}");
    let px = pixels(&doc);
    let at = |x: f64, y: f64| {
        let i = ((y as u32 * W + x as u32) * 4) as usize;
        [px[i], px[i + 1], px[i + 2]]
    };
    let mid = a.y + a.height / 2.0;
    assert_eq!(at(a.x + 1.0, mid), [0, 0, 255]);
    assert_eq!(at(a.x + a.width - 2.0, mid), [255, 0, 0]);
}

fn control(css: &str, kind: &str, checked: bool) -> usize {
    let doc = Doc::new(W, H, 1.0, &Options::default()).unwrap();
    doc.add_stylesheet(&format!("body {{ margin: 0; }} input {{ margin: 10px; }} {css}")).unwrap();
    let body = doc.create_element("body").unwrap();
    doc.append_child(0, body).unwrap();
    let input = doc.create_element("input").unwrap();
    doc.set_attribute(input, "type", kind).unwrap();
    if checked {
        doc.set_attribute(input, "checked", "").unwrap();
    }
    doc.append_child(body, input).unwrap();
    red_pixels(&doc)
}

#[test]
fn appearance_none_draws_the_element_s_own_boxes() {
    let own = "input { width: 30px; height: 30px; background: #f00; }";
    let native = control(own, "checkbox", false);
    assert!(native < 100, "the checkbox widget covers the background ({native} red px)");
    for kind in ["checkbox", "radio"] {
        let plain = control(&format!("{own} input {{ appearance: none; }}"), kind, false);
        assert!(plain > 850, "{kind}: {plain} red px");
    }
    let before = concat!(
        "input { appearance: none; width: 30px; height: 30px; } ",
        "input::before { content: ''; display: block; width: 20px; height: 20px; background: #f00; }",
    );
    let shown = control(before, "checkbox", true);
    assert!(shown > 350, "::before of an appearance: none checkbox: {shown} red px");
}

#[test]
fn a_color_input_shows_its_value_in_a_swatch() {
    let doc = Doc::new(W, H, 1.0, &Options::default()).unwrap();
    doc.add_stylesheet("body { margin: 0; }").unwrap();
    let body = doc.create_element("body").unwrap();
    doc.append_child(0, body).unwrap();
    let input = doc.create_element("input").unwrap();
    doc.set_attribute(input, "type", "color").unwrap();
    doc.set_attribute(input, "value", "#FF0000").unwrap();
    doc.append_child(body, input).unwrap();
    assert_eq!(doc.dom.value(input).unwrap(), "#ff0000");
    let r = doc.rect(input).unwrap();
    assert_eq!((r.width, r.height), (50.0, 27.0));
    let red = red_pixels(&doc);
    assert!((450..=600).contains(&red), "a 40 x 15 swatch with a grey edge: {red} red px");
    doc.dom.set_value(input, "red").unwrap();
    assert_eq!(doc.dom.value(input).unwrap(), "#000000");
    assert_eq!(red_pixels(&doc), 0);
}

fn striped_png(width: u32, height: u32, blue: std::ops::Range<u32>) -> String {
    use base64::Engine;
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for _ in 0..height {
        for x in 0..width {
            rgba.extend_from_slice(if blue.contains(&x) { &[0, 0, 255, 255] } else { &[255, 0, 0, 255] });
        }
    }
    let png = acde::render::encode_png(width, height, &rgba).unwrap();
    format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png))
}

fn hidpi_page(html: &str) -> Doc {
    let doc = Doc::new(64, 64, 2.0, &Options::default()).unwrap();
    doc.dom.parse_document(html).unwrap();
    doc.commit();
    doc
}

fn blue_pixels_once_loaded(doc: &Doc, want: usize) -> (usize, usize) {
    let start = std::time::Instant::now();
    loop {
        let rgba = common::rasterize(doc.scene(), (64, 64));
        let blue = rgba.chunks(4).filter(|p| p[0] < 80 && p[1] < 80 && p[2] > 200).count();
        let red = rgba.chunks(4).filter(|p| p[0] > 200 && p[1] < 80 && p[2] < 80).count();
        if blue + red >= want || start.elapsed() > std::time::Duration::from_secs(10) {
            return (blue, red);
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn a_sprite_wider_than_the_image_atlas_shows_its_part() {
    let sprite = striped_png(9000, 64, 8800..8864);
    let doc = hidpi_page(&format!(
        "<!doctype html><style>body {{ margin: 0; background: #fff; }}
         #icon {{ margin: 8px; width: 16px; height: 16px; background: url({sprite}) -4400px 0 / 4500px 32px; }}</style><div id=icon></div>"
    ));
    let (blue, red) = blue_pixels_once_loaded(&doc, 32 * 32);
    assert_eq!((blue, red), (32 * 32, 0), "the 16 px icon at 2x is the sprite's blue part, as in Chrome");
}

#[test]
fn an_image_wider_than_the_image_atlas_is_drawn() {
    let image = striped_png(9000, 64, 8800..8864);
    let doc = hidpi_page(&format!(
        "<!doctype html><style>body {{ margin: 0; background: #fff; }} img {{ display: block; width: 4500px; height: 32px; margin-left: -4400px; }}</style>
         <img src='{image}'>"
    ));
    let (blue, red) = blue_pixels_once_loaded(&doc, 64 * 64);
    assert_eq!(blue, 64 * 64, "{red} red px: the image's blue part fills the 32 px viewport at 2x");
}

#[test]
fn a_sprite_beyond_the_texture_size_limit_shows_its_part() {
    let sprite = striped_png(20000, 16, 19900..19964);
    let doc = hidpi_page(&format!(
        "<!doctype html><style>body {{ margin: 0; background: #fff; }}
         #icon {{ margin: 8px; width: 16px; height: 4px; background: url({sprite}) -9950px 0 / 10000px 8px; }}</style><div id=icon></div>"
    ));
    let (blue, red) = blue_pixels_once_loaded(&doc, 32 * 8);
    assert_eq!((blue, red), (32 * 8, 0), "an image wider than any GPU texture is still drawn, as in Chrome");
}

#[test]
fn a_repeated_background_wider_than_the_image_atlas_tiles() {
    let image = striped_png(9000, 16, 0..4500);
    let doc = hidpi_page(&format!(
        "<!doctype html><style>body {{ margin: 0; background: #fff; }}
         #strip {{ width: 32px; height: 4px; background: url({image}) 0 0 / 20px 8px repeat-x; }}</style><div id=strip></div>"
    ));
    blue_pixels_once_loaded(&doc, 32 * 8);
    let rgba = common::rasterize(doc.scene(), (64, 64));
    let at = |x: usize| {
        let p = &rgba[(2 * 64 + x) * 4..][..3];
        [p[0], p[1], p[2]]
    };
    assert_eq!([5, 30, 50, 62].map(at), [[0, 0, 255], [255, 0, 0], [0, 0, 255], [255, 0, 0]], "each 20 px tile is half blue, half red, as in Chrome");
}

fn toned_png(width: u32) -> String {
    use base64::Engine;
    let mut rgba = Vec::with_capacity(width as usize * 8 * 4);
    for _ in 0..8 {
        for x in 0..width {
            let tone: [u8; 4] = match (x + 64).saturating_sub(width) {
                0..32 if x + 64 >= width => [128, 64, 200, 255],
                32.. => [0, 160, 80, 128],
                _ => [255, 0, 0, 255],
            };
            rgba.extend_from_slice(&tone);
        }
    }
    let png = acde::render::encode_png(width, 8, &rgba).unwrap();
    format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png))
}

fn toned_strip(width: u32) -> Vec<u8> {
    let image = toned_png(width);
    let doc = hidpi_page(&format!(
        "<!doctype html><style>body {{ margin: 0; background: #fff; }}
         #strip {{ width: 32px; height: 4px; background: url({image}) -{}px 0 / {}px 4px no-repeat; }}</style><div id=strip></div>",
        (width - 64) / 2,
        width / 2
    ));
    let start = std::time::Instant::now();
    loop {
        let rgba = common::rasterize(doc.scene(), (64, 64));
        if rgba[..4] != [255, 255, 255, 255] || start.elapsed() > std::time::Duration::from_secs(10) {
            return rgba;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

#[test]
fn a_part_of_an_image_beyond_the_atlas_keeps_its_tones_and_alpha() {
    let small = toned_strip(64);
    assert_eq!(&small[..3], &[128, 64, 200], "the opaque mid tone");
    assert_eq!(&small[(2 * 64 + 40) * 4..][..3], &[127, 207, 167], "the half transparent green over white");
    for width in [9000, 20000] {
        let large = toned_strip(width);
        let off = small.iter().zip(&large).filter(|(a, b)| a.abs_diff(**b) > 1).count();
        assert_eq!(off, 0, "a {width} px image shows its last 64 columns as the 64 px image does");
    }
}
