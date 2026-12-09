use acde::render::{Document, Dom, NONE, NodeType, Ns, Options};

fn page() -> (Document, Dom) {
    let doc = Document::new(800, 600, 1.0, &Options::default()).unwrap();
    let dom = doc.dom();
    dom.parse_document("<!doctype html><html><body></body></html>").unwrap();
    (doc, dom)
}

fn root(dom: &Dom, doc: u32) -> u32 {
    *dom.children(doc).unwrap().first().expect("a document element")
}

fn error_of(dom: &Dom, text: &str) -> String {
    let doc = dom.parse_xml(text, "application/xml", "http://acde.local/").unwrap();
    let r = root(dom, doc);
    assert_eq!(dom.local_name(r).unwrap(), "parsererror", "{text} should not parse");
    assert_eq!(dom.namespace_uri(r).unwrap(), "http://www.mozilla.org/newlayout/xml/parsererror.xml");
    dom.text_content(r).unwrap()
}

#[test]
fn namespaces_prefixes_and_attributes() {
    let (_d, dom) = page();
    let doc = dom
        .parse_xml(
            r##"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/" version="3.0" xml:lang="zh">
  <metadata><dc:title id="t">书名</dc:title><meta refines="#t" property="title-type">main</meta></metadata>
</package>"##,
            "application/xml",
            "http://acde.local/",
        )
        .unwrap();
    assert_eq!(dom.node_type(doc).unwrap(), NodeType::Document);
    assert_eq!(dom.document_info(doc).unwrap(), ["document", "application/xml", "http://acde.local/"]);
    let package = root(&dom, doc);
    assert_eq!(dom.namespace(package).unwrap(), Ns::Other);
    assert_eq!(dom.namespace_uri(package).unwrap(), "http://www.idpf.org/2007/opf");
    assert_eq!(dom.prefix(package).unwrap(), "");
    assert_eq!(dom.get_attribute_ns(package, "http://www.w3.org/XML/1998/namespace", "lang").unwrap().as_deref(), Some("zh"));
    assert_eq!(dom.get_attribute(package, "xml:lang").unwrap().as_deref(), Some("zh"));
    let titles = dom.get_elements_by_tag_name_ns(doc, "http://purl.org/dc/elements/1.1/", "title").unwrap();
    assert_eq!(titles.len(), 1);
    assert_eq!(dom.prefix(titles[0]).unwrap(), "dc");
    assert_eq!(dom.text_content(titles[0]).unwrap(), "书名");
    assert_eq!(dom.get_elements_by_tag_name(doc, "dc:title").unwrap(), titles);
    assert_eq!(dom.owner_document(titles[0]).unwrap(), doc);
    let attrs = dom.attributes_ns(package).unwrap();
    assert!(attrs.chunks(4).any(|a| a == ["http://www.w3.org/2000/xmlns/", "xmlns", "dc", "http://purl.org/dc/elements/1.1/"]));
    assert!(attrs.chunks(4).any(|a| a == ["http://www.w3.org/2000/xmlns/", "", "xmlns", "http://www.idpf.org/2007/opf"]));
}

#[test]
fn xhtml_elements_are_html_elements() {
    let (_d, dom) = page();
    let doc = dom
        .parse_xml(
            r#"<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.1//EN" "http://www.w3.org/TR/xhtml11/DTD/xhtml11.dtd">
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title>T</title></head>
<body><p epub:type="footnote" CLASS="a">x&nbsp;&#x4e2d;&amp;<![CDATA[<raw>]]><?pi data?></p></body></html>"#,
            "application/xhtml+xml",
            "http://acde.local/",
        )
        .unwrap();
    let kids = dom.child_nodes(doc).unwrap();
    assert_eq!(dom.node_type(kids[0]).unwrap(), NodeType::DocumentType);
    assert_eq!(dom.document_type(kids[0]).unwrap().1, "-//W3C//DTD XHTML 1.1//EN");
    let p = dom.get_elements_by_tag_name(doc, "p").unwrap()[0];
    assert_eq!(dom.namespace(p).unwrap(), Ns::Html);
    assert_eq!(dom.get_attribute_ns(p, "http://www.idpf.org/2007/ops", "type").unwrap().as_deref(), Some("footnote"));
    assert_eq!(dom.get_attribute(p, "class").unwrap(), None, "attribute names keep their case in XML documents");
    assert_eq!(dom.get_attribute(p, "CLASS").unwrap().as_deref(), Some("a"));
    assert!(dom.get_elements_by_tag_name(doc, "P").unwrap().is_empty());
    let parts = dom.child_nodes(p).unwrap();
    let types: Vec<NodeType> = parts.iter().map(|&n| dom.node_type(n).unwrap()).collect();
    assert_eq!(types, [NodeType::Text, NodeType::CDataSection, NodeType::ProcessingInstruction]);
    assert_eq!(dom.data(parts[0]).unwrap(), "x\u{a0}中&");
    assert_eq!(dom.data(parts[1]).unwrap(), "<raw>");
    assert_eq!(dom.processing_instruction_target(parts[2]).unwrap(), "pi");
    assert_eq!(dom.data(parts[2]).unwrap(), "data");
    assert_eq!(
        dom.outer_html(p).unwrap(),
        concat!(
            r#"<p xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" epub:type="footnote" CLASS="a">"#,
            r#"x&#160;中&amp;<![CDATA[<raw>]]>"#,
            r#"<?pi data?></p>"#,
        )
        .replace("&#160;", "\u{a0}")
    );
}

#[test]
fn entities_from_the_internal_subset() {
    let (_d, dom) = page();
    let doc = dom
        .parse_xml(
            r#"<!DOCTYPE r [<!ENTITY who "World"><!ENTITY greet "Hello, &who;!"><!ENTITY b "<b>bold</b>">]><r a="&greet;">&greet; &b;</r>"#,
            "text/xml",
            "http://acde.local/",
        )
        .unwrap();
    let r = root(&dom, doc);
    assert_eq!(dom.get_attribute(r, "a").unwrap().as_deref(), Some("Hello, World!"));
    assert_eq!(dom.inner_html(r).unwrap(), "Hello, World! <b>bold</b>");
    assert!(error_of(&dom, r#"<!DOCTYPE r [<!ENTITY a "&b;"><!ENTITY b "&a;">]><r>&a;</r>"#).contains("refers to itself"));
    assert!(error_of(&dom, r#"<!DOCTYPE r [<!ENTITY b "<b>">]><r a="&b;"/>"#).contains("'<'"));
    let skipped = dom.parse_xml(r#"<!DOCTYPE r SYSTEM "r.dtd"><r>a&unknown;b</r>"#, "application/xml", "http://acde.local/").unwrap();
    assert_eq!(dom.text_content(root(&dom, skipped)).unwrap(), "ab", "undeclared entities are skipped when an external subset exists");
    assert!(error_of(&dom, "<r>&nbsp;</r>").contains("'nbsp' is not defined"));
}

#[test]
fn not_well_formed_is_a_parsererror() {
    let (_d, dom) = page();
    for bad in [
        "",
        "<a><b></a>",
        "<a></a><b/>",
        "<a x='1' x='2'/>",
        "<a xmlns:p='u' xmlns:q='u' p:x='1' q:x='2'/>",
        "<p:a/>",
        "<a>]]></a>",
        "<a><!-- -- --></a>",
        "text<a/>",
        "<a/>text",
        "<a b=c/>",
        "<a>&#0;</a>",
        "<a xmlns:p=''/>",
        "<?xml version='1.0'?><?xml version='1.0'?><a/>",
        "<a><?xml x?></a>",
        "<a:b:c/>",
        "<a>\u{1}</a>",
    ] {
        let message = error_of(&dom, bad);
        assert!(message.starts_with("XML Parsing Error: "), "{bad}: {message}");
        assert!(message.contains("Line Number 1"), "{bad}: {message}");
    }
    let doc = dom.parse_xml("<a>\n\n  <b>\n</a>", "application/xml", "http://acde.local/").unwrap();
    assert!(dom.text_content(root(&dom, doc)).unwrap().contains("Line Number 4, Column 1"));
}

#[test]
fn xml_documents_serialize_as_xml() {
    let (_d, dom) = page();
    let doc = dom.parse_xml("<r xmlns='urn:a'><e/><x:e xmlns:x='urn:b' x:at='1&#10;'/></r>", "application/xml", "http://acde.local/").unwrap();
    assert_eq!(dom.serialize_xml(doc).unwrap(), r#"<r xmlns="urn:a"><e/><x:e xmlns:x="urn:b" x:at="1&#xA;"/></r>"#);
    let r = root(&dom, doc);
    assert_eq!(dom.inner_html(r).unwrap(), r#"<e xmlns="urn:a"/><x:e xmlns:x="urn:b" x:at="1&#xA;"/>"#);
    let fragment = dom.parse_fragment(r, "<f>text<x:g xmlns:x='urn:c'/></f>").unwrap();
    let f = dom.children(fragment).unwrap()[0];
    assert_eq!(dom.namespace_uri(f).unwrap(), "urn:a", "fragments inherit the context's default namespace");
    assert_eq!(dom.owner_document(f).unwrap(), doc);
    assert_eq!(error_name(dom.parse_fragment(r, "<unclosed>")), "SyntaxError");
}

#[test]
fn inline_svg_parsed_from_html_serializes_with_its_default_namespace() {
    let (_d, dom) = page();
    dom.parse_document(concat!(
        r#"<!doctype html><html><body><svg id="c" width="5" xmlns="http://www.w3.org/2000/svg" "#,
        r#"xmlns:xlink="http://www.w3.org/1999/xlink"><defs><style>p{}</style></defs><g id="a"></g></svg></body></html>"#,
    ))
    .unwrap();
    let svg = dom.query_selector(dom.document(), "#c").unwrap();
    let area = dom.query_selector(dom.document(), "#a").unwrap();
    let g = dom.create_element_ns("http://www.w3.org/2000/svg", "", "g").unwrap();
    let path = dom.create_element_ns("http://www.w3.org/2000/svg", "", "path").unwrap();
    dom.set_attribute(path, "d", "M0 0").unwrap();
    dom.insert_before(g, path, NONE).unwrap();
    dom.insert_before(area, g, NONE).unwrap();
    let svg_ns = "http://www.w3.org/2000/svg";
    assert_eq!(dom.get_attribute(svg, "xmlns").unwrap().as_deref(), Some(svg_ns));
    assert!(dom.has_attribute(svg, "xmlns").unwrap());
    let attrs = dom.attributes_ns(svg).unwrap();
    let xmlns = attrs.chunks(4).find(|a| a[2] == "xmlns").unwrap();
    assert_eq!(xmlns, ["http://www.w3.org/2000/xmlns/", "", "xmlns", svg_ns]);
    let expected = concat!(
        r#"<svg id="c" width="5" xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">"#,
        r#"<defs><style>p{}</style></defs><g id="a"><g><path d="M0 0"/></g></g></svg>"#,
    );
    assert_eq!(dom.serialize_xml(svg).unwrap(), expected);
    let copy = dom.clone(svg, true).unwrap();
    assert_eq!(dom.serialize_xml(copy).unwrap(), expected);
    let html = dom.create_element(Ns::Html, "style").unwrap();
    dom.insert_before(copy, html, NONE).unwrap();
    assert!(dom.serialize_xml(copy).unwrap().ends_with(r#"</g></g><style xmlns="http://www.w3.org/1999/xhtml"></style></svg>"#));
}

#[test]
fn redundant_default_namespaces_drop_and_free_attribute_prefixes_stay() {
    let (_d, dom) = page();
    for (text, expected) in [
        ("<root><child xmlns=''/></root>", "<root><child/></root>"),
        ("<root xmlns=''><child xmlns=''/></root>", "<root><child/></root>"),
        ("<root xmlns='u1'><child xmlns='u1'/></root>", r#"<root xmlns="u1"><child/></root>"#),
        ("<root xmlns='urn:bar'><outer xmlns=''><inner>v</inner></outer></root>", r#"<root xmlns="urn:bar"><outer xmlns=""><inner>v</inner></outer></root>"#),
    ] {
        let doc = dom.parse_xml(text, "application/xml", "http://acde.local/").unwrap();
        assert_eq!(dom.serialize_xml(doc).unwrap(), expected, "{text}");
    }
    let doc = dom.parse_xml("<root/>", "application/xml", "http://acde.local/").unwrap();
    let r = root(&dom, doc);
    dom.set_attribute_ns(r, "http://www.w3.org/1999/xlink", "xl", "type", "v").unwrap();
    dom.set_attribute_ns(r, "urn:x", "", "plain", "p").unwrap();
    dom.set_attribute_ns(r, "urn:y", "xl", "taken", "t").unwrap();
    assert_eq!(
        dom.serialize_xml(r).unwrap(),
        r#"<root xmlns:xl="http://www.w3.org/1999/xlink" xl:type="v" xmlns:ns1="urn:x" ns1:plain="p" xmlns:ns2="urn:y" ns2:taken="t"/>"#
    );
}

fn names(dom: &Dom, id: u32) -> Vec<String> {
    let mut out = vec![format!("{} {}", dom.namespace_uri(id).unwrap(), dom.local_name(id).unwrap())];
    let attrs = dom.attributes_ns(id).unwrap();
    out.extend(attrs.chunks(4).filter(|a| a[0] != "http://www.w3.org/2000/xmlns/").map(|a| format!("{} {}={}", a[0], a[2], a[3])));
    let mut child = dom.first_child(id).unwrap();
    while child != NONE {
        if dom.node_type(child).unwrap() == NodeType::Element {
            out.extend(names(dom, child));
        }
        child = dom.next_sibling(child).unwrap();
    }
    out
}

type Mutation = fn(&Dom, u32);

#[test]
fn prefixes_in_scope_for_another_namespace_are_not_reused_so_namespaces_survive_a_reparse() {
    let (_d, dom) = page();
    let cases: [(&str, Mutation, &str); 4] = [
        (
            "<r xmlns:p='A'><p:c/></r>",
            |dom, r| dom.set_attribute_ns(dom.first_child(r).unwrap(), "B", "p", "a", "1").map(drop).unwrap(),
            r#"<r xmlns:p="A"><p:c xmlns:ns1="B" ns1:a="1"/></r>"#,
        ),
        (
            "<r xmlns:p='A'><c/></r>",
            |dom, r| {
                let c = dom.first_child(r).unwrap();
                dom.set_attribute_ns(c, "B", "p", "a", "1").unwrap();
                dom.set_attribute_ns(c, "A", "p", "b", "2").unwrap();
            },
            r#"<r xmlns:p="A"><c xmlns:ns1="B" ns1:a="1" p:b="2"/></r>"#,
        ),
        (
            "<r/>",
            |dom, r| {
                let e = dom.create_element_ns("A", "p", "e").unwrap();
                dom.insert_before(r, e, NONE).unwrap();
                dom.set_attribute_ns(e, "B", "p", "a", "1").unwrap();
            },
            r#"<r><p:e xmlns:p="A" xmlns:ns1="B" ns1:a="1"/></r>"#,
        ),
        (
            "<el1 xmlns:p='u1' xmlns:q='u1'><el2 xmlns:q='u2'/></el1>",
            |dom, r| dom.set_attribute_ns(dom.first_child(r).unwrap(), "u1", "", "name", "v").map(drop).unwrap(),
            r#"<el1 xmlns:p="u1" xmlns:q="u1"><el2 xmlns:q="u2" p:name="v"/></el1>"#,
        ),
    ];
    for (text, change, expected) in cases {
        let doc = dom.parse_xml(text, "application/xml", "http://acde.local/").unwrap();
        let r = root(&dom, doc);
        change(&dom, r);
        let markup = dom.serialize_xml(doc).unwrap();
        assert_eq!(markup, expected, "{text}");
        let again = dom.parse_xml(&markup, "application/xml", "http://acde.local/").unwrap();
        assert_eq!(names(&dom, root(&dom, again)), names(&dom, r), "{text}");
        assert_eq!(dom.serialize_xml(again).unwrap(), markup, "{text}");
    }
    let doc = dom.parse_xml("<r xmlns:p='u1'><c/></r>", "application/xml", "http://acde.local/").unwrap();
    let c = dom.first_child(root(&dom, doc)).unwrap();
    dom.set_attribute_ns(c, "u2", "p", "a", "1").unwrap();
    assert_eq!(dom.serialize_xml(doc).unwrap(), r#"<r xmlns:p="u1"><c xmlns:ns1="u2" ns1:a="1"/></r>"#);
}

#[test]
fn insertion_adopts_into_the_parents_document() {
    let (_d, dom) = page();
    let doc = dom.parse_xml("<r/>", "application/xml", "http://acde.local/").unwrap();
    let live = dom.document();
    let el = dom.create_element(Ns::Html, "div").unwrap();
    assert_eq!(dom.owner_document(el).unwrap(), live);
    dom.insert_before(root(&dom, doc), el, acde::render::NONE).unwrap();
    assert_eq!(dom.owner_document(el).unwrap(), doc);
    assert!(!dom.in_html_document(el).unwrap());
    let body = dom.get_elements_by_tag_name(live, "body").unwrap()[0];
    dom.insert_before(body, el, acde::render::NONE).unwrap();
    assert_eq!(dom.owner_document(el).unwrap(), live);
    assert!(dom.in_html_document(el).unwrap());
}

fn error_name<T: std::fmt::Debug>(result: acde::render::Result<T>) -> String {
    result.unwrap_err().0.split(':').next().unwrap().to_owned()
}

#[test]
fn selectors_match_in_xml_documents() {
    let (_d, dom) = page();
    let doc = dom.parse_xml("<Foo xmlns:x='urn:x'><bar>baz</bar><x:q/><aB><c/></aB></Foo>", "application/xml", "http://acde.local/").unwrap();
    let root = root(&dom, doc);
    assert_eq!(dom.query_selector(doc, "Foo").unwrap(), root);
    assert_eq!(dom.query_selector_all(doc, "bar").unwrap().len(), 1);
    assert_eq!(dom.query_selector_all(doc, "Foo bar").unwrap().len(), 1);
    assert_eq!(dom.query_selector_all(doc, "aB *").unwrap().len(), 1);
    assert_eq!(dom.query_selector_all(doc, "foo").unwrap().len(), 0, "type selectors are case-sensitive in XML documents");
    assert_eq!(dom.query_selector_all(doc, "q").unwrap().len(), 1);
    let copy = dom.clone(root, true).unwrap();
    assert_eq!(dom.query_selector_all(copy, "aB").unwrap().len(), 1, "clones stay in the XML document");
    let (_d2, page2) = (0, &dom);
    page2.parse_document("<body><svg><linearGradient id=g /></svg><DIV id=d></DIV></body>").unwrap();
    assert_eq!(page2.query_selector_all(page2.document(), "linearGradient").unwrap().len(), 1, "SVG names keep their case in HTML documents");
    assert_eq!(page2.query_selector_all(page2.document(), "lineargradient").unwrap().len(), 0);
    assert_eq!(page2.query_selector_all(page2.document(), "div").unwrap().len(), 1);
    assert_eq!(page2.query_selector_all(page2.document(), "DIV").unwrap().len(), 1, "HTML names are case-insensitive in HTML documents");
}

const GREEN_SQUARE: &str = r#"<!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.0 Strict//EN" "http://www.w3.org/TR/xhtml1/DTD/xhtml1-strict.dtd">
<html xmlns="http://www.w3.org/1999/xhtml">
 <head>
  <title>CSS Reftest Reference</title>
  <style type="text/css"><![CDATA[
  div
  {
  background-color: green;
  height: 100px;
  width: 100px;
  }
  ]]></style>
 </head>
 <body>
  <p>Test passes if there is a filled green square and <strong>no red</strong>.</p>
  <div></div>
 </body>
</html>"#;

#[test]
fn xhtml_page_is_an_xml_document_and_its_cdata_stylesheet_applies() {
    let (_d, dom) = page();
    let page = dom.document();
    dom.parse_xml_document(GREEN_SQUARE, "application/xhtml+xml").unwrap();
    assert_eq!(dom.document_info(page).unwrap(), ["document", "application/xhtml+xml", ""]);
    let div = dom.query_selector(page, "div").unwrap();
    assert_eq!(dom.namespace(div).unwrap(), Ns::Html);
    assert_eq!(dom.computed_style(div, "", "background-color").unwrap(), "rgb(0, 128, 0)");
    assert_eq!(dom.computed_style(div, "", "width").unwrap(), "100px");
    assert_eq!(dom.rect(div).unwrap()[3], 100.0);
    assert!(!dom.in_html_document(div).unwrap());
    assert_eq!(dom.query_selector_all(page, "DIV").unwrap().len(), 0, "type selectors are case-sensitive in an XML page");
    let made = dom.create_element(Ns::Html, "span").unwrap();
    assert!(!dom.in_html_document(made).unwrap(), "elements created later belong to the XML page");
    assert!(!dom.in_html_document(dom.clone(div, false).unwrap()).unwrap());

    dom.parse_document(GREEN_SQUARE).unwrap();
    assert_eq!(dom.document_info(page).unwrap(), ["html", "text/html", ""]);
    let div = dom.query_selector(page, "div").unwrap();
    assert!(dom.in_html_document(div).unwrap());
    assert_eq!(dom.computed_style(div, "", "background-color").unwrap(), "rgba(0, 0, 0, 0)", "as HTML the CDATA markers are style text");
}

#[test]
fn malformed_xhtml_page_shows_a_parser_error() {
    let (_d, dom) = page();
    let page = dom.document();
    dom.parse_xml_document("<html xmlns='http://www.w3.org/1999/xhtml'><body><p></body></html>", "application/xhtml+xml").unwrap();
    let kids = dom.children(page).unwrap();
    assert_eq!(kids.len(), 1);
    assert_eq!(dom.local_name(kids[0]).unwrap(), "parsererror");
}
