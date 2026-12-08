use std::time::{Duration, Instant};

use acde::render::Options;

use crate::common;
use common::Doc;

const W: u32 = 240;
const H: u32 = 160;

struct Page {
    doc: Doc,
    body: u32,
}

impl Page {
    fn new(css: &str) -> Self {
        Self::with(css, &Options::default())
    }

    fn with(css: &str, options: &Options) -> Self {
        let doc = Doc::new(W, H, 1.0, options).unwrap();
        doc.add_stylesheet(&format!("html, body {{ margin: 0; background: #fff; }} {css}")).unwrap();
        let body = doc.create_element("body").unwrap();
        doc.append_child(0, body).unwrap();
        Self { doc, body }
    }

    fn element(&self, tag: &str, attrs: &[(&str, &str)]) -> u32 {
        let id = self.doc.create_element(tag).unwrap();
        for (k, v) in attrs {
            self.doc.set_attribute(id, k, v).unwrap();
        }
        self.doc.append_child(self.body, id).unwrap();
        id
    }

    fn pixels(&self) -> Vec<u8> {
        common::rasterize(self.doc.scene(), (W, H))
    }

    fn settled(&self, loaded: impl Fn(&Self, &[u8]) -> bool) -> Vec<u8> {
        let start = Instant::now();
        loop {
            let rgba = self.pixels();
            if loaded(self, &rgba) || start.elapsed() > Duration::from_secs(3) {
                return rgba;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn at(rgba: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * W + x) * 4) as usize;
    [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
}

fn red(p: [u8; 4]) -> bool {
    p[0] > 200 && p[1] < 80 && p[2] < 80
}

fn white(p: [u8; 4]) -> bool {
    p[0] > 240 && p[1] > 240 && p[2] > 240
}

fn any_red(rgba: &[u8]) -> bool {
    rgba.chunks(4).any(|p| red([p[0], p[1], p[2], p[3]]))
}

fn data_url(svg: &str) -> String {
    let mut out = String::from("data:image/svg+xml,");
    for c in svg.chars() {
        match c {
            '%' | '#' | '<' | '>' | '"' | '\'' | ' ' => out.push_str(&format!("%{:02X}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

const SQUARE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><rect x="10" y="10" width="20" height="20" fill="#f00"/></svg>"##;

#[test]
fn svg_background_repeats_over_the_box() {
    let page = Page::new(&format!(
        ".bg {{ position: absolute; left: 0; top: 0; width: 200px; height: 120px; background-size: 40px 40px; background-image: url(\"{}\") }}",
        data_url(SQUARE)
    ));
    page.element("div", &[("class", "bg")]);
    let rgba = page.settled(|_, rgba| any_red(rgba));
    for row in 0..3 {
        for col in 0..5 {
            let (x, y) = (20 + 40 * col, 20 + 40 * row);
            assert!(red(at(&rgba, x, y)), "tile {col},{row} not painted: {:?}", at(&rgba, x, y));
            assert!(white(at(&rgba, x - 15, y - 15)), "tile {col},{row} corner: {:?}", at(&rgba, x - 15, y - 15));
        }
    }
    assert!(white(at(&rgba, 220, 20)), "painted outside the box");
}

#[test]
fn svg_background_tiles_follow_repeat_and_position() {
    let page = Page::new(&format!(
        ".bg {{ position: absolute; left: 0; top: 0; width: 200px; height: 120px; background: url(\"{}\") 20px 0 / 40px 40px repeat-x }}",
        data_url(SQUARE)
    ));
    page.element("div", &[("class", "bg")]);
    let rgba = page.settled(|_, rgba| any_red(rgba));
    assert!(red(at(&rgba, 0, 20)), "the tile left of the positioned one: {:?}", at(&rgba, 0, 20));
    for x in [40, 80, 120, 160] {
        assert!(red(at(&rgba, x, 20)), "tile at {x}: {:?}", at(&rgba, x, 20));
        assert!(white(at(&rgba, x, 60)), "repeat-x painted a second row at {x}");
    }
}

#[test]
fn svg_background_tile_is_clipped_to_its_size() {
    let overflowing = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><rect x="30" y="10" width="40" height="20" fill="#f00"/></svg>"##;
    let page = Page::new(&format!(
        ".bg {{ position: absolute; left: 0; top: 0; width: 200px; height: 120px; background: url(\"{}\") no-repeat }}",
        data_url(overflowing)
    ));
    page.element("div", &[("class", "bg")]);
    let rgba = page.settled(|_, rgba| any_red(rgba));
    assert!(red(at(&rgba, 35, 20)), "{:?}", at(&rgba, 35, 20));
    assert!(white(at(&rgba, 50, 20)), "drawn past the image's edge: {:?}", at(&rgba, 50, 20));
}

#[test]
fn tiny_tiles_of_a_complex_svg_stay_bounded() {
    let rects: String = (0..50).map(|i| format!(r##"<rect x="{}" y="0" width="0.1" height="4" fill="#f00"/>"##, f64::from(i) * 0.08)).collect();
    let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4">{rects}</svg>"#);
    let url = data_url(&svg);
    let page = Page::new(&format!(
        ".bg {{ position: absolute; left: 0; top: 0; width: 240px; height: 160px; background: url(\"{url}\") 0 0 / 4px 4px }}
         .fit {{ left: 160px; width: 80px; height: 80px; background-size: 20px 20px }}
         img {{ position: absolute; left: 0; top: 0; width: 40px; height: 40px }}"
    ));
    page.element("div", &[("class", "bg")]);
    page.element("div", &[("class", "bg fit")]);
    page.element("img", &[("src", &url)]);
    let rgba = page.settled(|_, rgba| red(at(rgba, 20, 20)) && red(at(rgba, 182, 22)));
    assert!(red(at(&rgba, 20, 20)), "the foreground image was painted");
    assert!(red(at(&rgba, 182, 22)), "the same SVG repeats within the work budget");
    assert!(white(at(&rgba, 102, 82)), "over-budget tiles were rejected");
    let commands = page.doc.scene().commands.len();
    assert!(commands < 20_000, "{commands} commands for 2400 tiles of 50 rects");
}

#[derive(Clone, Copy, Debug)]
enum Seen {
    Red,
    Half,
    White,
}
use Seen::{Half, Red, White};

impl Seen {
    fn matches(self, p: [u8; 4]) -> bool {
        match self {
            Self::Red => red(p),
            Self::Half => p[0] > 200 && (100..160).contains(&p[1]) && (100..160).contains(&p[2]),
            Self::White => white(p),
        }
    }
}

/// A case: its name, the SVG, and the pixels to look at with what each shows.
type Case<'a> = (&'a str, &'a str, &'a [(u32, u32, Seen)]);

#[test]
fn pattern_fills_tile_as_in_chrome() {
    let cases: &[Case] = &[
        (
            "user",
            concat!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><defs>"##,
                r##"<pattern id="p" width="10" height="10" patternUnits="userSpaceOnUse"><rect width="5" height="5" fill="#f00"/></pattern>"##,
                r##"</defs><rect width="40" height="40" fill="url(#p)"/></svg>"##,
            ),
            &[(2, 2, Red), (7, 7, White), (12, 12, Red)],
        ),
        (
            "bbox",
            concat!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><defs><pattern id="p" width=".25" height=".25">"##,
                r##"<rect width="4" height="4" fill="#f00"/></pattern></defs><rect x="8" y="8" width="32" height="32" fill="url(#p)"/></svg>"##,
            ),
            &[(10, 10, Red), (14, 14, White), (18, 10, Red), (4, 4, White)],
        ),
        (
            "viewbox",
            concat!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><defs>"##,
                r##"<pattern id="p" width="20" height="20" patternUnits="userSpaceOnUse" viewBox="0 0 2 2">"##,
                r##"<rect width="1" height="1" fill="#f00"/></pattern></defs><rect width="40" height="40" fill="url(#p)"/></svg>"##,
            ),
            &[(5, 5, Red), (15, 15, White), (25, 5, Red)],
        ),
        (
            "offset",
            concat!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><defs>"##,
                r##"<pattern id="p" x="5" y="5" width="10" height="10" patternUnits="userSpaceOnUse"><rect width="5" height="5" fill="#f00"/>"##,
                r##"</pattern></defs><rect width="40" height="40" fill="url(#p)"/></svg>"##,
            ),
            &[(7, 7, Red), (2, 2, White), (12, 12, White), (17, 17, Red)],
        ),
        (
            "transform",
            concat!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><defs>"##,
                r##"<pattern id="p" width="10" height="10" patternUnits="userSpaceOnUse" patternTransform="translate(3 0)">"##,
                r##"<rect width="5" height="5" fill="#f00"/></pattern></defs><rect width="40" height="40" fill="url(#p)"/></svg>"##,
            ),
            &[(4, 2, Red), (1, 2, White), (14, 2, Red)],
        ),
        (
            "opacity",
            concat!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><defs>"##,
                r##"<pattern id="p" width="10" height="10" patternUnits="userSpaceOnUse"><rect width="5" height="5" fill="#f00"/></pattern>"##,
                r##"</defs><rect width="40" height="40" fill="url(#p)" fill-opacity=".5"/></svg>"##,
            ),
            &[(2, 2, Half), (7, 7, White)],
        ),
        (
            "stroke",
            concat!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><defs>"##,
                r##"<pattern id="p" width="10" height="10" patternUnits="userSpaceOnUse"><rect width="10" height="10" fill="#f00"/></pattern>"##,
                r##"</defs><path d="M0 20H40" stroke="url(#p)" stroke-width="10"/></svg>"##,
            ),
            &[(20, 20, Red), (20, 10, White), (20, 26, White)],
        ),
        (
            "overflow",
            concat!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><defs>"##,
                r##"<pattern id="p" width="10" height="10" patternUnits="userSpaceOnUse"><rect x="5" width="10" height="5" fill="#f00"/>"##,
                r##"</pattern></defs><rect width="40" height="40" fill="url(#p)"/></svg>"##,
            ),
            &[(7, 2, Red), (2, 2, White), (12, 2, White)],
        ),
        (
            "issue",
            concat!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><defs>"##,
                r##"<pattern id="p" width="40" height="40" patternUnits="userSpaceOnUse"><path d="M40 0L0 0 0 40" fill="none" stroke="red"/>"##,
                r##"</pattern></defs><rect width="100%" height="100%" fill="url(#p)"/></svg>"##,
            ),
            &[(20, 0, Half), (0, 20, Half), (20, 20, White), (20, 1, White)],
        ),
    ];
    let page = Page::new("img { position: absolute; width: 40px; height: 40px }");
    let place = |i: usize| (10 + (i as u32 % 4) * 60, 10 + (i as u32 / 4) * 50);
    for (i, (_, svg, _)) in cases.iter().enumerate() {
        let (x, y) = place(i);
        page.element("img", &[("src", &data_url(svg)), ("style", &format!("left: {x}px; top: {y}px"))]);
    }
    let rgba = page.settled(|_, rgba| {
        (0..cases.len()).all(|i| {
            let (x, y) = place(i);
            (0..40).any(|dy| (0..40).any(|dx| !white(at(rgba, x + dx, y + dy))))
        })
    });
    for (i, (name, _, points)) in cases.iter().enumerate() {
        let (x, y) = place(i);
        for &(dx, dy, seen) in *points {
            let p = at(&rgba, x + dx, y + dy);
            assert!(seen.matches(p), "{name} at {dx},{dy}: {p:?}, Chrome paints {seen:?}");
        }
    }
}

const SENTINEL: &str = r##"<rect x="30" y="30" width="10" height="10" fill="#0f0"/>"##;

fn pattern_svg(pattern: &str, body: &str) -> String {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><defs>{pattern}</defs>{body}</svg>"#)
}

#[test]
fn patterns_with_extreme_geometry_end() {
    let solid = r##"<rect width="40" height="40" fill="#f00"/>"##;
    let extreme = [
        pattern_svg(
            &format!(r#"<pattern id="p" width="1" height="1" patternUnits="userSpaceOnUse" patternTransform="translate(-2e16 0)">{solid}</pattern>"#),
            &format!(r#"<rect width="40" height="40" fill="url(#p)"/>{SENTINEL}"#),
        ),
        pattern_svg(
            &format!(r#"<pattern id="p" width="1e-30" height="1e-30" patternUnits="userSpaceOnUse">{solid}</pattern>"#),
            &format!(r#"<rect width="40" height="40" fill="url(#p)"/>{SENTINEL}"#),
        ),
        pattern_svg(
            &format!(r#"<pattern id="p" x="-3e38" y="-3e38" width="1e38" height="1e38" patternUnits="userSpaceOnUse">{solid}</pattern>"#),
            &format!(r#"<rect width="40" height="40" fill="url(#p)"/>{SENTINEL}"#),
        ),
    ];
    let page = Page::new("img { position: absolute; width: 40px; height: 40px }");
    for (i, svg) in extreme.iter().enumerate() {
        page.element("img", &[("src", &data_url(svg)), ("style", &format!("left: {}px; top: 0", 50 * i))]);
    }
    let painted = |rgba: &[u8]| (0..extreme.len() as u32).all(|i| green(at(rgba, 50 * i + 35, 35)));
    let rgba = page.settled(|_, rgba| painted(rgba));
    assert!(painted(&rgba), "the images were not painted");
}

#[test]
fn nested_patterns_share_one_budget() {
    let mut defs = String::from(r##"<pattern id="p7" width="2" height="2" patternUnits="userSpaceOnUse"><rect width="1" height="1" fill="#f00"/></pattern>"##);
    for level in 0..7 {
        let rects: String = (0..8).map(|i| format!(r#"<rect x="{}" width="5" height="40" fill="url(#p{})"/>"#, i * 5, level + 1)).collect();
        defs.push_str(&format!(r#"<pattern id="p{level}" width="40" height="40" patternUnits="userSpaceOnUse">{rects}</pattern>"#));
    }
    let svg = pattern_svg(&defs, &format!(r#"<rect width="40" height="40" fill="url(#p0)"/>{SENTINEL}"#));
    let page = Page::new("img { position: absolute; width: 40px; height: 40px }");
    let start = Instant::now();
    page.element("img", &[("src", &data_url(&svg)), ("style", "left: 0; top: 0")]);
    let rgba = page.settled(|_, rgba| green(at(rgba, 35, 35)));
    assert!(green(at(&rgba, 35, 35)), "the image was not painted");
    let commands = page.doc.scene().commands.len();
    assert!(commands < 300_000, "{commands} commands");
    assert!(start.elapsed() < Duration::from_secs(20), "took {:?}", start.elapsed());
}

fn dark(p: [u8; 4]) -> bool {
    p[0] < 80 && p[1] < 80 && p[2] < 80
}

const SPRITE: &str = concat!(
    r#"<svg xmlns="http://www.w3.org/2000/svg" width="30" height="30"><style>svg>[id]{display:none}svg>[id]:target{display:inline}</style>"#,
    r#"<rect id="a" width="30" height="10"/><circle id="c" cx="15" cy="15" r="14"/></svg>"#,
);

#[test]
fn the_url_fragment_is_the_sprite_s_target() {
    let cdata = SPRITE.replace("<style>", "<style><![CDATA[").replace("</style>", "]]></style>");
    let page =
        Page::new("img, div { position: absolute; top: 0; width: 60px; height: 60px } div { background: #f00; mask: var(--m) 0 0 / 100% 100% no-repeat }");
    let at_left = |i: u32| format!("left: {}px", i * 60);
    page.element("img", &[("src", &format!("{}#c", data_url(SPRITE))), ("style", &at_left(0))]);
    page.element("img", &[("src", &format!("{}#a", data_url(SPRITE))), ("style", &at_left(1))]);
    page.element("img", &[("src", &data_url(SPRITE)), ("style", &at_left(2))]);
    page.element("div", &[("style", &format!("{}; --m: url(\"{}#c\")", at_left(3), data_url(&cdata)))]);
    page.element("img", &[("src", &data_url(SQUARE)), ("style", "left: 0; top: 80px")]);
    let rgba = page.settled(|_, rgba| red(at(rgba, 20, 100)) && dark(at(rgba, 30, 30)) && red(at(rgba, 210, 30)));
    let look = |i: u32| (at(&rgba, i * 60 + 30, 30), at(&rgba, i * 60 + 3, 3));
    let (c, k) = look(0);
    assert!(dark(c) && white(k), "#c: the circle only: center {c:?}, corner {k:?}");
    let (c, k) = look(1);
    assert!(white(c) && dark(k), "#a: the top bar only: center {c:?}, corner {k:?}");
    let (c, k) = look(2);
    assert!(white(c) && white(k), "no fragment: nothing: center {c:?}, corner {k:?}");
    let (c, k) = look(3);
    assert!(red(c) && white(k), "mask #c (CDATA sheet): center {c:?}, corner {k:?}");
}

fn line(root: &str, stroke: &str) -> String {
    format!(
        concat!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" {root} width="40" height="40"><style>.s{{stroke:light-dark(#f00,#0f0)}}</style>"##,
            r##"<path d="M0 20H40" stroke-width="8" fill="none" stroke="#00f" {stroke}/></svg>"##,
        ),
        root = root,
        stroke = stroke,
    )
}

fn green(p: [u8; 4]) -> bool {
    p[1] > 200 && p[0] < 80 && p[2] < 80
}

#[test]
fn light_dark_in_an_svg_image_follows_its_color_scheme() {
    let both = r#"style="color-scheme: light dark""#;
    let inline = r##"style="stroke: light-dark(#f00, #0f0)""##;
    let cases = [
        (line(both, inline), [red as fn([u8; 4]) -> bool, green]),
        (line(r#"style="color-scheme: dark""#, inline), [green, green]),
        (line("", inline), [red, red]),
        (line(both, r#"class="s""#), [red, green]),
        (line(both, r##"stroke="light-dark(#f00, #0f0)""##).replace(r##"stroke="#00f" "##, ""), [red, green]),
    ];
    for (scheme, dark) in [("light", false), ("dark", true)] {
        let page = Page::with("img { position: absolute; top: 0; width: 40px; height: 40px }", &Options { dark, ..Options::default() });
        for (i, (svg, _)) in cases.iter().enumerate() {
            page.element("img", &[("src", &data_url(svg)), ("style", &format!("left: {}px", i * 45))]);
        }
        let rgba = page.settled(|_, rgba| (0..cases.len() as u32).all(|i| !white(at(rgba, i * 45 + 20, 20))));
        for (i, (svg, expected)) in cases.iter().enumerate() {
            let p = at(&rgba, i as u32 * 45 + 20, 20);
            assert!(expected[usize::from(dark)](p), "{scheme} scheme, {svg}: {p:?}");
        }
    }
}
