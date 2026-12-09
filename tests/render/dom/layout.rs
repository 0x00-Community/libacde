use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use acde::render::{Document, NONE, Ns, Options};

use super::{PNG, by_id, error_name, page};
use crate::common::WaitFrame;

#[test]
fn inner_text_follows_layout() {
    let (_doc, dom) =
        page("<body><div id=a>one <span>two</span>\n   three<div>block</div><p>para</p><span style='display:none'>hidden</span>x<br>y</div></body>");
    assert_eq!(dom.inner_text(by_id(&dom, "a")).unwrap(), "one two three\nblock\n\npara\n\nx\ny");
}

#[test]
fn layout_reads() {
    let (_doc, dom) = page(
        "<head><style>
            body { margin: 0; font: 20px/30px sans-serif }
            #box { position: absolute; left: 10px; top: 20px; width: 100px; height: 50px; color: red; padding: 5px }
            #box::before { content: 'b' }
            #wrap { position: absolute; left: 0; top: 200px; width: 60px }
            #t { position: absolute; left: 300px; top: 0; transform: translateX(50px) }
            iframe { position: absolute; left: 400px; top: 300px; width: 100px; height: 100px; border: 0 }
         </style></head>
         <body><div id=box>x</div><div id=wrap><span id=s>several words on lines</span></div>
         <div id=t style='width:10px;height:10px'></div><div id=none style='display:none'><i id=deep></i></div>
         <iframe id=f></iframe></body>",
    );
    let bx = by_id(&dom, "box");
    assert_eq!(dom.rect(bx).unwrap(), [10.0, 20.0, 110.0, 60.0]);
    assert_eq!(dom.rect(by_id(&dom, "t")).unwrap()[0], 350.0, "after transforms");
    assert_eq!(dom.rect(by_id(&dom, "none")).unwrap(), [0.0; 4]);
    let s = by_id(&dom, "s");
    let lines = dom.client_rects(s).unwrap();
    assert!(lines.len() >= 2, "{lines:?}");
    assert!(dom.client_rects(by_id(&dom, "deep")).unwrap().is_empty());

    let m = dom.metrics(bx).unwrap().unwrap();
    assert_eq!((m.offset_left, m.offset_top, m.offset_width, m.client_width), (10.0, 20.0, 110.0, 110.0));
    assert_eq!(m.offset_parent, Some(dom.query_selector(dom.document(), "body").unwrap()));
    assert!(dom.metrics(by_id(&dom, "deep")).unwrap().is_none());
    assert!(dom.metrics(dom.create_element(Ns::Html, "div").unwrap()).unwrap().is_none());

    assert_eq!(dom.hit_test(20.0, 30.0), Some(bx));
    let f = by_id(&dom, "f");
    assert_eq!(dom.hit_test(450.0, 350.0), Some(f));
    assert_eq!(dom.hit_test(-5.0, 10.0), None);
    let all = dom.hit_test_all(20.0, 30.0);
    assert_eq!(all[0], bx);
    assert!(all.contains(&dom.query_selector(dom.document(), "body").unwrap()));

    assert_eq!(dom.computed_style(bx, "", "color").unwrap(), "rgb(255, 0, 0)");
    assert_eq!(dom.computed_style(bx, "", "width").unwrap(), "100px");
    assert_eq!(dom.computed_style(bx, "", "not-a-property").unwrap(), "");
    assert_eq!(dom.computed_style(bx, "::before", "content").unwrap(), "\"b\"");
    let all = dom.computed_style_all(bx, "").unwrap();
    let display = all.chunks(2).find(|p| p[0] == "display").unwrap();
    assert_eq!(display[1], "block");

    let text = dom.first_child(s).unwrap();
    let caret = dom.caret_rect(text, 0).unwrap();
    assert_eq!(caret[1], 200.0);
    assert!(caret[3] > 0.0);
    let point = dom.caret_from_point(caret[0] + 1.0, caret[1] + 5.0).unwrap();
    assert_eq!((point.node, point.offset), (text, 0));
    assert!(dom.text_rects(text, 0, 20).unwrap().len() >= 2);

    assert!(dom.match_media("(min-width: 500px)"));
    assert!(!dom.match_media("(max-width: 500px)"));
    assert!(dom.match_media("screen and (orientation: landscape)"));
    assert!(!dom.match_media("print"));
    dom.resize(400, 600, 1.0);
    assert!(dom.match_media("(max-width: 500px)"));
    assert_eq!(dom.viewport().width, 400.0);
}

#[test]
fn scrolling() {
    let (doc, dom) = page(
        "<body style='margin:0;height:3000px'><div id=l style='position:absolute;top:0;left:0;width:100px;height:100px;overflow:scroll'>\
         <div style='height:1000px'></div></div></body>",
    );
    let l = by_id(&dom, "l");
    assert!(dom.take_scrolled().is_empty());
    dom.scroll_to(l, 0.0, 300.0, false).unwrap();
    assert_eq!(dom.metrics(l).unwrap().unwrap().scroll_top, 300.0);
    assert_eq!(dom.take_scrolled(), vec![l]);
    assert!(dom.take_scrolled().is_empty(), "reported once");
    dom.scroll_to(l, 0.0, 99999.0, false).unwrap();
    let m = dom.metrics(l).unwrap().unwrap();
    assert_eq!(m.scroll_top, m.scroll_height - m.client_height, "clamped");
    assert_eq!(dom.take_scrolled(), vec![l]);

    let document = dom.document();
    dom.scroll_to(document, 0.0, 500.0, false).unwrap();
    assert_eq!(dom.take_scrolled(), vec![document]);
    let html = dom.children(document).unwrap()[0];
    assert_eq!(dom.metrics(html).unwrap().unwrap().scroll_top, 500.0);
    dom.scroll_to(html, 0.0, 0.0, false).unwrap();
    assert_eq!(dom.take_scrolled(), vec![document]);

    dom.commit();
    let handle = doc.handle();
    handle.scroll_at(50.0, 50.0, 0.0, -40.0);
    doc.sync();
    assert_eq!(dom.take_scrolled(), vec![l]);
}

#[test]
fn images() {
    let (_doc, dom) = page(&format!("<body><img id=ok src='{PNG}'><img id=bad src='/nothing-here.png'><img id=none></body>"));
    let (ok, bad, none) = (by_id(&dom, "ok"), by_id(&dom, "bad"), by_id(&dom, "none"));
    let mut loaded = dom.take_loaded();
    loaded.sort();
    let mut expected = vec![ok, bad];
    expected.sort();
    assert_eq!(loaded, expected);
    assert!(dom.take_loaded().is_empty(), "reported once");
    assert_eq!(dom.image_state(ok).unwrap(), [2.0, 3.0, 1.0]);
    assert_eq!(dom.image_state(bad).unwrap(), [0.0, 0.0, 2.0]);
    assert_eq!(dom.image_state(none).unwrap(), [0.0, 0.0, 2.0]);

    let img = dom.create_element(Ns::Html, "img").unwrap();
    dom.set_attribute(img, "src", PNG).unwrap();
    assert_eq!(dom.take_loaded(), vec![img], "an image out of the document loads too, as new Image() does");
    assert_eq!(dom.image_state(img).unwrap(), [2.0, 3.0, 1.0]);
    dom.insert_before(dom.query_selector(dom.document(), "body").unwrap(), img, NONE).unwrap();
    assert!(dom.take_loaded().is_empty(), "inserting it does not load it again");
    assert_eq!(dom.image_state(img).unwrap(), [2.0, 3.0, 1.0]);
    let missing = dom.create_element(Ns::Html, "img").unwrap();
    dom.set_attribute(missing, "src", "/nothing-here.png").unwrap();
    assert_eq!(dom.take_loaded(), vec![missing]);
    assert_eq!(dom.image_state(missing).unwrap(), [0.0, 0.0, 2.0], "and fails out of the document too");
    dom.set_attribute(none, "src", PNG).unwrap();
    assert_eq!(dom.take_loaded(), vec![none]);
}

#[test]
fn canvas_and_capture() {
    let (_doc, dom) =
        page("<body style='margin:0'><canvas id=c width=20 height=10></canvas><div id=d style='width:30px;height:30px;background:blue'></div></body>");
    let c = by_id(&dom, "c");
    let mut ops = vec![4u8, 0];
    [1.0f32, 0.0, 0.0, 1.0].iter().for_each(|v| ops.extend(v.to_le_bytes()));
    ops.extend([43u8, 0]);
    [0.0f32, 0.0, 5.0, 5.0].iter().for_each(|v| ops.extend(v.to_le_bytes()));
    dom.canvas(c, &ops).unwrap();
    let pixels = dom.get_image_data(c, 0.0, 0.0, 20.0, 10.0).unwrap();
    assert_eq!(pixels.len(), 20 * 10 * 4);
    assert_eq!(&pixels[..4], &[255, 0, 0, 255]);
    assert_eq!(&pixels[(10 * 4)..(10 * 4 + 4)], &[0, 0, 0, 0]);
    assert!(dom.to_data_url(c, "image/png", f64::NAN).unwrap().starts_with("data:image/png;base64,"));
    assert!(dom.measure_text(c, "10px sans-serif", "hello").unwrap().width > 10.0);
    assert_eq!(error_name(dom.canvas(by_id(&dom, "d"), &ops)), "InvalidStateError");
    let shot = dom.capture(by_id(&dom, "d"), 1.0).unwrap().unwrap();
    assert_eq!((shot.pixel_width, shot.pixel_height), (30, 30));
    assert_eq!(shot.pixel(15, 15), [0, 0, 255, 255]);
}

#[test]
fn commit_gate() {
    let doc = Document::new(400, 300, 1.0, &Options::default()).unwrap();
    let dom = doc.dom();
    let handle = doc.handle();
    let wakes = Arc::new(AtomicUsize::new(0));
    let counter = wakes.clone();
    handle.set_waker(Box::new(move || _ = counter.fetch_add(1, Ordering::SeqCst)));

    dom.parse_document(
        "<head><style>body{margin:0} #m{position:absolute;left:0;top:0;width:10px;height:10px;background:red;\
         transition:left 1000ms linear} #m.go{left:100px}</style></head><body><div id=m></div></body>",
    )
    .unwrap();
    handle.tick(16.0);
    handle.invalidate();
    doc.sync();
    assert!(handle.frame().is_none(), "uncommitted document painted");
    assert_eq!(wakes.load(Ordering::SeqCst), 0);

    dom.commit();
    let first = handle.wait_frame();
    assert_ne!(first.commit, 0);
    assert!(first.plane.damage.width > 0.0);

    let m = by_id(&dom, "m");
    dom.set_attribute(m, "class", "go").unwrap();
    for t in 2..10 {
        handle.tick(f64::from(t) * 16.0);
    }
    handle.invalidate();
    doc.sync();
    assert!(handle.frame().is_none(), "half-done task painted");
    dom.commit();
    let frame = handle.wait_frame();
    assert!(frame.commit > first.commit);
    assert!(frame.animating);
    let mut frames = 0;
    for t in 10..30 {
        handle.tick(f64::from(t) * 16.0);
        doc.sync();
        if handle.frame().is_some() {
            frames += 1;
        }
    }
    assert!(frames >= 15, "{frames} frames while animating");
    let seq = doc.handle().commit();
    dom.commit();
    doc.sync();
    _ = handle.frame();
    assert_eq!(doc.handle().commit(), seq + 1, "Dom::commit without changes takes no number");
    dom.set_attribute(m, "class", "").unwrap();
    dom.commit();
    let frame = handle.wait_frame_after(seq + 1);
    assert_eq!(frame.commit, seq + 2);
}

#[test]
fn js_mutates_while_render_animates() {
    let doc = Document::new(400, 300, 1.0, &Options::default()).unwrap();
    let dom = doc.dom();
    dom.parse_document(
        "<head><style>@keyframes spin { from { transform: rotate(0deg) } to { transform: rotate(360deg) } }
         #s { width: 50px; height: 50px; background: blue; animation: spin 500ms linear infinite }
         .row { height: 4px; background: green }</style></head>
         <body><div id=s></div><div id=list></div></body>",
    )
    .unwrap();
    dom.commit();
    let handle = doc.handle();
    let done = Arc::new(AtomicBool::new(false));
    let compositor = {
        let (handle, done) = (handle.clone(), done.clone());
        std::thread::spawn(move || {
            let mut frames = 0;
            let mut t = 0.0;
            while !done.load(Ordering::SeqCst) {
                t += 8.0;
                handle.tick(t);
                if let Some(frame) = handle.frame() {
                    assert!(frame.animating);
                    assert_ne!(frame.commit, 0);
                    frames += 1;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            frames
        })
    };
    let list = by_id(&dom, "list");
    let start = Instant::now();
    let mut rows = Vec::new();
    for i in 0..400 {
        let row = dom.create_element(Ns::Html, "div").unwrap();
        dom.set_attribute(row, "class", "row").unwrap();
        dom.insert_before(list, row, NONE).unwrap();
        rows.push(row);
        if i % 3 == 0 && rows.len() > 1 {
            let gone = rows.remove(0);
            dom.remove(gone).unwrap();
        }
        let r = dom.rect(row).unwrap();
        assert_eq!(r[3], 4.0);
        if i % 10 == 0 {
            dom.commit();
        }
    }
    dom.commit();
    std::thread::sleep(Duration::from_millis(150));
    done.store(true, Ordering::SeqCst);
    let frames = compositor.join().unwrap();
    assert!(frames > 20, "{frames} frames in {:?}", start.elapsed());
    assert_eq!(dom.child_count(list).unwrap() as usize, rows.len());
    assert_eq!(dom.stats().panics, 0);
}

#[test]
#[ignore]
fn call_cost() {
    let (_doc, dom) = page("<body><div id=a><p>x</p><p>y</p><p>z</p></div></body>");
    let a = by_id(&dom, "a");
    let p = dom.first_child(a).unwrap();
    let n = 200_000;
    let time = |name: &str, f: &dyn Fn()| {
        let start = Instant::now();
        for _ in 0..n {
            f();
        }
        println!("{name}: {:.0} ns/call", start.elapsed().as_nanos() as f64 / f64::from(n));
    };
    time("parent", &|| _ = dom.parent(p).unwrap());
    time("next_sibling", &|| _ = dom.next_sibling(p).unwrap());
    time("node_type", &|| _ = dom.node_type(p).unwrap());
    time("get_attribute", &|| _ = dom.get_attribute(a, "id").unwrap());
    time("set_attribute", &|| _ = dom.set_attribute(a, "data-x", "1").unwrap());
    time("rect (layout clean)", &|| _ = dom.rect(a).unwrap());
    let t = dom.first_child(p).unwrap();
    time("set_data", &|| dom.set_data(t, "x").unwrap());
}

#[test]
fn a_scroll_box_whose_content_shrinks_is_scrolled_back_into_range() {
    let (_doc, dom) = page(
        "<body style='margin:0'><div id=box style='height:100px;overflow:auto'><div id=content style='height:400px'></div></div>\
         <div id=tall style='height:2000px'></div></body>",
    );
    let (b, content, tall) = (by_id(&dom, "box"), by_id(&dom, "content"), by_id(&dom, "tall"));
    dom.scroll_to(b, 0.0, 250.0, false).unwrap();
    dom.scroll_to(dom.document(), 0.0, 1500.0, false).unwrap();
    dom.take_scrolled();
    dom.set_attribute(content, "style", "height:150px").unwrap();
    dom.set_attribute(tall, "style", "height:100px").unwrap();
    assert_eq!(dom.metrics(b).unwrap().unwrap().scroll_top, 50.0, "clamped to the new end");
    let html = dom.children(dom.document()).unwrap()[0];
    assert_eq!(dom.metrics(html).unwrap().unwrap().scroll_top, 0.0, "the viewport too");
    let mut scrolled = dom.take_scrolled();
    scrolled.sort();
    let mut expected = vec![b, dom.document()];
    expected.sort();
    assert_eq!(scrolled, expected, "reported as scrolls");
    dom.set_attribute(content, "style", "height:50px").unwrap();
    assert_eq!(dom.metrics(b).unwrap().unwrap().scroll_top, 0.0);
}

#[test]
fn scrolling_a_box_right_after_its_content_and_styles_are_swapped() {
    let (_doc, dom) = page(
        "<head><style id=sheet>.flow p { margin: 0; height: 40px }</style></head>\
         <body style='margin:0'><div id=host class=reading data-theme=light style='height:100px;overflow:auto'>\
         <div class=flow data-spine=0><p>old</p></div></div></body>",
    );
    let (host, sheet) = (by_id(&dom, "host"), by_id(&dom, "sheet"));
    dom.scroll_to(host, 0.0, 20.0, false).unwrap();
    assert_eq!(dom.metrics(host).unwrap().unwrap().scroll_top, 0.0, "nothing to scroll yet");
    for spine in 1..=3 {
        let text = dom.first_child(sheet).unwrap();
        dom.set_data(text, &format!(".flow[data-spine='{spine}'] p {{ margin: 0; height: {}px }} .page-spacer {{ height: 10px }}", 30 + spine * 10)).unwrap();
        dom.set_attribute(host, "data-theme", if spine % 2 == 0 { "light" } else { "dark" }).unwrap();
        dom.set_attribute(host, "class", &format!("reading spine-{spine}")).unwrap();
        let flow = dom.create_element(Ns::Html, "div").unwrap();
        dom.set_attribute(flow, "class", "flow").unwrap();
        dom.set_attribute(flow, "data-spine", &spine.to_string()).unwrap();
        for _ in 0..10 {
            let p = dom.create_element(Ns::Html, "p").unwrap();
            dom.insert_before(p, dom.create_text("line").unwrap(), NONE).unwrap();
            dom.insert_before(flow, p, NONE).unwrap();
        }
        let spacer = dom.create_element(Ns::Html, "div").unwrap();
        dom.set_attribute(spacer, "class", "page-spacer").unwrap();
        dom.set_attribute(spacer, "aria-hidden", "true").unwrap();
        dom.insert_before(flow, spacer, NONE).unwrap();
        for old in dom.children(host).unwrap() {
            dom.remove(old).unwrap();
        }
        dom.insert_before(host, flow, NONE).unwrap();
        dom.scroll_to(host, 0.0, 0.0, false).unwrap();
        let m = dom.metrics(host).unwrap().unwrap();
        assert_eq!((m.scroll_top, m.scroll_height), (0.0, f64::from(10 * (30 + spine * 10) + 10)), "spine {spine}");
        dom.scroll_to(host, 0.0, 150.0, false).unwrap();
        assert_eq!(dom.metrics(host).unwrap().unwrap().scroll_top, 150.0, "spine {spine}");
    }
}

#[test]
fn range_inputs_sanitize_their_value_and_paint_a_thumb() {
    let (_doc, dom) = page(
        "<body><input type=range id=a><input type=range id=b min=1.2 max=2.4 step=0.1 value=1.8><input type=range id=c min=0 max=10 step=3 value=10>\
         <input type=range id=d min=5 max=1 value=7><input type=range id=e step=any value=33.3333></body>",
    );
    let value = |id: &str| dom.value(by_id(&dom, id)).unwrap();
    assert_eq!(value("a"), "50");
    assert_eq!(value("b"), "1.8");
    assert_eq!(value("c"), "9", "the largest step value not above max");
    assert_eq!(value("d"), "5", "max below min becomes min");
    assert_eq!(value("e"), "33.3333");
    let b = by_id(&dom, "b");
    dom.set_value(b, "9").unwrap();
    assert_eq!(value("b"), "2.4");
    dom.set_value(b, "1.86").unwrap();
    assert_eq!(value("b"), "1.9");
    dom.set_value(b, "nonsense").unwrap();
    assert_eq!(value("b"), "1.8");
    dom.set_attribute(b, "max", "1.5").unwrap();
    assert_eq!(value("b"), "1.5");
    let r = dom.rect(by_id(&dom, "a")).unwrap();
    assert_eq!((r[2], r[3]), (129.0, 16.0));
}

#[test]
fn textarea_scroll_height() {
    let (_doc, dom) = page(
        "<head><style>textarea { font: 16px/20px sans-serif; padding: 8px; border: 1px solid; box-sizing: border-box; \
         width: 300px; display: block }</style></head><body><textarea id=a rows=1></textarea></body>",
    );
    let a = by_id(&dom, "a");
    let lines = "one\ntwo\nthree\nfour";
    dom.set_value(a, lines).unwrap();
    let m = dom.metrics(a).unwrap().unwrap();
    assert_eq!((m.client_height, m.scroll_height), (36.0, 96.0), "scrollHeight covers the four lines and the padding");
}

#[test]
fn svg_children_have_client_rects() {
    let (_doc, dom) = page(
        "<body style='margin:0'><svg id=s width=200 height=100 viewBox='0 0 100 50' style='padding:5px'>\
         <rect id=r x=10 y=10 width=40 height=20 /><g transform='translate(50,0)'><circle id=c cx=10 cy=10 r=5 /></g>\
         <text id=t x=10 y=45 font-size=10>Hello</text></svg></body>",
    );
    let rect = |id| dom.rect(by_id(&dom, id)).unwrap().map(|v| (v * 1000.0).round() / 1000.0);
    let r = rect("r");
    assert_eq!(r, [25.0, 25.0, 80.0, 40.0], "viewBox scale 2, padding 5");
    let c = rect("c");
    assert_eq!(c, [115.0, 15.0, 20.0, 20.0]);
    let t = rect("t");
    assert!(t[0] > 20.0 && t[2] > 30.0 && t[3] > 10.0, "text drawn with a box: {t:?}");
    assert_eq!(dom.computed_style(by_id(&dom, "t"), "", "font-size").unwrap(), "10px", "font-size=10 is in user units");
}
