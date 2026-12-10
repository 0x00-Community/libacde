use crate::host::binding::{Error, Floats, Id, Ids, Value};
use crate::render::Dom;

pub(crate) fn pinned(dom: &Dom, id: u32) -> Result<Id, crate::render::Error> {
    dom.pin(id)?;
    Ok(Id(id))
}

pub(crate) fn dropped(ids: Vec<u32>) -> Option<Ids> {
    (!ids.is_empty()).then_some(Ids(ids))
}

pub(crate) fn canvas_limits_floats() -> Floats {
    let (side, area) = crate::render::canvas_limits();
    Floats(vec![f64::from(side), area as f64])
}

pub(crate) fn quads(list: Vec<[f64; 4]>) -> Floats {
    Floats(list.into_iter().flatten().collect())
}

pub(crate) fn ns(code: f64) -> crate::render::Ns {
    match code as i32 {
        1 => crate::render::Ns::Svg,
        2 => crate::render::Ns::MathMl,
        _ => crate::render::Ns::Html,
    }
}

macro_rules! dom_table {
    ($($name:literal => fn $f:ident($args:ident, $dom:ident) $body:block)*) => {
        crate::host::binding::natives! { pub(crate) DOM:
            $(
                $name => fn $f($args) {
                    #[allow(clippy::redundant_closure_call)]
                    super::with_document(|$dom| -> Result<Value, Error> {
                        let result: Result<_, crate::render::Error> = (|| $body)();
                        result.map(Into::into).map_err(Into::into)
                    })
                }
            )*
        }
    };
}

dom_table! {
    "document" => fn document(args, dom) { Ok(Id(dom.document())) }
    "parseDocument" => fn parse_document(args, dom) { let html = args.string(0); dom.parse_document(&html) }
    "setDocumentUrl" => fn set_document_url(args, dom) { let url = args.string(0); dom.set_document_url(&url) }
    "setBaseUrl" => fn set_base_url(args, dom) { let url = args.string(0); dom.set_base_url(&url) }
    "setResources" => fn set_resources(args, dom) {
        let resources = super::resources_of(args.json(0));
        super::adopt_resources(resources.clone());
        dom.set_resources(resources)
    }
    "setEnvironment" => fn set_environment(args, dom) {
        let name = args.string(0); let value = args.is_string(1).then(|| args.string(1));
        dom.set_environment(&name, value.as_deref())
    }
    "parseXmlDocument" => fn parse_xml_document(args, dom) {
        let text = args.string(0); let content_type = args.string(1);
        dom.parse_xml_document(&text, &content_type)
    }
    "viewport" => fn viewport(args, dom) { Ok(dom.viewport()) }
    "wantAnimationEvents" => fn want_animation_events(args, dom) { dom.want_animation_events() }
    "nodeType" => fn node_type(args, dom) { let id = args.id(0); dom.node_type(id).map(|t| t as u8 as u32) }
    "parent" => fn parent(args, dom) { let id = args.id(0); dom.parent(id).map(Id) }
    "ancestors" => fn ancestors(args, dom) { let id = args.id(0); dom.ancestors(id).map(Ids) }
    "describe" => fn describe(args, dom) { let id = args.id(0); dom.describe(id) }
    "firstChild" => fn first_child(args, dom) { let id = args.id(0); dom.first_child(id).map(Id) }
    "lastChild" => fn last_child(args, dom) { let id = args.id(0); dom.last_child(id).map(Id) }
    "nextSibling" => fn next_sibling(args, dom) { let id = args.id(0); dom.next_sibling(id).map(Id) }
    "previousSibling" => fn previous_sibling(args, dom) { let id = args.id(0); dom.previous_sibling(id).map(Id) }
    "childNodes" => fn child_nodes(args, dom) { let id = args.id(0); dom.child_nodes(id).map(Ids) }
    "children" => fn children(args, dom) { let id = args.id(0); dom.children(id).map(Ids) }
    "childCount" => fn child_count(args, dom) { let id = args.id(0); dom.child_count(id) }
    "isConnected" => fn is_connected(args, dom) { let id = args.id(0); dom.is_connected(id) }
    "compareDocumentPosition" => fn compare_document_position(args, dom) {
        let (a, b) = (args.id(0), args.id(1));
        dom.compare_document_position(a, b)
    }
    "createElement" => fn create_element(args, dom) {
        let n = ns(args.f64(0)); let name = args.string(1);
        dom.create_element(n, &name).and_then(|id| pinned(dom, id))
    }
    "createText" => fn create_text(args, dom) { let data = args.string(0); dom.create_text(&data).and_then(|id| pinned(dom, id)) }
    "createComment" => fn create_comment(args, dom) { let data = args.string(0); dom.create_comment(&data).and_then(|id| pinned(dom, id)) }
    "createFragment" => fn create_fragment(args, dom) { dom.create_fragment().and_then(|id| pinned(dom, id)) }
    "createDocumentType" => fn create_document_type(args, dom) {
        let name = args.string(0); let public = args.string(1); let system = args.string(2);
        dom.create_document_type(&name, &public, &system).map(Id)
    }
    "documentType" => fn document_type(args, dom) {
        let id = args.id(0);
        dom.document_type(id).map(|(a, b, c)| vec![a, b, c])
    }
    "clone" => fn clone_node(args, dom) {
        let (id, deep) = (args.id(0), args.bool(1));
        dom.clone(id, deep).and_then(|id| pinned(dom, id))
    }
    "insertBefore" => fn insert_before(args, dom) {
        let (parent, child, reference) = (args.id(0), args.id(1), args.id(2));
        dom.insert_before(parent, child, reference)
    }
    "setShadowChild" => fn set_shadow_child(args, dom) {
        let (id, on) = (args.id(0), args.bool(1));
        dom.set_shadow_child(id, on)
    }
    "remove" => fn remove(args, dom) { let id = args.id(0); dom.remove(id) }
    "replaceChildren" => fn replace_children(args, dom) {
        let parent = args.id(0);
        let list: Vec<u32> = args.bytes(1).map(|bytes| bytes.as_chunks::<4>().0.iter().map(|c| u32::from_ne_bytes(*c)).collect())
            .unwrap_or_default();
        dom.replace_children(parent, &list).map(dropped)
    }
    "localName" => fn local_name(args, dom) { let id = args.id(0); dom.local_name(id) }
    "namespace" => fn namespace(args, dom) { let id = args.id(0); dom.namespace(id).map(|n| n as u8 as u32) }
    "getAttribute" => fn get_attribute(args, dom) {
        let id = args.id(0); let name = args.string(1);
        dom.get_attribute(id, &name)
    }
    "setAttribute" => fn set_attribute(args, dom) {
        let id = args.id(0); let name = args.string(1); let value = args.string(2);
        dom.set_attribute(id, &name, &value)
    }
    "removeAttribute" => fn remove_attribute(args, dom) {
        let id = args.id(0); let name = args.string(1);
        dom.remove_attribute(id, &name)
    }
    "hasAttribute" => fn has_attribute(args, dom) {
        let id = args.id(0); let name = args.string(1);
        dom.has_attribute(id, &name)
    }
    "attributes" => fn attributes(args, dom) { let id = args.id(0); dom.attributes(id) }
    "id" => fn element_id(args, dom) { let id = args.id(0); dom.id(id) }
    "className" => fn class_name(args, dom) { let id = args.id(0); dom.class_name(id) }
    "data" => fn data(args, dom) { let id = args.id(0); dom.data(id) }
    "setData" => fn set_data(args, dom) {
        let id = args.id(0); let data = args.string(1);
        dom.set_data(id, &data)
    }
    "textContent" => fn text_content(args, dom) { let id = args.id(0); dom.text_content(id) }
    "setTextContent" => fn set_text_content(args, dom) {
        let id = args.id(0); let text = args.string(1);
        dom.set_text_content(id, &text).map(dropped)
    }
    "innerText" => fn inner_text(args, dom) { let id = args.id(0); dom.inner_text(id) }
    "innerHTML" => fn inner_html(args, dom) { let id = args.id(0); dom.inner_html(id) }
    "outerHTML" => fn outer_html(args, dom) { let id = args.id(0); dom.outer_html(id) }
    "parseFragment" => fn parse_fragment(args, dom) {
        let context = args.id(0); let html = args.string(1);
        dom.parse_fragment(context, &html).map(Id)
    }
    "templateContent" => fn template_content(args, dom) { let id = args.id(0); dom.template_content(id).map(Id) }
    "parseInert" => fn parse_inert(args, dom) {
        let html = args.string(0); let url = args.string(1);
        dom.parse_inert(&html, &url).and_then(|id| pinned(dom, id))
    }
    "querySelector" => fn query_selector(args, dom) {
        let root = args.id(0); let selector = args.string(1);
        dom.query_selector(root, &selector).map(Id)
    }
    "querySelectorAll" => fn query_selector_all(args, dom) {
        let root = args.id(0); let selector = args.string(1);
        dom.query_selector_all(root, &selector).map(Ids)
    }
    "matches" => fn matches(args, dom) {
        let id = args.id(0); let selector = args.string(1);
        dom.matches(id, &selector)
    }
    "closest" => fn closest(args, dom) {
        let id = args.id(0); let selector = args.string(1);
        dom.closest(id, &selector).map(Id)
    }
    "getElementById" => fn get_element_by_id(args, dom) { let name = args.string(0); Ok(Id(dom.get_element_by_id(&name))) }
    "namedElement" => fn named_element(args, dom) { let name = args.string(0); Ok(Id(dom.named_element(&name))) }
    "getElementsByClassName" => fn get_elements_by_class_name(args, dom) {
        let root = args.id(0); let names = args.string(1);
        dom.get_elements_by_class_name(root, &names).map(Ids)
    }
    "getElementsByTagNameNS" => fn get_elements_by_tag_name_ns(args, dom) {
        let root = args.id(0); let namespace = args.string(1); let local = args.string(2);
        dom.get_elements_by_tag_name_ns(root, &namespace, &local).map(Ids)
    }
    "createElementNS" => fn create_element_ns(args, dom) {
        let namespace = args.string(0); let prefix = args.string(1); let local = args.string(2);
        dom.create_element_ns(&namespace, &prefix, &local).and_then(|id| pinned(dom, id))
    }
    "createCDATASection" => fn create_cdata(args, dom) { let data = args.string(0); dom.create_cdata(&data).and_then(|id| pinned(dom, id)) }
    "createProcessingInstruction" => fn create_processing_instruction(args, dom) {
        let target = args.string(0); let data = args.string(1);
        dom.create_processing_instruction(&target, &data).and_then(|id| pinned(dom, id))
    }
    "processingInstructionTarget" => fn processing_instruction_target(args, dom) { let id = args.id(0);
    dom.processing_instruction_target(id) }
    "scriptLine" => fn script_line(args, dom) { let id = args.id(0); dom.script_line(id) }
    "createDocument" => fn create_document_node(args, dom) {
        let interface = args.string(0); let content_type = args.string(1); let url = args.string(2);
        dom.create_document(&interface, &content_type, &url).and_then(|id| pinned(dom, id))
    }
    "documentInfo" => fn document_info(args, dom) { let id = args.id(0); dom.document_info(id).map(Vec::from) }
    "parseXml" => fn parse_xml(args, dom) {
        let text = args.string(0); let content_type = args.string(1); let url = args.string(2);
        dom.parse_xml(&text, &content_type, &url).and_then(|id| pinned(dom, id))
    }
    "ownerDocument" => fn owner_document(args, dom) { let id = args.id(0); dom.owner_document(id).map(Id) }
    "adopt" => fn adopt(args, dom) { let (id, doc) = (args.id(0), args.id(1)); dom.adopt(id, doc) }
    "inHtmlDocument" => fn in_html_document(args, dom) { let id = args.id(0); dom.in_html_document(id) }
    "namespaceURI" => fn namespace_uri(args, dom) { let id = args.id(0); dom.namespace_uri(id) }
    "prefix" => fn prefix(args, dom) { let id = args.id(0); dom.prefix(id) }
    "attributesNS" => fn attributes_ns(args, dom) { let id = args.id(0); dom.attributes_ns(id) }
    "getAttributeNS" => fn get_attribute_ns(args, dom) {
        let id = args.id(0); let namespace = args.string(1); let local = args.string(2);
        dom.get_attribute_ns(id, &namespace, &local)
    }
    "setAttributeNS" => fn set_attribute_ns(args, dom) {
        let id = args.id(0); let namespace = args.string(1); let prefix = args.string(2);
        let local = args.string(3); let value = args.string(4);
        dom.set_attribute_ns(id, &namespace, &prefix, &local, &value)
    }
    "removeAttributeNS" => fn remove_attribute_ns(args, dom) {
        let id = args.id(0); let namespace = args.string(1); let local = args.string(2);
        dom.remove_attribute_ns(id, &namespace, &local)
    }
    "serializeXml" => fn serialize_xml(args, dom) { let id = args.id(0); dom.serialize_xml(id) }
    "getElementsByTagName" => fn get_elements_by_tag_name(args, dom) {
        let root = args.id(0); let name = args.string(1);
        dom.get_elements_by_tag_name(root, &name).map(Ids)
    }
    "value" => fn value(args, dom) { let id = args.id(0); dom.value(id) }
    "setValue" => fn set_value(args, dom) {
        let id = args.id(0); let value = args.string(1);
        dom.set_value(id, &value)
    }
    "checked" => fn checked(args, dom) { let id = args.id(0); dom.checked(id) }
    "setChecked" => fn set_checked(args, dom) {
        let (id, on) = (args.id(0), args.bool(1));
        dom.set_checked(id, on)
    }
    "selectedIndex" => fn selected_index(args, dom) { let id = args.id(0); dom.selected_index(id) }
    "setSelectedIndex" => fn set_selected_index(args, dom) {
        let (id, index) = (args.id(0), args.f64(1) as i32);
        dom.set_selected_index(id, index)
    }
    "options" => fn options(args, dom) { let id = args.id(0); dom.options(id).map(Ids) }
    "optionSelected" => fn option_selected(args, dom) { let id = args.id(0); dom.option_selected(id) }
    "setOptionSelected" => fn set_option_selected(args, dom) {
        let (id, on) = (args.id(0), args.bool(1));
        dom.set_option_selected(id, on)
    }
    "resetSelect" => fn reset_select(args, dom) { let id = args.id(0); dom.reset_select(id) }
    "listBoxOptionAt" => fn list_box_option_at(args, dom) {
        let (id, x, y) = (args.id(0), args.f64(1), args.f64(2));
        dom.list_box_option_at(id, x, y)
    }
    "openPicker" => fn open_picker(args, dom) { let id = args.id(0); dom.open_picker(id) }
    "closePicker" => fn close_picker(args, dom) { dom.close_picker(); Ok(()) }
    "pickerState" => fn picker_state(args, dom) { Ok(Floats(dom.picker_state().to_vec())) }
    "pickerOptionAt" => fn picker_option_at(args, dom) {
        let (x, y) = (args.f64(0), args.f64(1));
        Ok(dom.picker_option_at(x, y))
    }
    "pickerOptionRect" => fn picker_option_rect(args, dom) {
        let id = args.id(0);
        dom.picker_option_rect(id).map(|q| q.map(|q| Floats(q.to_vec())))
    }
    "setPickerActive" => fn set_picker_active(args, dom) { let index = args.f64(0) as i32; dom.set_picker_active(index); Ok(()) }
    "setSelectionRange" => fn set_selection_range(args, dom) {
        let (id, start, end) = (args.id(0), args.f64(1) as u32, args.f64(2) as u32);
        dom.set_selection_range(id, start, end)
    }
    "setFocus" => fn set_focus(args, dom) {
        let (id, visible) = (args.id(0), args.bool(1));
        dom.set_focus(id, visible)
    }
    "setActive" => fn set_active(args, dom) { let id = args.id(0); dom.set_active(id) }
    "setOpenState" => fn set_open_state(args, dom) {
        let (id, modal, open) = (args.id(0), args.bool(1), args.bool(2));
        dom.set_open_state(id, modal, open)
    }
    "setSelection" => fn set_selection(args, dom) {
        let (a, ao, b, bo) = (args.id(0), args.f64(1) as u32, args.id(2), args.f64(3) as u32);
        dom.set_selection(a, ao, b, bo)
    }
    "rect" => fn rect(args, dom) { let id = args.id(0); dom.rect(id).map(|q| Floats(q.to_vec())) }
    "layoutRect" => fn layout_rect(args, dom) { let id = args.id(0); dom.layout_rect(id).map(|q| Floats(q.to_vec())) }
    "svgBBox" => fn svg_bbox(args, dom) { let id = args.id(0); dom.svg_bbox(id).map(|b| b.map(|b| Floats(b.to_vec()))) }
    "clientRects" => fn client_rects(args, dom) { let id = args.id(0); dom.client_rects(id).map(quads) }
    "metrics" => fn metrics(args, dom) { let id = args.id(0); dom.metrics(id) }
    "hitTest" => fn hit_test(args, dom) {
        let (x, y) = (args.f64(0), args.f64(1));
        Ok(dom.hit_test(x, y).map_or(-1.0, f64::from))
    }
    "renderReport" => fn render_report(args, dom) { dom.render_report() }
    "scrollbarAt" => fn scrollbar_at(args, dom) { Ok(Floats(dom.scrollbar_at().map(|s| s.to_vec()).unwrap_or_default())) }
    "hitTestAll" => fn hit_test_all(args, dom) {
        let (x, y) = (args.f64(0), args.f64(1));
        Ok(Ids(dom.hit_test_all(x, y)))
    }
    "computedStyle" => fn computed_style(args, dom) {
        let id = args.id(0); let pseudo = args.string(1); let property = args.string(2);
        dom.computed_style(id, &pseudo, &property)
    }
    "computedStyleAll" => fn computed_style_all(args, dom) {
        let id = args.id(0); let pseudo = args.string(1);
        dom.computed_style_all(id, &pseudo)
    }
    "cssSupports" => fn css_supports(args, dom) {
        let condition = args.string(0);
        dom.css_supports(&condition)
    }
    "cssPropertySupported" => fn css_property_supported(args, dom) {
        let name = args.string(0);
        Ok(dom.css_property_supported(&name))
    }
    "cssSupportsDeclaration" => fn css_supports_declaration(args, dom) {
        let property = args.string(0); let value = args.string(1);
        dom.css_supports_declaration(&property, &value)
    }
    "inlineStyleEdit" => fn inline_style_edit(args, dom) {
        let id = args.id(0);
        let edits = args.strings(1).unwrap_or_default();
        dom.inline_style_edit(id, &edits)
    }
    "inlineStyleText" => fn inline_style_text(args, dom) {
        let id = args.id(0); let text = args.string(1);
        dom.inline_style_text(id, &text)
    }
    "styleText" => fn style_text(args, dom) { let text = args.string(0); Ok(dom.style_text(&text)) }
    "styleNames" => fn style_names(args, dom) { let text = args.string(0); Ok(dom.style_names(&text)) }
    "styleGet" => fn style_get(args, dom) {
        let text = args.string(0); let name = args.string(1);
        Ok(dom.style_get(&text, &name))
    }
    "stylePriority" => fn style_priority(args, dom) {
        let text = args.string(0); let name = args.string(1);
        Ok(dom.style_priority(&text, &name))
    }
    "styleSet" => fn style_set(args, dom) {
        let text = args.string(0); let name = args.string(1); let value = args.string(2);
        Ok(dom.style_set(&text, &name, &value, args.f64(3) != 0.0))
    }
    "fontFaceValid" => fn font_face_valid(args, dom) { Ok(dom.font_face_valid(&args.bytes(0).unwrap_or_default())) }
    "fontFaceAdd" => fn font_face_add(args, dom) {
        let key = args.u32(0); let bytes = args.bytes(1).unwrap_or_default(); let family = args.string(2);
        let (weight, style, stretch) = (args.f64(3), args.u32(4), args.f64(5));
        let style = match style {
            1 => Some(blitz_dom::parley::fontique::FontStyle::Italic),
            2 => Some(blitz_dom::parley::fontique::FontStyle::Oblique(None)),
            3 => Some(blitz_dom::parley::fontique::FontStyle::Normal),
            _ => None,
        };
        let descriptors = blitz_dom::FaceDescriptors {
            weight: (weight > 0.0).then_some(weight as f32),
            style,
            width: (stretch > 0.0).then_some(stretch as f32),
        };
        dom.font_face_add(key, &bytes, &family, descriptors)
    }
    "fontFaceRemove" => fn font_face_remove(args, dom) { let key = args.u32(0); dom.font_face_remove(key) }
    "cssRegisterProperty" => fn css_register_property(args, dom) {
        let name = args.string(0); let syntax = args.string(1);
        let (inherits, has_initial) = (args.f64(2) != 0.0, args.f64(3) != 0.0);
        let initial = args.string(4);
        dom.css_register_property(&name, &syntax, inherits, has_initial.then_some(&*initial))
    }
    "caretRect" => fn caret_rect(args, dom) {
        let (id, offset) = (args.id(0), args.f64(1) as u32);
        dom.caret_rect(id, offset).map(|q| Floats(q.to_vec()))
    }
    "caretFromPoint" => fn caret_from_point(args, dom) {
        let (x, y) = (args.f64(0), args.f64(1));
        Ok(dom.caret_from_point(x, y))
    }
    "textRects" => fn text_rects(args, dom) {
        let (id, start, end) = (args.id(0), args.f64(1) as u32, args.f64(2) as u32);
        dom.text_rects(id, start, end).map(quads)
    }
    "matchMedia" => fn match_media(args, dom) { let query = args.string(0); Ok(dom.match_media(&query)) }
    "parseColor" => fn parse_color(args, dom) { let color = args.string(0); Ok(dom.parse_color(&color).map(|c| Floats(c.to_vec()))) }
    "sheetRuleCount" => fn sheet_rule_count(args, dom) {
        let id = args.id(0);
        dom.sheet_rule_count(id).map(|n| n.map_or(-1.0, f64::from))
    }
    "sheetRule" => fn sheet_rule(args, dom) {
        let (id, index) = (args.id(0), args.f64(1) as u32);
        dom.sheet_rule(id, index)
    }
    "sheetFontFaces" => fn sheet_font_faces(args, dom) { let id = args.id(0); dom.sheet_font_faces(id) }
    "sheetInsertRule" => fn sheet_insert_rule(args, dom) {
        let id = args.id(0); let rule = args.string(1); let index = args.f64(2) as u32;
        dom.sheet_insert_rule(id, &rule, index)
    }
    "sheetDeleteRule" => fn sheet_delete_rule(args, dom) {
        let (id, index) = (args.id(0), args.f64(1) as u32);
        dom.sheet_delete_rule(id, index)
    }
    "sheetDisabled" => fn sheet_disabled(args, dom) { let id = args.id(0); dom.sheet_disabled(id) }
    "constructedSheet" => fn constructed_sheet(args, dom) {
        let (key, text, media, disabled, base) = (args.u32(0), args.string(1), args.string(2), args.bool(3), args.text(4));
        dom.constructed_sheet(key, &text, &media, disabled, base.as_deref())
    }
    "dropConstructedSheet" => fn drop_constructed_sheet(args, dom) { let key = args.u32(0); dom.drop_constructed_sheet(key) }
    "adoptSheets" => fn adopt_sheets(args, dom) {
        let root = args.id(0);
        let keys: Vec<u32> = args.bytes(1).map(|bytes| bytes.as_chunks::<4>().0.iter().map(|c| u32::from_ne_bytes(*c)).collect())
            .unwrap_or_default();
        dom.adopt_sheets(root, &keys)
    }
    "setSheetDisabled" => fn set_sheet_disabled(args, dom) {
        let (id, disabled) = (args.id(0), args.bool(1));
        dom.set_sheet_disabled(id, disabled)
    }
    "scrollTo" => fn scroll_to(args, dom) {
        let (id, left, top, smooth) = (args.id(0), args.f64(1), args.f64(2), args.bool(3));
        dom.scroll_to(id, left, top, smooth)
    }
    "takeScrolled" => fn take_scrolled(args, dom) { Ok(Ids(dom.take_scrolled())) }
    "imageState" => fn image_state(args, dom) { let id = args.id(0); dom.image_state(id).map(|s| Floats(s.to_vec())) }
    "imageOriginClean" => fn image_origin_clean(args, dom) { let id = args.id(0); dom.image_origin_clean(id) }
    "placeholderClean" => fn placeholder_clean(args, dom) { let id = args.id(0); dom.placeholder_clean(id) }
    "takeLoaded" => fn take_loaded(args, dom) { Ok(Ids(dom.take_loaded())) }
    "takeAnimationEvents" => fn take_animation_events(args, dom) { Ok(dom.take_animation_events()) }
    "takeFrame" => fn take_frame(args, dom) { let wanted = args.bool(0); Ok(dom.take_frame(wanted)) }
    "sheetState" => fn sheet_state(args, dom) { let id = args.id(0); dom.sheet_state(id).map(f64::from) }
    "sheetUrl" => fn sheet_url(args, dom) { let id = args.id(0); dom.sheet_url(id) }
    "sheetOpaque" => fn sheet_opaque(args, dom) { let id = args.id(0); dom.sheet_opaque(id) }
    "sheetSerial" => fn sheet_serial(args, dom) { let id = args.id(0); dom.sheet_serial(id).map(|n| n.map_or(-1.0, f64::from)) }
    "canvas" => fn canvas(args, dom) {
        let (id, ops) = (args.id(0), args.bytes(1).unwrap_or_default());
        args.read(2, |attached| dom.canvas_with(id, &ops, attached)).unwrap_or_else(|| dom.canvas(id, &ops))
    }
    "measureText" => fn measure_text(args, dom) {
        let id = args.id(0); let font = args.string(1); let text = args.string(2);
        let (letter, word, units) = (args.f64(3), args.f64(4), args.u32(5) as u8);
        dom.measure_text_spaced(id, &font, &text, letter, word, units)
    }
    "toDataURL" => fn to_data_url(args, dom) {
        let id = args.id(0); let kind = args.string(1);
        dom.to_data_url(id, &kind)
    }
    "getImageData" => fn get_image_data(args, dom) {
        let (id, x, y, w, h) = (args.id(0), args.f64(1), args.f64(2), args.f64(3), args.f64(4));
        dom.get_image_data(id, x, y, w, h)
    }
    "canvasLimits" => fn canvas_limits(args, dom) { Ok(canvas_limits_floats()) }
    "capture" => fn capture(args, dom) {
        let id = args.id(0);
        let scale = args.f64(1);
        dom.capture(id, if scale.is_finite() && scale > 0.0 { scale } else { 1.0 })
    }
    "setPanel" => fn set_panel(args, dom) {
        let (id, x, y, w, h) = (args.id(0), args.f64(1), args.f64(2), args.f64(3), args.f64(4));
        dom.set_panel(id, (w > 0.0 && h > 0.0).then_some([x, y, w, h]))
    }
    "highlight" => fn highlight(args, dom) {
        let id = args.id(0);
        if crate::runtime::dev_mode() { dom.highlight(id) } else { Ok(()) }
    }
    "unpin" => fn unpin(args, dom) { let id = args.id(0); dom.unpin(id) }
    "pinnedIn" => fn pinned_in(args, dom) { let id = args.id(0); dom.pinned_in(id).map(Ids) }
    "treeRoots" => fn tree_roots(args, dom) {
        let list: Vec<u32> = args.bytes(0).map(|bytes| bytes.as_chunks::<4>().0.iter().map(|c| u32::from_ne_bytes(*c)).collect())
            .unwrap_or_default();
        dom.tree_roots(&list).map(Ids)
    }
    "commit" => fn commit(args, dom) { dom.commit(); Ok(()) }
    "semantics" => fn semantics(args, dom) {
        let (id, limit, offscreen, invisible) = (args.id(0), args.f64(1), args.bool(2), args.bool(3));
        dom.semantics(id, if limit.is_finite() && limit >= 1.0 { limit as u32 } else { 600 }, offscreen, invisible)
    }
    "stats" => fn stats(args, dom) {
        let stats = dom.stats();
        if args.bool(0) {
            dom.reset_timings();
        }
        Ok(stats)
    }
    "resize" => fn resize(args, dom) {
        let (w, h, scale) = (args.f64(0) as u32, args.f64(1) as u32, args.f64(2) as f32);
        dom.resize(w, h, scale);
        Ok(())
    }
    "setZoom" => fn set_zoom(args, dom) {
        let zoom = args.f64(0);
        if zoom.is_finite() && zoom > 0.0 {
            dom.set_zoom(zoom as f32);
        }
        Ok(())
    }
    "setDark" => fn set_dark(args, dom) {
        dom.set_dark(args.bool(0));
        Ok(())
    }
    "setAccent" => fn set_accent(args, dom) {
        dom.set_accent(&args.string(0));
        Ok(())
    }
    "setReducedMotion" => fn set_reduced_motion(args, dom) {
        dom.set_reduced_motion(args.bool(0));
        Ok(())
    }
    "setGlass" => fn set_glass(args, dom) {
        let (level, reduced) = (args.u32(0), args.bool(1));
        dom.set_glass(level, reduced);
        Ok(())
    }
}
