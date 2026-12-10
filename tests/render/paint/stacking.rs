use acde::render::Options;

use crate::common;
use common::Doc;

const W: u32 = 120;
const H: u32 = 80;

fn count(doc: &Doc, keep: impl Fn(&[u8]) -> bool) -> u32 {
    common::rasterize(doc.scene(), (W, H)).chunks(4).filter(|p| keep(p)).count() as u32
}

#[test]
fn a_negative_z_index_child_paints_in_its_fixed_parents_stacking_context() {
    let doc = Doc::new(W, H, 1.0, &Options::default()).unwrap();
    doc.add_stylesheet(
        "html, body { margin: 0; height: 100%; background: #fff; }
         .bar { position: fixed; z-index: 20; top: 0; left: 0; width: 40px; height: 20px; background: #00f; }
         .bar::before { content: ''; position: fixed; z-index: -1; top: 0; left: 0; right: 0; height: 20px; background: #f00; }",
    )
    .unwrap();
    let body = doc.create_element("body").unwrap();
    doc.append_child(0, body).unwrap();
    let bar = doc.create_element("div").unwrap();
    doc.set_attribute(bar, "class", "bar").unwrap();
    doc.append_child(body, bar).unwrap();
    let red = count(&doc, |p| p[0] > 200 && p[1] < 80 && p[2] < 80);
    let blue = count(&doc, |p| p[0] < 80 && p[1] < 80 && p[2] > 200);
    assert!(red >= W * 20 * 9 / 10, "{red} red px: the band must show above the page background and the bar's own background");
    assert!(red <= W * 20 * 11 / 10, "{red} red px: the band is only as tall as the bar");
    assert!(blue < 40 * 20 / 10, "{blue} blue px: the bar's background paints below its negative z-index child");
}

#[test]
fn a_negative_z_index_child_paints_under_its_stacking_roots_in_flow_content() {
    let doc = Doc::new(W, H, 1.0, &Options::default()).unwrap();
    doc.add_stylesheet(
        "html, body { margin: 0; height: 100%; background: #fff; }
         .bar { position: fixed; z-index: 20; top: 0; left: 0; width: 40px; height: 20px; background: #00f; }
         .bar::before { content: ''; position: fixed; z-index: -1; top: 0; left: 0; right: 0; height: 20px; background: #f00; }
         .ink { width: 10px; height: 20px; background: #0f0; }",
    )
    .unwrap();
    let body = doc.create_element("body").unwrap();
    doc.append_child(0, body).unwrap();
    let bar = doc.create_element("div").unwrap();
    doc.set_attribute(bar, "class", "bar").unwrap();
    doc.append_child(body, bar).unwrap();
    let ink = doc.create_element("div").unwrap();
    doc.set_attribute(ink, "class", "ink").unwrap();
    doc.append_child(bar, ink).unwrap();
    let green = count(&doc, |p| p[0] < 80 && p[1] > 200 && p[2] < 80);
    let red = count(&doc, |p| p[0] > 200 && p[1] < 80 && p[2] < 80);
    assert!(green >= 10 * 20 * 9 / 10, "{green} green px: the bar's in-flow child paints above its negative z-index child");
    assert!(red >= (W - 10) * 20 * 9 / 10, "{red} red px: the band shows beside the child");
}

#[test]
fn a_negative_z_index_child_paints_under_its_stacking_roots_own_text() {
    let dark = |band: &str| {
        let doc = Doc::new(W, H, 1.0, &Options::default()).unwrap();
        doc.add_stylesheet(&format!(
            "html, body {{ margin: 0; height: 100%; background: #fff; }}
             .bar {{ position: fixed; z-index: 20; top: 0; left: 0; width: 100px; height: 40px; color: #000; font: 30px sans-serif; }} {band}"
        ))
        .unwrap();
        let body = doc.create_element("body").unwrap();
        doc.append_child(0, body).unwrap();
        let bar = doc.create_element("div").unwrap();
        doc.set_attribute(bar, "class", "bar").unwrap();
        doc.append_child(body, bar).unwrap();
        doc.append_child(bar, doc.create_text("MMMM").unwrap()).unwrap();
        let red = count(&doc, |p| p[0] > 200 && p[1] < 80 && p[2] < 80);
        (count(&doc, |p| p[0] < 60 && p[1] < 60 && p[2] < 60), red)
    };
    let (alone, _) = dark("");
    let (over, red) = dark(".bar::before { content: ''; position: fixed; z-index: -1; top: 0; left: 0; right: 0; height: 40px; background: #f00; }");
    assert!(alone > 100, "{alone} dark px: the bar's text paints");
    assert_eq!(over, alone, "the bar's text paints above its negative z-index child");
    assert!(red > W * 40 / 2, "{red} red px: the band shows around the text");
}

#[test]
fn a_fixed_submenu_of_a_scrolling_fixed_menu_is_not_clipped_by_the_menu() {
    let doc = Doc::new(W, H, 1.0, &Options::default()).unwrap();
    doc.add_stylesheet(
        "html, body { margin: 0; height: 100%; background: #fff; }
         .menu { position: fixed; z-index: 50; top: 0; left: 0; width: 40px; height: 30px; overflow-y: auto; background: #ccc; }
         .item { position: relative; height: 10px; }
         .sub { position: fixed; z-index: 50; top: 40px; left: 60px; width: 40px; height: 30px; background: #00f; }",
    )
    .unwrap();
    let body = doc.create_element("body").unwrap();
    doc.append_child(0, body).unwrap();
    let mut parent = body;
    for class in ["menu", "item", "sub"] {
        let el = doc.create_element("div").unwrap();
        doc.set_attribute(el, "class", class).unwrap();
        doc.append_child(parent, el).unwrap();
        parent = el;
    }
    let blue = count(&doc, |p| p[0] < 80 && p[1] < 80 && p[2] > 200);
    assert!(blue >= 40 * 30 * 9 / 10, "{blue} blue px: the submenu (containing block: the viewport) shows outside the menu's scrollport");
}

fn page(width: u32, height: u32, html: &str) -> Doc {
    let doc = Doc::new(width, height, 1.0, &Options::default()).unwrap();
    doc.dom.parse_document(&format!("<!doctype html><style>html, body {{ margin: 0; background: #fff; }}</style>{html}")).unwrap();
    doc.commit();
    doc
}

fn pixels(doc: &Doc, size: (u32, u32), area: (u32, u32, u32, u32), keep: impl Fn(&[u8]) -> bool) -> u32 {
    let rgba = common::rasterize(doc.scene(), size);
    let (x0, y0, x1, y1) = area;
    (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|&(x, y)| keep(&rgba[((y * size.0 + x) * 4) as usize..][..4])).count() as u32
}

fn red(p: &[u8]) -> bool {
    p[0] > 200 && p[1] < 80 && p[2] < 80
}

fn green(p: &[u8]) -> bool {
    p[0] < 80 && p[1] > 200 && p[2] < 80
}

fn blue(p: &[u8]) -> bool {
    p[0] < 80 && p[1] < 80 && p[2] > 200
}

fn yellow(p: &[u8]) -> bool {
    p[0] > 200 && p[1] > 200 && p[2] < 80
}

fn id(doc: &Doc, id: &str) -> u32 {
    doc.dom.get_element_by_id(id)
}

#[test]
fn a_fixed_contained_layer_paints_and_hits_under_positioned_boxes_that_follow_it() {
    for contain in ["contain: strict;", ""] {
        let doc = page(
            W,
            H,
            &format!(
                "<style>.bg {{ position: fixed; inset: 0; {contain} background: #f00; }} main {{ position: relative; }}
                 .page {{ position: absolute; top: 20px; left: 20px; width: 60px; height: 40px; background: #0f0; contain: size style; }}</style>
                 <div><div class=bg id=bg></div></div><div><main><div class=page id=page></div></main></div>"
            ),
        );
        let green = pixels(&doc, (W, H), (0, 0, W, H), green);
        assert!(green >= 60 * 40 * 9 / 10, "{contain} {green} green px: the page follows the background in tree order and paints above it");
        assert_eq!(doc.dom.hit_test(50.0, 40.0), Some(id(&doc, "page")), "{contain} the page takes the hit, as it paints on top");
        assert_eq!(doc.dom.hit_test(100.0, 70.0), Some(id(&doc, "bg")), "{contain} the background takes hits beside the page");
    }
}

#[test]
fn a_relative_box_paints_and_hits_above_later_in_flow_blocks() {
    let doc = page(
        W,
        H,
        "<style>.a { height: 20px; } .x { position: relative; top: 10px; width: 40px; height: 20px; background: #0f0; }
         .b { height: 30px; background: #f00; }</style>
         <div class=a><div class=x id=x></div></div><div class=b id=b></div>",
    );
    let green = pixels(&doc, (W, H), (0, 20, 40, 30), green);
    assert!(green >= 40 * 10 * 9 / 10, "{green} green px: the positioned box paints above the block that follows its parent");
    assert_eq!(doc.dom.hit_test(10.0, 25.0), Some(id(&doc, "x")));
    assert_eq!(doc.dom.hit_test(60.0, 25.0), Some(id(&doc, "b")));
}

#[test]
fn a_stacking_context_without_z_index_paints_and_hits_above_later_in_flow_blocks() {
    for effect in ["opacity: 0.99", "transform: translateX(0px)", "contain: paint", "will-change: transform", "mix-blend-mode: multiply"] {
        let doc = page(
            W,
            H,
            &format!(
                "<style>.o {{ width: 40px; height: 20px; background: #00f; }} .c {{ margin-top: -10px; height: 20px; background: #ff0; }}</style>
                 <div class=o id=o style='{effect}'></div><div class=c></div>"
            ),
        );
        let blue = pixels(&doc, (W, H), (0, 10, 40, 20), blue);
        assert!(blue >= 40 * 10 * 9 / 10, "{effect}: {blue} blue px: the stacking context paints in tree order with positioned boxes, above in-flow blocks");
        assert_eq!(doc.dom.hit_test(10.0, 15.0), Some(id(&doc, "o")), "{effect}");
    }
}

#[test]
fn a_size_container_paints_with_the_in_flow_blocks() {
    for container in ["container-type: inline-size", "container-type: size"] {
        let doc = page(
            W,
            H,
            &format!(
                "<style>.o {{ width: 40px; height: 20px; background: #00f; }} .c {{ margin-top: -10px; height: 20px; background: #ff0; }}</style>
                 <div class=o id=o style='{container}'></div><div class=c id=c></div>"
            ),
        );
        let yellow = pixels(&doc, (W, H), (0, 10, 40, 20), yellow);
        assert!(yellow >= 40 * 10 * 9 / 10, "{container}: {yellow} yellow px: not a stacking context, the later block paints over it (as in Chrome)");
        assert_eq!(doc.dom.hit_test(10.0, 15.0), Some(id(&doc, "c")), "{container}");
    }
}

#[test]
fn a_negative_z_index_band_takes_hits_for_its_host() {
    let doc = page(
        W,
        H,
        "<style>html, body { height: 100%; } .bar { position: fixed; z-index: 20; top: 0; left: 0; width: 40px; height: 20px; }
         .bar::before { content: ''; position: fixed; z-index: -1; top: 0; left: 0; right: 0; height: 20px; background: #f00; }</style>
         <div class=bar id=bar>t</div>",
    );
    assert!(pixels(&doc, (W, H), (0, 0, W, 20), red) >= (W - 40) * 20 * 9 / 10);
    assert_eq!(doc.dom.hit_test(100.0, 10.0), Some(id(&doc, "bar")), "the band is the bar's ::before");
    assert_ne!(doc.dom.hit_test(100.0, 30.0), Some(id(&doc, "bar")));
}

#[test]
fn an_absolute_label_above_its_button_paints_and_hits() {
    for z in ["", "z-index: 1;"] {
        let doc = page(
            W,
            H,
            &format!(
                "<style>body {{ padding: 30px 10px; }} button {{ position: relative; }}
                 .label {{ position: absolute; bottom: 100%; left: 0; width: 52px; height: 16px; {z} background: #00f; }}</style>
                 <button id=b>Button<span class=label id=label></span></button>"
            ),
        );
        let blue = pixels(&doc, (W, H), (0, 0, W, 30), blue);
        assert!(blue >= 52 * 14 * 9 / 10, "{z} {blue} blue px: the label shows above the button");
        assert_eq!(doc.dom.hit_test(30.0, 22.0), Some(id(&doc, "label")), "{z}");
    }
}

#[test]
fn a_positioned_box_is_clipped_by_the_scroller_it_scrolls_in() {
    let doc = page(
        W,
        H,
        "<style>.s { width: 60px; height: 40px; overflow: hidden; } .s div { position: relative; height: 20px; }</style>
         <div class=s id=s><div id=re style='background: #f00'></div><div id=g style='background: #0f0'></div>
         <div id=bl style='background: #00f'></div><div id=ye style='background: #ff0'></div></div>",
    );
    doc.scroll_by(id(&doc, "s"), 0.0, 20.0).unwrap();
    doc.commit();
    let size = (W, H);
    assert_eq!(pixels(&doc, size, (0, 0, W, H), red), 0, "the first item is scrolled out");
    assert_eq!(pixels(&doc, size, (0, 0, W, H), yellow), 0, "the last item is below the scrollport");
    assert!(pixels(&doc, size, (0, 0, 60, 20), green) >= 60 * 20 * 9 / 10);
    assert!(pixels(&doc, size, (0, 20, 60, 40), blue) >= 60 * 20 * 9 / 10);
    assert_eq!(doc.dom.hit_test(10.0, 10.0), Some(id(&doc, "g")));
    assert_eq!(doc.dom.hit_test(10.0, 30.0), Some(id(&doc, "bl")));
    let below = doc.dom.hit_test(10.0, 50.0);
    assert!(!["re", "g", "bl", "ye"].iter().any(|i| below == Some(id(&doc, i))), "no item is hit below the scrollport");
}

#[test]
fn an_absolute_box_is_clipped_by_its_rounded_containing_block() {
    let doc = page(
        W,
        H,
        "<style>.card { position: relative; width: 60px; height: 40px; overflow: hidden; border-radius: 20px; }
         .card i { position: absolute; inset: -10px; background: #00f; }</style>
         <div class=card><i id=i></i></div>",
    );
    let size = (W, H);
    assert_eq!(pixels(&doc, size, (0, 0, 3, 3), blue), 0, "the corner is clipped round");
    assert_eq!(pixels(&doc, size, (0, 40, W, H), blue), 0, "nothing below the card");
    assert_eq!(pixels(&doc, size, (60, 0, W, H), blue), 0, "nothing right of the card");
    assert!(pixels(&doc, size, (20, 0, 40, 40), blue) >= 20 * 40 * 9 / 10);
    assert_eq!(doc.dom.hit_test(30.0, 20.0), Some(id(&doc, "i")));
    assert_ne!(doc.dom.hit_test(30.0, 45.0), Some(id(&doc, "i")), "the clipped part is not hit");
}

#[test]
fn an_overflow_clip_applies_only_to_boxes_whose_containing_block_chain_passes_it() {
    let doc = page(
        W,
        H,
        "<style>.o { width: 40px; height: 20px; overflow: hidden; }
         .free { position: absolute; top: 0; left: 0; width: 100px; height: 10px; background: #0f0; }
         .zc { position: relative; z-index: 1; width: 100px; height: 60px; background: #f00; }</style>
         <div class=o><div class=free id=free></div></div><div class=o><div class=zc id=zc></div></div>",
    );
    let size = (W, H);
    assert!(pixels(&doc, size, (40, 0, 100, 10), green) >= 60 * 10 * 9 / 10, "the absolute box's containing block is the viewport: not clipped");
    assert_eq!(doc.dom.hit_test(80.0, 5.0), Some(id(&doc, "free")));
    assert_eq!(pixels(&doc, size, (40, 20, W, H), red), 0, "the z-indexed relative box is clipped by its parent");
    assert!(pixels(&doc, size, (0, 20, 40, 40), red) >= 40 * 20 * 9 / 10);
    assert_ne!(doc.dom.hit_test(80.0, 30.0), Some(id(&doc, "zc")), "the clipped part is not hit");
}

#[test]
fn a_stacking_roots_own_text_takes_hits_over_its_negative_z_index_children() {
    let doc = page(
        W,
        H,
        "<style>#r { position: relative; z-index: 0; height: 40px; width: 110px; font: 30px/40px sans-serif; }
         #n { position: absolute; z-index: -1; inset: 0; background: #f00; }</style>
         <div id=r>MM<div id=n></div></div>",
    );
    assert_eq!(doc.dom.hit_test(10.0, 20.0), Some(id(&doc, "r")), "the text paints above the negative z-index child");
    assert_eq!(doc.dom.hit_test(105.0, 20.0), Some(id(&doc, "n")), "beside the text the child is on top");
}

#[test]
fn a_padded_stacking_root_with_text_hits_its_absolute_children_where_they_paint() {
    let doc = page(
        W,
        H,
        "<style>#p { position: relative; z-index: 0; padding: 20px; height: 20px; width: 60px; }
         #a { position: absolute; top: 0; left: 0; width: 15px; height: 15px; background: #0f0; }</style>
         <div id=p>text<div id=a></div></div>",
    );
    assert!(pixels(&doc, (W, H), (0, 0, 15, 15), green) >= 15 * 15 * 9 / 10);
    assert_eq!(doc.dom.hit_test(5.0, 5.0), Some(id(&doc, "a")));
}

#[test]
fn a_layer_adopted_from_outside_its_stacking_context_keeps_its_place_in_tree_order() {
    let doc = page(
        W,
        H,
        "<style>.w { isolation: isolate; } .blue { position: absolute; top: 10px; left: 10px; width: 40px; height: 40px; background: #00f; }
         .green { opacity: 0.99; width: 40px; height: 40px; background: #0f0; }</style>
         <div class=w><div class=blue id=blue></div><div class=green id=green></div></div>",
    );
    let green = pixels(&doc, (W, H), (10, 10, 40, 40), green);
    assert!(green >= 30 * 30 * 9 / 10, "{green} green px: the later layer paints above the absolute box whose containing block is outside the wrapper");
    assert_eq!(doc.dom.hit_test(20.0, 20.0), Some(id(&doc, "green")));
    assert_eq!(doc.dom.hit_test(45.0, 45.0), Some(id(&doc, "blue")));
}

#[test]
fn a_scrollers_overlay_scrollbar_paints_above_its_positioned_rows() {
    let thumb = |position: &str| {
        let doc = page(
            W,
            H,
            &format!(
                "<style>.s {{ width: 60px; height: 40px; overflow: auto; }} .s div {{ position: {position}; height: 20px; background: #0f0; }}</style>
                 <div class=s id=s><div></div><div></div><div></div><div></div><div></div><div></div></div>"
            ),
        );
        doc.scroll_by(id(&doc, "s"), 0.0, 20.0).unwrap();
        doc.commit();
        pixels(&doc, (W, H), (40, 0, 60, 40), |p| !green(p))
    };
    let in_flow = thumb("static");
    assert!(in_flow > 0, "the thumb shows over in-flow rows");
    assert_eq!(thumb("relative"), in_flow, "the thumb shows over positioned rows too");
    assert_eq!(thumb("relative; z-index: 1"), in_flow, "and over rows with a positive z-index");
}

#[test]
fn a_fixed_child_of_a_scrolled_fixed_box_paints_above_the_boxs_scrollbar() {
    let doc = page(
        W,
        H,
        "<style>#outer { position: fixed; top: 0; left: 0; width: 60px; height: 40px; overflow: auto; background: #f00; }
         #inner { position: fixed; top: 0; left: 0; width: 100px; height: 40px; background: #0f0; }</style>
         <div id=outer><div id=inner></div><div style='height: 200px'></div></div>",
    );
    doc.scroll_by(id(&doc, "outer"), 0.0, 40.0).unwrap();
    doc.commit();
    let not_green = pixels(&doc, (W, H), (0, 0, 100, 40), |p| !green(p));
    assert_eq!(not_green, 0, "the fixed child (containing block: the viewport) covers its parent and the parent's thumb, as a sibling would");
}

#[test]
fn layers_without_z_index_paint_and_hit_above_an_earlier_z_index_zero_sibling() {
    let (w, h) = (600, 140);
    let doc = page(
        w,
        h,
        "<style>.box { position: relative; width: 600px; height: 140px; }
         #bg { position: absolute; inset: 0; z-index: 0; background: #f00; }
         .row { display: flex; gap: 20px; padding: 20px; } .card { width: 160px; height: 100px; }
         .fill { width: 100%; height: 100%; background: #0f0; }</style>
         <div class=box><div id=bg></div><div class=row>
         <div class=card style='backdrop-filter: blur(4px)'><div class=fill id=c0></div></div>
         <div class=card style='opacity: 0.99'><div class=fill id=c1></div></div>
         <div class=card style='position: relative'><div class=fill id=c2></div></div>
         </div></div>",
    );
    for (i, card) in ["backdrop-filter: blur(4px)", "opacity: 0.99", "position: relative"].into_iter().enumerate() {
        let x0 = 20 + 180 * i as u32;
        let green = pixels(&doc, (w, h), (x0 + 10, 30, x0 + 150, 110), green);
        assert!(green >= 140 * 80 * 9 / 10, "{card}: {green} green px: the card follows the z-index: 0 box in tree order and paints above it");
        let centre = (x0 + 80) as f64;
        assert_eq!(doc.dom.hit_test(centre, 70.0), Some(id(&doc, &format!("c{i}"))), "{card}: the card takes the hit, as it paints on top");
    }
    assert_eq!(doc.dom.hit_test(5.0, 5.0), Some(id(&doc, "bg")), "the z-index: 0 box takes hits beside the cards");
}

#[test]
fn a_dialog_paints_and_hits_above_its_fixed_backdrop_inside_a_z_index_container() {
    // acdev#93 (Excalidraw's modals): a position: fixed backdrop with z-index: 1 and the dialog,
    // position: relative with z-index: 2, are siblings in a z-index: 1000 container; Chrome 158
    // paints the dialog on top and hits its button
    let (w, h) = (500, 300);
    let doc = page(
        w,
        h,
        "<div style='position: absolute; inset: 0; z-index: 1000'><div class=modal>
         <div id=bd style='position: fixed; inset: 0; z-index: 1; background: rgba(0, 0, 0, 0.4)'></div>
         <div id=dlg style='position: relative; z-index: 2; margin: 100px auto; width: 300px; height: 80px; background: #fff'>
         <button id=ok style='width: 60px; height: 30px'>OK</button></div></div></div>",
    );
    let white = |p: &[u8]| p[0] > 250 && p[1] > 250 && p[2] > 250;
    let grey = |p: &[u8]| (140..=165).contains(&p[0]) && p[0] == p[1] && p[1] == p[2];
    let in_dialog = pixels(&doc, (w, h), (180, 140, 400, 180), white);
    assert_eq!(in_dialog, 220 * 40, "{in_dialog} white px: the dialog is not under the backdrop");
    let around = pixels(&doc, (w, h), (0, 0, 500, 90), grey);
    assert_eq!(around, 500 * 90, "{around} grey px: the backdrop covers the page around the dialog");
    assert_eq!(doc.dom.hit_test(130.0, 115.0), Some(id(&doc, "ok")), "the button takes the click");
    assert_eq!(doc.dom.hit_test(250.0, 160.0), Some(id(&doc, "dlg")));
    assert_eq!(doc.dom.hit_test(10.0, 10.0), Some(id(&doc, "bd")), "the backdrop takes clicks around the dialog");
}
