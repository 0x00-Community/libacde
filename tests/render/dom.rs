use acde::render::{Document, Dom, NONE, Options};

mod adopted;
mod layout;
mod semantics;
mod style;
mod stylesheet_swap;
mod tree;
mod undisplayed_style;
mod xml;

const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAADCAYAAAC56t6BAAAAEUlEQVR4nGP4z8DwH4QZMBgAoXkL9U3EmgcAAAAASUVORK5CYII=";

fn page(html: &str) -> (Document, Dom) {
    crate::common::vello();
    let doc = Document::new(800, 600, 1.0, &Options::default()).unwrap();
    let dom = doc.dom();
    dom.parse_document(html).unwrap();
    (doc, dom)
}

fn by_id(dom: &Dom, id: &str) -> u32 {
    let found = dom.get_element_by_id(id);
    assert_ne!(found, NONE, "#{id}");
    found
}

fn error_name<T: std::fmt::Debug>(result: acde::render::Result<T>) -> String {
    let e = result.unwrap_err().0;
    e.split(':').next().unwrap().to_owned()
}
