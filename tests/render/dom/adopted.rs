use acde::render::{NONE, Ns};

use super::{by_id, error_name, page};

const RED: &str = "rgb(255, 0, 0)";
const GREEN: &str = "rgb(0, 128, 0)";
const BLUE: &str = "rgb(0, 0, 255)";

#[test]
fn adopted_sheets_cascade_after_the_documents_own_sheets_in_their_order() {
    let (_doc, dom) = page("<head><style>#t { color: rgb(255, 0, 0) }</style></head><body><p id=t>x</p></body>");
    let (document, t) = (dom.document(), by_id(&dom, "t"));
    let color = || dom.computed_style(t, "", "color").unwrap();
    dom.constructed_sheet(1, "#t { color: rgb(0, 128, 0) }", "", false, None).unwrap();
    dom.constructed_sheet(2, "#t { color: rgb(0, 0, 255) }", "", false, None).unwrap();
    assert_eq!(color(), RED, "a sheet no tree adopts applies nowhere");

    dom.adopt_sheets(document, &[1]).unwrap();
    assert_eq!(color(), GREEN, "after the <style> of the same specificity");
    dom.adopt_sheets(document, &[1, 2]).unwrap();
    assert_eq!(color(), BLUE);
    dom.adopt_sheets(document, &[2, 1]).unwrap();
    assert_eq!(color(), GREEN, "reordered");
    dom.adopt_sheets(document, &[2, 1, 2]).unwrap();
    assert_eq!(color(), BLUE, "a sheet adopted twice counts at each place");
    assert_eq!(dom.adopted_sheets(document).unwrap(), [2, 1, 2]);

    let head = dom.query_selector(document, "head").unwrap();
    let style = dom.create_element(Ns::Html, "style").unwrap();
    let css = dom.create_text("#t { color: rgb(1, 2, 3) }").unwrap();
    dom.insert_before(style, css, NONE).unwrap();
    dom.insert_before(head, style, NONE).unwrap();
    assert_eq!(color(), BLUE, "a <style> added later still comes before the adopted sheets");
    dom.adopt_sheets(document, &[]).unwrap();
    assert_eq!(color(), "rgb(1, 2, 3)");
    assert!(dom.adopted_sheets(document).unwrap().is_empty());
}

#[test]
fn changing_an_adopted_sheet_restyles_every_tree_that_adopts_it() {
    let (_doc, dom) = page("<body><p id=t>x</p></body>");
    let (document, t) = (dom.document(), by_id(&dom, "t"));
    let color = || dom.computed_style(t, "", "color").unwrap();
    dom.constructed_sheet(7, "#t { color: rgb(255, 0, 0) }", "", false, None).unwrap();
    dom.adopt_sheets(document, &[7]).unwrap();
    assert_eq!(color(), RED);
    dom.constructed_sheet(7, "#t { color: rgb(0, 128, 0) }", "", false, None).unwrap();
    assert_eq!(color(), GREEN, "new rules");
    dom.constructed_sheet(7, "#t { color: rgb(0, 128, 0) }", "", true, None).unwrap();
    assert_eq!(color(), "rgb(0, 0, 0)", "disabled");
    dom.constructed_sheet(7, "#t { color: rgb(0, 128, 0) }", "print", false, None).unwrap();
    assert_eq!(color(), "rgb(0, 0, 0)", "its media list does not match");
    dom.constructed_sheet(7, "#t { background-image: url(dot.png) }", "", false, Some("http://acde.local/css/")).unwrap();
    assert_eq!(dom.computed_style(t, "", "background-image").unwrap(), "url(\"http://acde.local/css/dot.png\")", "URLs resolve against its base URL");
    dom.drop_constructed_sheet(7).unwrap();
    assert!(dom.adopted_sheets(document).unwrap().is_empty(), "a dropped sheet leaves every list");
    assert_eq!(dom.computed_style(t, "", "background-image").unwrap(), "none");
    dom.adopt_sheets(document, &[7]).unwrap();
    assert!(dom.adopted_sheets(document).unwrap().is_empty(), "a key never given is left out");
}

#[test]
fn a_shadow_root_adopts_sheets_for_its_own_tree() {
    let (_doc, dom) = page(
        "<head><style>i { color: rgb(255, 0, 0) } #h { width: 10px }</style></head>\
         <body style='margin:0'><x-host id=h style='display: block'><i id=s>y</i></x-host><i id=out>z</i></body>",
    );
    let (document, host, inner, out) = (dom.document(), by_id(&dom, "h"), by_id(&dom, "s"), by_id(&dom, "out"));
    dom.set_shadow_child(inner, true).unwrap();
    assert_eq!(dom.computed_style(inner, "", "color").unwrap(), "rgb(0, 0, 0)", "the document's rules stay out of the shadow tree");
    dom.constructed_sheet(1, "i { color: rgb(0, 0, 255) } :host { width: 30px; height: 5px }", "", false, None).unwrap();
    dom.constructed_sheet(2, "i { color: rgb(0, 128, 0) }", "", false, None).unwrap();
    dom.adopt_sheets(host, &[1]).unwrap();
    assert_eq!(dom.computed_style(inner, "", "color").unwrap(), BLUE);
    assert_eq!(dom.computed_style(out, "", "color").unwrap(), RED, "nor do the shadow tree's reach the document");
    assert_eq!(dom.rect(host).unwrap()[2..], [10.0, 5.0], ":host applies, and the document's rule beats it");
    dom.adopt_sheets(document, &[2]).unwrap();
    assert_eq!(dom.computed_style(inner, "", "color").unwrap(), BLUE, "the document's adopted sheets stay out of it too");
    assert_eq!(dom.computed_style(out, "", "color").unwrap(), GREEN);
    dom.adopt_sheets(host, &[1, 2]).unwrap();
    assert_eq!(dom.computed_style(inner, "", "color").unwrap(), GREEN, "one sheet adopted by two trees");
    dom.constructed_sheet(2, "i { color: rgb(1, 2, 3) }", "", false, None).unwrap();
    assert_eq!(dom.computed_style(inner, "", "color").unwrap(), "rgb(1, 2, 3)");
    assert_eq!(dom.computed_style(out, "", "color").unwrap(), "rgb(1, 2, 3)");
    assert_eq!(error_name(dom.adopt_sheets(dom.create_text("t").unwrap(), &[1])), "NotSupportedError");
}
