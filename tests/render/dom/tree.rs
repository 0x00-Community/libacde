use acde::render::{NONE, NodeType, Ns};

use super::{by_id, error_name, page};

#[test]
fn document_and_tree_reads() {
    let (_doc, dom) = page(
        "<!DOCTYPE html><html><head><title>t</title></head>\
         <body><div id=a class='x y'>Hi<b>there</b></div><!--note--><p>last</p></body></html>",
    );
    let document = dom.document();
    assert_eq!(dom.node_type(document).unwrap(), NodeType::Document);
    assert_eq!(dom.document(), document, "the same id every time");
    let doctype = dom.first_child(document).unwrap();
    assert_eq!(dom.node_type(doctype).unwrap(), NodeType::DocumentType);
    assert_eq!(dom.document_type(doctype).unwrap().0, "html");
    let html = dom.next_sibling(doctype).unwrap();
    assert_eq!(dom.local_name(html).unwrap(), "html");
    assert_eq!(dom.last_child(document).unwrap(), html);
    assert_eq!(dom.previous_sibling(html).unwrap(), doctype);
    assert_eq!(dom.parent(html).unwrap(), document);
    assert_eq!(dom.parent(document).unwrap(), NONE);
    assert_eq!(dom.children(document).unwrap(), vec![html]);
    assert_eq!(dom.child_nodes(document).unwrap(), vec![doctype, html]);

    let a = by_id(&dom, "a");
    let body = dom.parent(a).unwrap();
    assert_eq!(dom.local_name(body).unwrap(), "body");
    assert_eq!(dom.child_count(body).unwrap(), 3);
    let kids = dom.child_nodes(body).unwrap();
    assert_eq!(dom.node_type(kids[1]).unwrap(), NodeType::Comment);
    assert_eq!(dom.data(kids[1]).unwrap(), "note");
    assert_eq!(dom.children(body).unwrap(), vec![a, kids[2]]);
    let hi = dom.first_child(a).unwrap();
    assert_eq!(dom.node_type(hi).unwrap(), NodeType::Text);
    assert_eq!(dom.data(hi).unwrap(), "Hi");
    assert_eq!(dom.next_sibling(dom.last_child(a).unwrap()).unwrap(), NONE);
    assert_eq!(dom.previous_sibling(hi).unwrap(), NONE);
    assert_eq!(dom.first_child(hi).unwrap(), NONE);
    assert!(dom.is_connected(hi).unwrap());
    assert!(dom.is_connected(document).unwrap());
    assert_eq!(dom.namespace(a).unwrap(), Ns::Html);
    assert_eq!(dom.id(a).unwrap(), "a");
    assert_eq!(dom.class_name(a).unwrap(), "x y");
    assert_eq!(dom.class_name(body).unwrap(), "");
    assert_eq!(dom.text_content(a).unwrap(), "Hithere");
    assert_eq!(dom.text_content(document).unwrap(), "");
    assert_eq!(dom.node_type(9999).map_err(|e| e.0.split(':').next().unwrap().to_owned()), Err("NotFoundError".into()));
    assert_eq!(dom.get_element_by_id("missing"), NONE);
    let viewport = dom.viewport();
    assert_eq!((viewport.width, viewport.height, viewport.scale), (800.0, 600.0, 1.0));
}

#[test]
fn noscript_is_text_and_scripts_stay() {
    let (_doc, dom) = page("<body><noscript><b>x</b></noscript><script id=s>let a = 1 < 2</script></body>");
    let noscript = dom.query_selector(dom.document(), "noscript").unwrap();
    let text = dom.first_child(noscript).unwrap();
    assert_eq!(dom.node_type(text).unwrap(), NodeType::Text);
    assert_eq!(dom.data(text).unwrap(), "<b>x</b>");
    assert_eq!(dom.text_content(by_id(&dom, "s")).unwrap(), "let a = 1 < 2");
}

#[test]
fn creation_and_tree_mutation() {
    let (_doc, dom) = page("<body><div id=a></div><div id=b></div></body>");
    let (a, b) = (by_id(&dom, "a"), by_id(&dom, "b"));
    let span = dom.create_element(Ns::Html, "SPAN").unwrap();
    assert_eq!(dom.local_name(span).unwrap(), "span");
    assert!(!dom.is_connected(span).unwrap());
    let text = dom.create_text("hello").unwrap();
    let comment = dom.create_comment("c").unwrap();
    assert_eq!(dom.node_type(comment).unwrap(), NodeType::Comment);
    dom.insert_before(span, text, NONE).unwrap();
    dom.insert_before(a, span, NONE).unwrap();
    assert!(dom.is_connected(text).unwrap());
    assert_eq!(dom.text_content(a).unwrap(), "hello");

    dom.insert_before(b, span, NONE).unwrap();
    assert_eq!(dom.child_count(a).unwrap(), 0);
    assert_eq!(dom.child_nodes(b).unwrap(), vec![span]);
    dom.insert_before(b, comment, span).unwrap();
    assert_eq!(dom.child_nodes(b).unwrap(), vec![comment, span]);
    dom.insert_before(b, comment, comment).unwrap();
    assert_eq!(dom.child_nodes(b).unwrap(), vec![comment, span]);

    let fragment = dom.create_fragment().unwrap();
    assert_eq!(dom.node_type(fragment).unwrap(), NodeType::DocumentFragment);
    let (x, y) = (dom.create_element(Ns::Html, "i").unwrap(), dom.create_element(Ns::Html, "u").unwrap());
    dom.insert_before(fragment, x, NONE).unwrap();
    dom.insert_before(fragment, y, NONE).unwrap();
    dom.insert_before(b, fragment, span).unwrap();
    assert_eq!(dom.child_nodes(b).unwrap(), vec![comment, x, y, span]);
    assert_eq!(dom.child_count(fragment).unwrap(), 0);
    assert_eq!(dom.parent(x).unwrap(), b);

    dom.pin(y).unwrap();
    dom.remove(y).unwrap();
    assert_eq!(dom.parent(y).unwrap(), NONE);
    assert!(!dom.is_connected(y).unwrap());
    dom.remove(y).unwrap();

    dom.pin(x).unwrap();
    dom.replace_children(b, &[y, x]).unwrap();
    assert_eq!(dom.child_nodes(b).unwrap(), vec![y, x]);
    dom.replace_children(b, &[]).unwrap();
    assert_eq!(dom.child_count(b).unwrap(), 0);

    dom.insert_before(a, b, NONE).unwrap();
    assert_eq!(error_name(dom.insert_before(b, a, NONE)), "HierarchyRequestError");
    assert_eq!(error_name(dom.insert_before(b, b, NONE)), "HierarchyRequestError");
    assert_eq!(error_name(dom.insert_before(a, x, span)), "NotFoundError");
    let leaf = dom.create_text("leaf").unwrap();
    assert_eq!(error_name(dom.insert_before(leaf, x, NONE)), "HierarchyRequestError");
    let document = dom.document();
    assert_eq!(error_name(dom.insert_before(document, x, NONE)), "HierarchyRequestError");
    let t = dom.create_text("t").unwrap();
    assert_eq!(error_name(dom.insert_before(document, t, NONE)), "HierarchyRequestError");
    assert_eq!(error_name(dom.insert_before(a, document, NONE)), "HierarchyRequestError");
    let doctype = dom.create_document_type("html", "", "").unwrap();
    assert_eq!(error_name(dom.insert_before(a, doctype, NONE)), "HierarchyRequestError");
    assert_eq!(error_name(dom.create_element(Ns::Html, "a b")), "InvalidCharacterError");
    assert_eq!(error_name(dom.create_element(Ns::Html, "")), "InvalidCharacterError");
    assert_eq!(error_name(dom.set_attribute(a, "a=b", "")), "InvalidCharacterError");
    dom.create_element(Ns::Html, "my-element").unwrap();
    dom.create_element(Ns::Html, "_x").unwrap();
}

#[test]
fn document_children_rules() {
    let (_doc, dom) = page("<!doctype html><html></html>");
    let document = dom.document();
    let html = dom.children(document).unwrap()[0];
    let doctype = dom.create_document_type("html", "", "").unwrap();
    assert_eq!(error_name(dom.insert_before(document, doctype, NONE)), "HierarchyRequestError");
    let first = dom.first_child(document).unwrap();
    let element = dom.create_element(Ns::Html, "x").unwrap();
    assert_eq!(error_name(dom.insert_before(document, element, first)), "HierarchyRequestError");
    dom.replace_children(document, &[first, element]).unwrap();
    assert_eq!(dom.children(document).unwrap(), vec![element]);
    assert!(!dom.is_connected(html).unwrap_or(false));
}

#[test]
fn compare_document_position_bits() {
    let (_doc, dom) = page("<body><div id=a><span id=b></span></div><p id=c></p></body>");
    let (a, b, c) = (by_id(&dom, "a"), by_id(&dom, "b"), by_id(&dom, "c"));
    assert_eq!(dom.compare_document_position(a, a).unwrap(), 0);
    assert_eq!(dom.compare_document_position(a, b).unwrap(), 16 | 4);
    assert_eq!(dom.compare_document_position(b, a).unwrap(), 8 | 2);
    assert_eq!(dom.compare_document_position(b, c).unwrap(), 4);
    assert_eq!(dom.compare_document_position(c, b).unwrap(), 2);
    let detached = dom.create_element(Ns::Html, "div").unwrap();
    let bits = dom.compare_document_position(a, detached).unwrap();
    assert_eq!(bits & (1 | 32), 1 | 32);
    let back = dom.compare_document_position(detached, a).unwrap();
    assert_eq!((bits & 6) ^ (back & 6), 6, "consistent order");
}

#[test]
fn attributes() {
    let (_doc, dom) = page(
        "<body><div id=a data-x='1' TITLE=t></div>\
         <svg id=s viewBox='0 0 10 10'><a id=l xlink:href='#x'></a></svg></body>",
    );
    let a = by_id(&dom, "a");
    assert_eq!(dom.get_attribute(a, "title").unwrap().as_deref(), Some("t"));
    assert_eq!(dom.get_attribute(a, "TITLE").unwrap().as_deref(), Some("t"));
    assert_eq!(dom.get_attribute(a, "nope").unwrap(), None);
    assert!(dom.has_attribute(a, "data-x").unwrap());
    dom.set_attribute(a, "Data-Y", "2").unwrap();
    assert_eq!(dom.get_attribute(a, "data-y").unwrap().as_deref(), Some("2"));
    dom.set_attribute(a, "data-x", "3").unwrap();
    assert_eq!(dom.attributes(a).unwrap(), vec!["id", "a", "data-x", "3", "title", "t", "data-y", "2"]);
    dom.remove_attribute(a, "DATA-X").unwrap();
    assert!(!dom.has_attribute(a, "data-x").unwrap());
    dom.remove_attribute(a, "never").unwrap();

    let s = by_id(&dom, "s");
    assert_eq!(dom.namespace(s).unwrap(), Ns::Svg);
    assert_eq!(dom.get_attribute(s, "viewBox").unwrap().as_deref(), Some("0 0 10 10"));
    assert_eq!(dom.get_attribute(s, "viewbox").unwrap(), None);
    let l = by_id(&dom, "l");
    assert_eq!(dom.get_attribute(l, "xlink:href").unwrap().as_deref(), Some("#x"));
    dom.set_attribute(l, "xlink:href", "#y").unwrap();
    assert_eq!(dom.attributes(l).unwrap(), vec!["id", "l", "xlink:href", "#y"]);
    let gradient = dom.create_element(Ns::Svg, "linearGradient").unwrap();
    assert_eq!(dom.local_name(gradient).unwrap(), "linearGradient");

    dom.set_attribute(a, "id", "renamed").unwrap();
    assert_eq!(dom.get_element_by_id("renamed"), a);
    assert_eq!(dom.get_element_by_id("a"), NONE);
    dom.set_attribute(a, "style", "width: 40px; height: 10px").unwrap();
    assert_eq!(dom.rect(a).unwrap()[2], 40.0);
    let text = dom.create_text("t").unwrap();
    assert_eq!(error_name(dom.get_attribute(text, "x")), "InvalidNodeTypeError");
}

#[test]
fn character_data_and_text_content() {
    let (_doc, dom) = page("<body><div id=a>x<b>y</b></div></body>");
    let a = by_id(&dom, "a");
    let x = dom.first_child(a).unwrap();
    dom.set_data(x, "changed").unwrap();
    assert_eq!(dom.text_content(a).unwrap(), "changedy");
    let c = dom.create_comment("one").unwrap();
    dom.set_data(c, "two").unwrap();
    assert_eq!(dom.data(c).unwrap(), "two");
    assert_eq!(dom.text_content(c).unwrap(), "two");
    dom.set_text_content(a, "plain").unwrap();
    assert_eq!(dom.child_count(a).unwrap(), 1);
    assert_eq!(dom.text_content(a).unwrap(), "plain");
    assert!(dom.node_type(x).is_err(), "the old unpinned children are freed");
    dom.set_text_content(a, "").unwrap();
    assert_eq!(dom.child_count(a).unwrap(), 0);
    dom.set_text_content(c, "three").unwrap();
    assert_eq!(dom.data(c).unwrap(), "three");
}

#[test]
fn serialization() {
    let (_doc, dom) = page(
        "<body><div id=a title='a\"b&amp;c&lt;'>x &lt; y &amp; z &gt; \u{a0}<br><img src=q><style>a > b {}</style>\
         <!--c--><svg viewBox='0 0 1 1'><linearGradient></linearGradient></svg></div>\
         <template id=t><p>in</p></template></body>",
    );
    let a = by_id(&dom, "a");
    assert_eq!(
        dom.inner_html(a).unwrap(),
        "x &lt; y &amp; z &gt; &nbsp;<br><img src=\"q\"><style>a > b {}</style><!--c-->\
         <svg viewBox=\"0 0 1 1\"><linearGradient></linearGradient></svg>"
    );
    assert!(dom.outer_html(a).unwrap().starts_with("<div id=\"a\" title=\"a&quot;b&amp;c&lt;\">x &lt;"));
    let t = by_id(&dom, "t");
    assert_eq!(dom.child_count(t).unwrap(), 0, "template children go into its content");
    assert_eq!(dom.inner_html(t).unwrap(), "<p>in</p>");
    assert_eq!(dom.outer_html(t).unwrap(), "<template id=\"t\"><p>in</p></template>");
    let text = dom.create_text("<&>").unwrap();
    assert_eq!(dom.outer_html(text).unwrap(), "&lt;&amp;&gt;");
    let (_doc2, dom2) = page("<!DOCTYPE html><html><head></head><body></body></html>");
    let document = dom2.document();
    assert_eq!(dom2.outer_html(document).unwrap(), "<!DOCTYPE html><html><head></head><body></body></html>");
}

#[test]
fn fragment_parsing() {
    let (_doc, dom) = page("<body><div id=a></div><table><tbody id=tb></tbody></table></body>");
    let a = by_id(&dom, "a");
    let fragment = dom.parse_fragment(a, "<b id=x>bold</b> tail<img src='nowhere.png'>").unwrap();
    assert_eq!(dom.node_type(fragment).unwrap(), NodeType::DocumentFragment);
    assert!(!dom.is_connected(fragment).unwrap());
    let kids = dom.child_nodes(fragment).unwrap();
    assert_eq!(kids.len(), 3);
    assert_eq!(dom.local_name(kids[0]).unwrap(), "b");
    assert_eq!(dom.get_element_by_id("x"), NONE, "not in the document yet");
    assert_eq!(dom.query_selector(fragment, "#x").unwrap(), kids[0]);
    dom.replace_children(a, &[fragment]).unwrap();
    assert_eq!(dom.get_element_by_id("x"), kids[0]);
    assert_eq!(dom.inner_html(a).unwrap(), "<b id=\"x\">bold</b> tail<img src=\"nowhere.png\">");

    let tb = by_id(&dom, "tb");
    let rows = dom.parse_fragment(tb, "<tr><td>1</td></tr>").unwrap();
    let tr = dom.first_child(rows).unwrap();
    assert_eq!(dom.local_name(tr).unwrap(), "tr");
    assert_eq!(dom.local_name(dom.first_child(tr).unwrap()).unwrap(), "td");
    let style = dom.create_element(Ns::Html, "style").unwrap();
    let css = dom.parse_fragment(style, "a < b").unwrap();
    assert_eq!(dom.data(dom.first_child(css).unwrap()).unwrap(), "a < b");
    let in_doc = dom.parse_fragment(dom.document(), "<p>p</p>").unwrap();
    assert_eq!(dom.local_name(dom.first_child(in_doc).unwrap()).unwrap(), "p");
}

#[test]
fn templates_and_clone() {
    let (_doc, dom) = page("<body><template id=t><p class=k>in</p></template><input id=i value=v></body>");
    let t = by_id(&dom, "t");
    let content = dom.template_content(t).unwrap();
    assert_eq!(dom.template_content(t).unwrap(), content);
    assert_eq!(dom.node_type(content).unwrap(), NodeType::DocumentFragment);
    assert_eq!(dom.parent(content).unwrap(), NONE);
    assert_eq!(dom.inner_html(content).unwrap(), "<p class=\"k\">in</p>");
    let fresh = dom.create_element(Ns::Html, "template").unwrap();
    assert_eq!(dom.child_count(dom.template_content(fresh).unwrap()).unwrap(), 0);

    let shallow = dom.clone(t, false).unwrap();
    assert_eq!(dom.child_count(dom.template_content(shallow).unwrap()).unwrap(), 0);
    let deep = dom.clone(t, true).unwrap();
    assert!(!dom.is_connected(deep).unwrap());
    assert_eq!(dom.get_attribute(deep, "id").unwrap().as_deref(), Some("t"));
    let copy = dom.template_content(deep).unwrap();
    assert_ne!(copy, content);
    assert_eq!(dom.inner_html(copy).unwrap(), "<p class=\"k\">in</p>");

    let p = dom.first_child(content).unwrap();
    let p2 = dom.clone(p, true).unwrap();
    assert_eq!(dom.class_name(p2).unwrap(), "k");
    assert_eq!(dom.text_content(p2).unwrap(), "in");
    let i = by_id(&dom, "i");
    dom.set_value(i, "typed").unwrap();
    let i2 = dom.clone(i, false).unwrap();
    assert_eq!(dom.value(i2).unwrap(), "typed");
    assert_eq!(error_name(dom.clone(dom.document(), true)), "NotSupportedError");
}

#[test]
fn lifetime() {
    let (_doc, dom) = page("<body><div id=list><p><b>1</b></p><p>2</p></div></body>");
    let list = by_id(&dom, "list");
    let ps = dom.children(list).unwrap();
    let b = dom.first_child(ps[0]).unwrap();
    let live = || dom.stats().live_ids;

    dom.pin(list).unwrap();
    dom.unpin(list).unwrap();
    assert_eq!(dom.local_name(list).unwrap(), "div");

    let before = live();
    dom.remove(ps[1]).unwrap();
    assert_eq!(error_name(dom.node_type(ps[1])), "NotFoundError");
    assert!(live() < before);

    dom.pin(b).unwrap();
    dom.remove(ps[0]).unwrap();
    assert_eq!(dom.local_name(ps[0]).unwrap(), "p", "kept: a node in its tree is pinned");
    assert_eq!(dom.pinned_in(ps[0]).unwrap(), vec![b]);
    assert_eq!(dom.pinned_in(list).unwrap(), Vec::<u32>::new());
    dom.unpin(b).unwrap();
    assert!(dom.node_type(b).is_ok(), "freed at commit, not at unpin");
    dom.commit();
    assert!(dom.node_type(b).is_err());
    assert!(dom.node_type(ps[0]).is_err());

    let lost = dom.create_element(Ns::Html, "div").unwrap();
    let kept = dom.create_element(Ns::Html, "div").unwrap();
    let used = dom.create_text("used").unwrap();
    dom.pin(kept).unwrap();
    dom.insert_before(list, used, NONE).unwrap();
    dom.commit();
    assert!(dom.node_type(lost).is_err());
    assert!(dom.node_type(kept).is_ok());
    assert!(dom.node_type(used).is_ok());

    let template = dom.create_element(Ns::Html, "template").unwrap();
    let content = dom.template_content(template).unwrap();
    let inner = dom.create_element(Ns::Html, "i").unwrap();
    dom.insert_before(content, inner, NONE).unwrap();
    dom.pin(content).unwrap();
    dom.commit();
    assert!(dom.node_type(template).is_ok());
    assert!(dom.node_type(inner).is_ok());
    dom.unpin(content).unwrap();
    dom.commit();
    assert!(dom.node_type(template).is_err());
    assert!(dom.node_type(inner).is_err());

    let next = dom.create_element(Ns::Html, "div").unwrap();
    assert!(next > lost && next > inner);
    dom.pin(kept).unwrap();
    dom.parse_document("<body><p id=n>new</p></body>").unwrap();
    assert!(dom.node_type(list).is_err());
    assert!(dom.node_type(kept).is_ok());
    assert_eq!(dom.text_content(by_id(&dom, "n")).unwrap(), "new");
}

#[test]
fn pins_are_flags() {
    let (_doc, dom) = page("<body><div id=list><p><b>1</b></p></div></body>");
    let p = dom.first_child(by_id(&dom, "list")).unwrap();
    let b = dom.first_child(p).unwrap();
    dom.pin(b).unwrap();
    dom.remove(p).unwrap();
    dom.pin(b).unwrap();
    dom.commit();
    assert_eq!(dom.local_name(b).unwrap(), "b", "pinned: its detached tree lives");
    dom.unpin(b).unwrap();
    dom.commit();
    assert_eq!(error_name(dom.node_type(b)), "NotFoundError", "no wrapper left: the detached tree is freed");
    assert_eq!(error_name(dom.node_type(p)), "NotFoundError");
}

#[test]
fn describe_is_type_namespace_connectedness_name_and_tree_root() {
    let (_doc, dom) = page("<!doctype html><html><body><p id=p>x</p><svg id=s><linearGradient/></svg><template id=t><b>in</b></template></body></html>");
    let document = dom.document();
    let p = by_id(&dom, "p");
    assert_eq!(dom.describe(p).unwrap(), (NodeType::Element, Ns::Html, true, "p".to_owned(), document));
    let gradient = dom.first_child(by_id(&dom, "s")).unwrap();
    assert_eq!(dom.describe(gradient).unwrap(), (NodeType::Element, Ns::Svg, true, "linearGradient".to_owned(), document));
    let text = dom.first_child(p).unwrap();
    assert_eq!(dom.describe(text).unwrap(), (NodeType::Text, Ns::Html, true, String::new(), document));
    let fragment = dom.create_fragment().unwrap();
    assert_eq!(dom.describe(fragment).unwrap(), (NodeType::DocumentFragment, Ns::Html, false, String::new(), fragment));
    let content = dom.template_content(by_id(&dom, "t")).unwrap();
    let b = dom.first_child(content).unwrap();
    assert_eq!(dom.describe(b).unwrap(), (NodeType::Element, Ns::Html, false, "b".to_owned(), document), "template contents share the template's tree");
    dom.commit();
    assert!(dom.node_type(fragment).is_ok());
}

#[test]
fn replacing_children_reports_the_pinned_nodes_it_detached() {
    let (_doc, dom) = page("<!doctype html><html><body><div id=d><p id=p><b id=b>x</b></p><i id=i>y</i></div></body></html>");
    let (d, p, b, i) = (by_id(&dom, "d"), by_id(&dom, "p"), by_id(&dom, "b"), by_id(&dom, "i"));
    for id in [p, b, i] {
        dom.pin(id).unwrap();
    }
    assert_eq!(dom.replace_children(d, &[i]).unwrap(), vec![p, b], "i stays, p and its b leave");
    assert_eq!(dom.set_text_content(p, "z").unwrap(), vec![b]);
    assert_eq!(dom.set_text_content(d, "").unwrap(), vec![i]);
    let text = dom.first_child(p).unwrap();
    assert_eq!(dom.set_text_content(text, "w").unwrap(), Vec::<u32>::new());
}

#[test]
fn tree_roots_follow_moves_and_cross_template_contents() {
    let (_doc, dom) = page("<!doctype html><html><body><div id=d><span id=s>x</span></div></body></html>");
    let document = dom.document();
    let (d, s) = (by_id(&dom, "d"), by_id(&dom, "s"));
    let text = dom.first_child(s).unwrap();
    assert_eq!(dom.tree_roots(&[d, s, text]).unwrap(), vec![document, document, document]);
    dom.pin(s).unwrap();
    dom.remove(s).unwrap();
    assert_eq!(dom.tree_roots(&[d, s, text]).unwrap(), vec![document, s, s]);
    let holder = dom.create_element(Ns::Html, "section").unwrap();
    let template = dom.create_element(Ns::Html, "template").unwrap();
    dom.insert_before(holder, template, NONE).unwrap();
    let content = dom.template_content(template).unwrap();
    dom.insert_before(content, s, NONE).unwrap();
    assert_eq!(dom.tree_roots(&[s, text, content, template]).unwrap(), vec![holder, holder, holder, holder]);
    let lost = dom.create_element(Ns::Html, "p").unwrap();
    dom.commit();
    assert_eq!(dom.tree_roots(&[lost, holder]).unwrap(), vec![NONE, holder], "a freed node has no root");
}

#[test]
fn parse_inert_is_a_whole_detached_page() {
    let (_doc, dom) = page("<!doctype html><html><body></body></html>");
    let root = dom
        .parse_inert("<!doctype html><html lang=fr><head><title>T</title></head><body><p>a</p><!-- </body> --><p>b</p></body></html>", "about:blank")
        .unwrap();
    assert_eq!(dom.node_type(root).unwrap(), NodeType::Document);
    assert!(!dom.is_connected(root).unwrap());
    let kids = dom.child_nodes(root).unwrap();
    assert_eq!(kids.len(), 2);
    assert_eq!(dom.node_type(kids[0]).unwrap(), NodeType::DocumentType);
    let html = kids[1];
    assert_eq!(dom.get_attribute(html, "lang").unwrap().as_deref(), Some("fr"));
    let parts = dom.children(html).unwrap();
    assert_eq!(dom.inner_html(parts[0]).unwrap(), "<title>T</title>");
    assert_eq!(dom.inner_html(parts[1]).unwrap(), "<p>a</p><!-- </body> --><p>b</p>");
    assert_eq!(dom.query_selector_all(dom.document(), "p").unwrap().len(), 0);
}

#[test]
fn named_sections_are_regions_and_outputs_are_status() {
    let (_doc, dom) = page("<body><section aria-label='Notes'><p>a</p></section><section><p>b</p></section><output>28</output></body>");
    let tree = dom.semantics(NONE, 100, true, false).unwrap();
    assert!(tree.contains("\"role\":\"region\",\"name\":\"Notes\""), "{tree}");
    assert_eq!(tree.matches("\"region\"").count(), 1, "{tree}");
    assert!(tree.contains("\"role\":\"status\""), "{tree}");
}
