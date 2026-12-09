use acde::render::{Document, Dom, NONE, Ns, Options};

use super::{by_id, error_name, page};
use crate::common::WaitFrame;

#[test]
fn selectors() {
    let (_doc, dom) = page(
        "<body><div id=a class='x y'><p class=x>1</p><p class='y x'>2</p><svg><linearGradient id=g /></svg></div>\
         <p class=x id=out>3</p></body>",
    );
    let a = by_id(&dom, "a");
    let document = dom.document();
    let ps = dom.query_selector_all(document, "p.x").unwrap();
    assert_eq!(ps.len(), 3);
    let inside = dom.query_selector_all(a, "p").unwrap();
    assert_eq!(inside, ps[..2].to_vec());
    assert_eq!(dom.query_selector(a, ".x").unwrap(), ps[0], "the root itself never matches");
    assert_eq!(dom.query_selector(a, "div p").unwrap(), ps[0], "ancestors outside the root take part");
    assert_eq!(dom.query_selector(a, "table").unwrap(), NONE);
    assert!(dom.matches(a, "div.y").unwrap());
    assert!(!dom.matches(a, "p").unwrap());
    assert_eq!(dom.closest(ps[1], "div").unwrap(), a);
    assert_eq!(dom.closest(ps[1], "p").unwrap(), ps[1]);
    assert_eq!(dom.closest(ps[1], "table").unwrap(), NONE);
    assert_eq!(error_name(dom.query_selector(a, "p[")), "SyntaxError");
    assert_eq!(error_name(dom.matches(a, "::nope(")), "SyntaxError");

    assert_eq!(dom.get_elements_by_class_name(document, "x y").unwrap(), vec![a, ps[1]]);
    assert_eq!(dom.get_elements_by_class_name(a, "x").unwrap(), ps[..2].to_vec());
    assert!(dom.get_elements_by_class_name(document, "  ").unwrap().is_empty());
    assert_eq!(dom.get_elements_by_tag_name(document, "P").unwrap(), ps);
    assert_eq!(dom.get_elements_by_tag_name(a, "*").unwrap().len(), 4);
    let g = by_id(&dom, "g");
    assert_eq!(dom.get_elements_by_tag_name(a, "linearGradient").unwrap(), vec![g]);
    assert!(dom.get_elements_by_tag_name(a, "lineargradient").unwrap().is_empty());
}

#[test]
fn dir_matches_the_html_directionality() {
    let (_doc, dom) = page(
        "<body><div id=r dir=rtl><span id=s>x</span><p id=a dir=auto>abc</p>\
         <bdi id=b>\u{5e9}\u{5dc}\u{5d5}\u{5dd}</bdi></div></body>",
    );
    let [r, s, a, b] = ["r", "s", "a", "b"].map(|id| by_id(&dom, id));
    assert!(dom.matches(r, ":dir(rtl)").unwrap());
    assert!(dom.matches(s, ":dir(rtl)").unwrap(), "inherited from the div");
    assert!(dom.matches(a, ":dir(ltr)").unwrap(), "dir=auto takes the first strong character of its text");
    assert!(dom.matches(b, ":dir(rtl)").unwrap(), "<bdi> is dir=auto, its text is Hebrew");
    assert!(!dom.matches(s, ":dir(ltr)").unwrap() && !dom.matches(s, ":dir(foo)").unwrap());
}

#[test]
fn form_state() {
    let (_doc, dom) = page(
        "<body style='margin:0'><input id=i value=default style='width:300px;font:16px sans-serif'>\
         <textarea id=t>area</textarea>\
         <form><input type=radio name=r id=r1 checked><input type=radio name=r id=r2></form>\
         <input type=radio name=r id=r3 checked><input type=checkbox id=c>\
         <select id=s><option>a</option><option value=bv selected>b</option><option>c</option></select>\
         <select id=e></select><input type=hidden id=h value=hv></body>",
    );
    let i = by_id(&dom, "i");
    assert_eq!(dom.value(i).unwrap(), "default");
    let short = dom.caret_rect(i, 7).unwrap()[0];
    dom.set_value(i, "a much longer value\n").unwrap();
    assert_eq!(dom.value(i).unwrap(), "a much longer value");
    assert_eq!(dom.get_attribute(i, "value").unwrap().as_deref(), Some("default"));
    assert!(dom.caret_rect(i, 19).unwrap()[0] > short + 20.0);
    dom.set_attribute(i, "value", "attr").unwrap();
    assert_eq!(dom.value(i).unwrap(), "a much longer value");
    dom.set_selection_range(i, 2, 6).unwrap();

    let t = by_id(&dom, "t");
    assert_eq!(dom.value(t).unwrap(), "area");
    dom.set_value(t, "two\nlines").unwrap();
    assert_eq!(dom.value(t).unwrap(), "two\nlines");
    assert_eq!(dom.text_content(t).unwrap(), "area");

    let (r1, r2, r3, c) = (by_id(&dom, "r1"), by_id(&dom, "r2"), by_id(&dom, "r3"), by_id(&dom, "c"));
    assert!(dom.checked(r1).unwrap());
    assert!(dom.matches(r1, ":checked").unwrap());
    assert!(!dom.checked(c).unwrap());
    dom.set_checked(c, true).unwrap();
    assert!(dom.checked(c).unwrap());
    assert!(dom.matches(c, ":checked").unwrap());
    assert!(!dom.has_attribute(c, "checked").unwrap());
    dom.set_checked(r2, true).unwrap();
    assert!(!dom.checked(r1).unwrap(), "same group (same form) unchecked");
    assert!(!dom.matches(r1, ":checked").unwrap());
    assert!(dom.checked(r3).unwrap(), "outside the form: another group");
    assert_eq!(dom.value(c).unwrap(), "on");

    let s = by_id(&dom, "s");
    assert_eq!(dom.selected_index(s).unwrap(), 1);
    assert_eq!(dom.value(s).unwrap(), "bv");
    dom.set_selected_index(s, 2).unwrap();
    assert_eq!(dom.value(s).unwrap(), "c");
    dom.set_value(s, "a").unwrap();
    assert_eq!(dom.selected_index(s).unwrap(), 0);
    dom.set_selected_index(s, 7).unwrap();
    assert_eq!(dom.selected_index(s).unwrap(), -1);
    assert_eq!(dom.selected_index(by_id(&dom, "e")).unwrap(), -1);

    let h = by_id(&dom, "h");
    assert_eq!(dom.value(h).unwrap(), "hv");
    dom.set_value(h, "new").unwrap();
    assert_eq!(dom.get_attribute(h, "value").unwrap().as_deref(), Some("new"), "default mode: the attribute");
}

#[test]
fn focus_active_and_selection() {
    let (doc, dom) = page(
        "<body style='margin:0'><div id=w><button id=b>go</button></div>\
         <p id=p style='font: 20px sans-serif'>select some of this text</p></body>",
    );
    let (w, b) = (by_id(&dom, "w"), by_id(&dom, "b"));
    dom.set_focus(b, true).unwrap();
    assert!(dom.matches(b, ":focus").unwrap());
    assert!(dom.matches(b, ":focus-visible").unwrap());
    assert!(dom.matches(w, ":focus-within").unwrap());
    dom.set_focus(b, false).unwrap();
    assert!(dom.matches(b, ":focus").unwrap());
    assert!(!dom.matches(b, ":focus-visible").unwrap());
    dom.set_focus(NONE, false).unwrap();
    assert!(!dom.matches(b, ":focus").unwrap());
    assert!(!dom.matches(w, ":focus-within").unwrap());

    dom.set_active(b).unwrap();
    assert!(dom.matches(b, ":active").unwrap());
    assert!(dom.matches(w, ":active").unwrap());
    dom.set_active(NONE).unwrap();
    assert!(!dom.matches(b, ":active").unwrap());

    let handle = doc.handle();
    dom.commit();
    let before = handle.wait_frame();
    assert_ne!(before.commit, 0);
    let p = by_id(&dom, "p");
    let text = dom.first_child(p).unwrap();
    dom.set_selection(text, 7, text, 11).unwrap();
    dom.commit();
    let after = handle.wait_frame();
    let rect = dom.rect(p).unwrap();
    let damage = after.plane.damage;
    assert!(damage.width > 0.0 && damage.y < rect[1] + rect[3] && damage.y + damage.height > rect[1]);
    dom.set_selection(p, 0, p, 1).unwrap();
    dom.set_selection(NONE, 0, NONE, 0).unwrap();
}

#[test]
fn a_stylesheet_added_while_an_element_is_active_restyles() {
    let (_doc, dom) = page(
        "<head><style>div { width: 10px; height: 20px } #b:active { height: 40px }</style></head>\
         <body style='margin:0'><div id=b class=late></div></body>",
    );
    let b = by_id(&dom, "b");
    assert_eq!(dom.rect(b).unwrap()[3], 20.0);
    dom.set_active(b).unwrap();
    let head = dom.query_selector(dom.document(), "head").unwrap();
    let style = dom.create_element(Ns::Html, "style").unwrap();
    let css = dom.create_text(".late { width: 50px } #b { margin-left: 5px }").unwrap();
    dom.insert_before(style, css, NONE).unwrap();
    dom.insert_before(head, style, NONE).unwrap();
    assert_eq!(dom.rect(b).unwrap(), [5.0, 0.0, 50.0, 40.0]);
}

#[test]
fn parse_color_knows_every_css_colour() {
    let (_doc, dom) = page("<!doctype html><html><body></body></html>");
    let rgba = |text: &str| dom.parse_color(text).map(|c| c.map(|v| (v * 255.0).round() as u8));
    assert_eq!(rgba("darkblue"), Some([0, 0, 139, 255]));
    assert_eq!(rgba("RebeccaPurple"), Some([102, 51, 153, 255]));
    assert_eq!(rgba("#0f08"), Some([0, 255, 0, 136]));
    assert_eq!(rgba("hsl(120 100% 25% / 50%)"), Some([0, 128, 0, 128]));
    assert_eq!(rgba("oklch(0.628 0.2577 29.23)"), Some([255, 0, 0, 255]));
    assert_eq!(rgba("transparent"), Some([0, 0, 0, 0]));
    assert_eq!(rgba("currentcolor"), Some([0, 0, 0, 255]));
    assert_eq!(rgba("not-a-colour"), None);
    assert_eq!(rgba("red blue"), None);
}

#[test]
fn style_sheet_rules_style_the_page() {
    let (_doc, dom) = page("<!doctype html><html><head><style id=s></style></head><body><p id=p>x</p></body></html>");
    let style = by_id(&dom, "s");
    let p = by_id(&dom, "p");
    assert_eq!(dom.sheet_rule_count(style).unwrap(), Some(0));
    assert_eq!(dom.sheet_insert_rule(style, "p { color: rgb(0, 128, 0) }", 0).unwrap(), 0);
    assert_eq!(dom.sheet_insert_rule(style, ".x { color: blue }", 1).unwrap(), 1);
    assert_eq!(dom.sheet_rule_count(style).unwrap(), Some(2));
    assert_eq!(dom.sheet_rule(style, 0).unwrap(), "p { color: rgb(0, 128, 0); }");
    assert_eq!(dom.computed_style(p, "", "color").unwrap(), "rgb(0, 128, 0)");
    assert_eq!(dom.text_content(style).unwrap(), "", "the element's text stays as it was");
    let name = |e: acde::render::Error| e.0.split(':').next().unwrap().to_owned();
    assert_eq!(dom.sheet_insert_rule(style, "p", 0).map_err(name), Err("SyntaxError".to_owned()));
    assert_eq!(dom.sheet_insert_rule(style, "p {}", 9).map_err(name), Err("IndexSizeError".to_owned()));
    dom.sheet_delete_rule(style, 0).unwrap();
    assert_eq!(dom.computed_style(p, "", "color").unwrap(), "rgb(0, 0, 0)");
    let detached = dom.create_element(Ns::Html, "style").unwrap();
    assert_eq!(dom.sheet_rule_count(detached).unwrap(), None);
}

fn animation_events(dom: &Dom) -> Vec<String> {
    dom.take_animation_events().events.into_iter().map(|e| format!("{} {} {} {}{}", e.kind, dom.id(e.target).unwrap(), e.name, e.elapsed, e.pseudo)).collect()
}

#[test]
fn css_animation_and_transition_events() {
    let doc = Document::new(400, 300, 1.0, &Options::default()).unwrap();
    let dom = doc.dom();
    let handle = doc.handle();
    dom.parse_document(
        "<head><style>@keyframes fade{to{opacity:0}} .out{animation:fade 100ms 2 forwards} \
         #t{transition:left 200ms 50ms linear;position:absolute;left:0} #t.go{left:50px} \
         #p::before{content:'';animation:fade 300ms}</style></head>\
         <body><div id=a></div><div id=t></div><div id=p></div></body>",
    )
    .unwrap();
    handle.tick(0.0);
    let mut seen = animation_events(&dom);
    let (a, t) = (by_id(&dom, "a"), by_id(&dom, "t"));
    dom.set_attribute(a, "class", "out").unwrap();
    dom.set_attribute(t, "class", "go").unwrap();
    for ms in (16..=400).step_by(16) {
        handle.tick(f64::from(ms));
        seen.extend(animation_events(&dom));
        dom.commit();
    }
    assert_eq!(
        seen,
        [
            "animationstart p fade 0::before",
            "transitionrun t left 0",
            "animationstart a fade 0",
            "transitionstart t left 0",
            "animationiteration a fade 0.1",
            "animationend a fade 0.2",
            "transitionend t left 0.2",
            "animationend p fade 0.3::before",
        ]
    );
    assert!(!dom.take_animation_events().animating);

    dom.set_attribute(a, "class", "").unwrap();
    handle.tick(500.0);
    assert!(animation_events(&dom).is_empty(), "an animation that ended is not canceled");
    dom.commit();

    dom.set_attribute(a, "class", "out").unwrap();
    handle.tick(516.0);
    assert_eq!(animation_events(&dom), ["animationstart a fade 0"], "started by the style pass that makes it");
    dom.commit();
    handle.tick(566.0);
    assert!(dom.take_animation_events().animating);
    dom.commit();
    dom.set_attribute(a, "class", "").unwrap();
    dom.set_attribute(t, "class", "").unwrap();
    handle.tick(582.0);
    let events = animation_events(&dom);
    dom.commit();
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(events[0], "transitionrun t left 0", "at the same time, transitions first");
    let canceled = events[1].strip_prefix("animationcancel a fade ").and_then(|v| v.parse::<f64>().ok());
    assert!(canceled.is_some_and(|v| (v - 0.066).abs() < 0.005), "{events:?}: the active time when it is canceled");

    dom.pin(t).unwrap();
    dom.remove(t).unwrap();
    handle.tick(600.0);
    let events = animation_events(&dom);
    assert_eq!(events, ["transitioncancel t left 0"], "canceled in its delay");
}

#[test]
fn has_selector_follows_state_attributes_and_tree() {
    let (_doc, dom) = page(
        "<head><style>.card:has(input:checked) { color: rgb(0, 128, 0) } main:has(.deep) { color: rgb(0, 0, 255) } \
         .y:has(+ .z) { color: rgb(255, 0, 0) }</style></head>\
         <body><label class=card id=card><input type=checkbox id=cb></label>\
         <main id=main><div><div><b id=b>x</b></div></div></main><p class=y id=y></p></body>",
    );
    let color = |id: &str| dom.computed_style(by_id(&dom, id), "", "color").unwrap();
    let black = "rgb(0, 0, 0)";
    assert!(dom.matches(by_id(&dom, "card"), ":has(input)").unwrap());
    assert_eq!(color("card"), black);
    dom.set_checked(by_id(&dom, "cb"), true).unwrap();
    assert_eq!(color("card"), "rgb(0, 128, 0)", "a descendant's state");
    dom.set_checked(by_id(&dom, "cb"), false).unwrap();
    assert_eq!(color("card"), black);

    dom.set_attribute(by_id(&dom, "b"), "class", "deep").unwrap();
    assert_eq!(color("main"), "rgb(0, 0, 255)", "a class three levels down");
    dom.remove_attribute(by_id(&dom, "b"), "class").unwrap();
    assert_eq!(color("main"), black);
    let deep = dom.create_element(Ns::Html, "i").unwrap();
    dom.set_attribute(deep, "class", "deep").unwrap();
    let inner = dom.first_child(dom.first_child(by_id(&dom, "main")).unwrap()).unwrap();
    dom.insert_before(inner, deep, NONE).unwrap();
    assert_eq!(color("main"), "rgb(0, 0, 255)", "an insertion");
    dom.remove(deep).unwrap();
    assert_eq!(color("main"), black, "a removal");

    let z = dom.create_element(Ns::Html, "p").unwrap();
    dom.set_attribute(z, "class", "z").unwrap();
    dom.insert_before(dom.query_selector(dom.document(), "body").unwrap(), z, NONE).unwrap();
    assert_eq!(color("y"), "rgb(255, 0, 0)", "a next sibling");
    dom.remove(z).unwrap();
    assert_eq!(color("y"), black);
}

#[test]
fn popover_and_modal_states() {
    let (_doc, dom) = page("<body><div id=p popover>pop</div><dialog id=d open>dialog</dialog><details id=s open><summary>s</summary></details></body>");
    let (p, d) = (by_id(&dom, "p"), by_id(&dom, "d"));
    assert_eq!(dom.computed_style(p, "", "display").unwrap(), "none");
    dom.set_open_state(p, false, true).unwrap();
    assert!(dom.matches(p, ":popover-open").unwrap());
    assert_eq!(dom.computed_style(p, "", "display").unwrap(), "block");
    assert_eq!(dom.computed_style(p, "", "position").unwrap(), "fixed");
    dom.set_open_state(p, false, false).unwrap();
    assert_eq!(dom.computed_style(p, "", "display").unwrap(), "none");
    assert!(!dom.matches(d, ":modal").unwrap());
    dom.set_open_state(d, true, true).unwrap();
    assert!(dom.matches(d, ":modal").unwrap());
    assert_eq!(dom.computed_style(d, "", "position").unwrap(), "fixed");
    assert!(dom.matches(d, ":open").unwrap() && dom.matches(by_id(&dom, "s"), ":open").unwrap());
}

#[test]
fn shadow_root_children_get_only_their_trees_styles() {
    let (_doc, dom) = page(
        "<head><style>body { margin: 0 } .big { width: 24px } #leak { width: 100px; padding: 10px }</style></head>\
         <body><div id=bar style='display: flex; flex-wrap: wrap; align-items: flex-start'>\
         <x-icon id=one><svg id=svg viewBox='0 0 36 36'></svg><style id=sheet></style></x-icon>\
         <x-icon id=two class=big><style id=sheet2></style></x-icon></div>\
         <div id=leak></div><svg id=outside viewBox='0 0 36 36' style='width: 50px; height: 50px'></svg></body>",
    );
    let css = ":host { display: inline-block; width: 16px; height: 16px } svg { display: block } * { box-sizing: border-box }";
    for (sheet, host) in [("sheet", "one"), ("sheet2", "two")] {
        let style = by_id(&dom, sheet);
        dom.set_text_content(style, css).unwrap();
        assert_eq!(dom.parent(style).unwrap(), by_id(&dom, host));
        dom.set_shadow_child(style, true).unwrap();
    }
    dom.set_shadow_child(by_id(&dom, "svg"), true).unwrap();

    assert_eq!(dom.rect(by_id(&dom, "one")).unwrap()[2..], [16.0, 16.0]);
    assert_eq!(dom.rect(by_id(&dom, "svg")).unwrap()[2..], [16.0, 16.0]);
    assert_eq!(dom.rect(by_id(&dom, "two")).unwrap()[2..], [24.0, 16.0], "the document's rule beats :host");
    assert_eq!(dom.rect(by_id(&dom, "bar")).unwrap()[3], 16.0);
    assert_eq!(dom.rect(by_id(&dom, "leak")).unwrap()[2], 120.0, "the shadow tree's * stays in it");
    assert_eq!(dom.computed_style(by_id(&dom, "outside"), "", "display").unwrap(), "inline");

    let svg = by_id(&dom, "svg");
    dom.insert_before(by_id(&dom, "leak"), svg, NONE).unwrap();
    assert_eq!(dom.computed_style(svg, "", "display").unwrap(), "inline", "out of the shadow root it leaves the tree");
}

#[test]
fn a_host_built_out_of_the_document_keeps_its_tree_when_it_connects() {
    let (_doc, dom) = page("<head><style>body { margin: 0 } #leak { width: 100px; padding: 10px }</style></head><body><div id=leak></div></body>");
    let host = dom.create_element(Ns::Html, "x-icon").unwrap();
    let svg = dom.create_element(Ns::Svg, "svg").unwrap();
    let style = dom.create_element(Ns::Html, "style").unwrap();
    dom.set_text_content(style, ":host { display: inline-block; width: 16px; height: 16px } svg { display: block } * { box-sizing: border-box }").unwrap();
    for child in [svg, style] {
        dom.insert_before(host, child, NONE).unwrap();
        dom.set_shadow_child(child, true).unwrap();
    }
    let body = dom.query_selector(dom.document(), "body").unwrap();
    dom.insert_before(body, host, NONE).unwrap();

    assert_eq!(dom.rect(host).unwrap()[2..], [16.0, 16.0]);
    assert_eq!(dom.computed_style(svg, "", "display").unwrap(), "block");
    assert_eq!(dom.rect(by_id(&dom, "leak")).unwrap()[2], 120.0);
}
