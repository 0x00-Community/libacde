use crate::render::Dom;

pub(crate) struct Id(pub u32);

pub(crate) struct Ids(pub Vec<u32>);

pub(crate) struct Floats(pub Vec<f64>);

pub(crate) fn pinned(dom: &Dom, id: u32) -> Result<Id, crate::render::Error> {
    dom.pin(id)?;
    Ok(Id(id))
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

macro_rules! dom_natives {
    ($natives:ident { $($own:tt)* }) => {
        $natives! {
            $($own)*
            "document" => fn document(scope, args, dom) { Ok(Id(dom.document())) }
            "parseDocument" => fn parse_document(scope, args, dom) { text!(html = scope, args, 0); dom.parse_document(&html) }
            "setBaseUrl" => fn set_base_url(scope, args, dom) { text!(url = scope, args, 0); dom.set_base_url(&url) }
            "parseXmlDocument" => fn parse_xml_document(scope, args, dom) {
                text!(text = scope, args, 0); text!(content_type = scope, args, 1);
                dom.parse_xml_document(&text, &content_type)
            }
            "viewport" => fn viewport(scope, args, dom) { Ok(dom.viewport()) }
            "nodeType" => fn node_type(scope, args, dom) { let id = id(scope, &args, 0); dom.node_type(id).map(|t| t as u8 as u32) }
            "parent" => fn parent(scope, args, dom) { let id = id(scope, &args, 0); dom.parent(id).map(Id) }
            "ancestors" => fn ancestors(scope, args, dom) { let id = id(scope, &args, 0); dom.ancestors(id).map(Ids) }
            "describe" => fn describe(scope, args, dom) { let id = id(scope, &args, 0); dom.describe(id) }
            "firstChild" => fn first_child(scope, args, dom) { let id = id(scope, &args, 0); dom.first_child(id).map(Id) }
            "lastChild" => fn last_child(scope, args, dom) { let id = id(scope, &args, 0); dom.last_child(id).map(Id) }
            "nextSibling" => fn next_sibling(scope, args, dom) { let id = id(scope, &args, 0); dom.next_sibling(id).map(Id) }
            "previousSibling" => fn previous_sibling(scope, args, dom) { let id = id(scope, &args, 0); dom.previous_sibling(id).map(Id) }
            "childNodes" => fn child_nodes(scope, args, dom) { let id = id(scope, &args, 0); dom.child_nodes(id).map(Ids) }
            "children" => fn children(scope, args, dom) { let id = id(scope, &args, 0); dom.children(id).map(Ids) }
            "childCount" => fn child_count(scope, args, dom) { let id = id(scope, &args, 0); dom.child_count(id) }
            "isConnected" => fn is_connected(scope, args, dom) { let id = id(scope, &args, 0); dom.is_connected(id) }
            "compareDocumentPosition" => fn compare_document_position(scope, args, dom) {
                let (a, b) = (id(scope, &args, 0), id(scope, &args, 1));
                dom.compare_document_position(a, b)
            }
            "createElement" => fn create_element(scope, args, dom) {
                let n = ns(f(scope, &args, 0)); text!(name = scope, args, 1);
                dom.create_element(n, &name).and_then(|id| pinned(dom, id))
            }
            "createText" => fn create_text(scope, args, dom) { text!(data = scope, args, 0); dom.create_text(&data).and_then(|id| pinned(dom, id)) }
            "createComment" => fn create_comment(scope, args, dom) { text!(data = scope, args, 0); dom.create_comment(&data).and_then(|id| pinned(dom, id)) }
            "createFragment" => fn create_fragment(scope, args, dom) { dom.create_fragment().and_then(|id| pinned(dom, id)) }
            "createDocumentType" => fn create_document_type(scope, args, dom) {
                text!(name = scope, args, 0); text!(public = scope, args, 1); text!(system = scope, args, 2);
                dom.create_document_type(&name, &public, &system).map(Id)
            }
            "documentType" => fn document_type(scope, args, dom) {
                let id = id(scope, &args, 0);
                dom.document_type(id).map(|(a, b, c)| vec![a, b, c])
            }
            "clone" => fn clone_node(scope, args, dom) {
                let (id, deep) = (id(scope, &args, 0), arg_bool(scope, &args, 1));
                dom.clone(id, deep).and_then(|id| pinned(dom, id))
            }
            "insertBefore" => fn insert_before(scope, args, dom) {
                let (parent, child, reference) = (id(scope, &args, 0), id(scope, &args, 1), id(scope, &args, 2));
                dom.insert_before(parent, child, reference)
            }
            "remove" => fn remove(scope, args, dom) { let id = id(scope, &args, 0); dom.remove(id) }
            "replaceChildren" => fn replace_children(scope, args, dom) {
                let parent = id(scope, &args, 0);
                let list: Vec<u32> = with_bytes(scope, &args, 1, |bytes| bytes.as_chunks::<4>().0.iter().map(|c| u32::from_ne_bytes(*c)).collect())
                    .unwrap_or_default();
                dom.replace_children(parent, &list)
            }
            "localName" => fn local_name(scope, args, dom) { let id = id(scope, &args, 0); dom.local_name(id) }
            "namespace" => fn namespace(scope, args, dom) { let id = id(scope, &args, 0); dom.namespace(id).map(|n| n as u8 as u32) }
            "getAttribute" => fn get_attribute(scope, args, dom) {
                let id = id(scope, &args, 0); text!(name = scope, args, 1);
                dom.get_attribute(id, &name)
            }
            "setAttribute" => fn set_attribute(scope, args, dom) {
                let id = id(scope, &args, 0); text!(name = scope, args, 1); text!(value = scope, args, 2);
                dom.set_attribute(id, &name, &value)
            }
            "removeAttribute" => fn remove_attribute(scope, args, dom) {
                let id = id(scope, &args, 0); text!(name = scope, args, 1);
                dom.remove_attribute(id, &name)
            }
            "hasAttribute" => fn has_attribute(scope, args, dom) {
                let id = id(scope, &args, 0); text!(name = scope, args, 1);
                dom.has_attribute(id, &name)
            }
            "attributes" => fn attributes(scope, args, dom) { let id = id(scope, &args, 0); dom.attributes(id) }
            "id" => fn element_id(scope, args, dom) { let id = id(scope, &args, 0); dom.id(id) }
            "className" => fn class_name(scope, args, dom) { let id = id(scope, &args, 0); dom.class_name(id) }
            "data" => fn data(scope, args, dom) { let id = id(scope, &args, 0); dom.data(id) }
            "setData" => fn set_data(scope, args, dom) {
                let id = id(scope, &args, 0); text!(data = scope, args, 1);
                dom.set_data(id, &data)
            }
            "textContent" => fn text_content(scope, args, dom) { let id = id(scope, &args, 0); dom.text_content(id) }
            "setTextContent" => fn set_text_content(scope, args, dom) {
                let id = id(scope, &args, 0); text!(text = scope, args, 1);
                dom.set_text_content(id, &text)
            }
            "innerText" => fn inner_text(scope, args, dom) { let id = id(scope, &args, 0); dom.inner_text(id) }
            "innerHTML" => fn inner_html(scope, args, dom) { let id = id(scope, &args, 0); dom.inner_html(id) }
            "outerHTML" => fn outer_html(scope, args, dom) { let id = id(scope, &args, 0); dom.outer_html(id) }
            "parseFragment" => fn parse_fragment(scope, args, dom) {
                let context = id(scope, &args, 0); text!(html = scope, args, 1);
                dom.parse_fragment(context, &html).map(Id)
            }
            "templateContent" => fn template_content(scope, args, dom) { let id = id(scope, &args, 0); dom.template_content(id).map(Id) }
            "parseInert" => fn parse_inert(scope, args, dom) {
                text!(html = scope, args, 0); text!(url = scope, args, 1);
                dom.parse_inert(&html, &url).and_then(|id| pinned(dom, id))
            }
            "querySelector" => fn query_selector(scope, args, dom) {
                let root = id(scope, &args, 0); text!(selector = scope, args, 1);
                dom.query_selector(root, &selector).map(Id)
            }
            "querySelectorAll" => fn query_selector_all(scope, args, dom) {
                let root = id(scope, &args, 0); text!(selector = scope, args, 1);
                dom.query_selector_all(root, &selector).map(Ids)
            }
            "matches" => fn matches(scope, args, dom) {
                let id = id(scope, &args, 0); text!(selector = scope, args, 1);
                dom.matches(id, &selector)
            }
            "closest" => fn closest(scope, args, dom) {
                let id = id(scope, &args, 0); text!(selector = scope, args, 1);
                dom.closest(id, &selector).map(Id)
            }
            "getElementById" => fn get_element_by_id(scope, args, dom) { text!(name = scope, args, 0); Ok(Id(dom.get_element_by_id(&name))) }
            "namedElement" => fn named_element(scope, args, dom) { text!(name = scope, args, 0); Ok(Id(dom.named_element(&name))) }
            "getElementsByClassName" => fn get_elements_by_class_name(scope, args, dom) {
                let root = id(scope, &args, 0); text!(names = scope, args, 1);
                dom.get_elements_by_class_name(root, &names).map(Ids)
            }
            "getElementsByTagNameNS" => fn get_elements_by_tag_name_ns(scope, args, dom) {
                let root = id(scope, &args, 0); text!(namespace = scope, args, 1); text!(local = scope, args, 2);
                dom.get_elements_by_tag_name_ns(root, &namespace, &local).map(Ids)
            }
            "createElementNS" => fn create_element_ns(scope, args, dom) {
                text!(namespace = scope, args, 0); text!(prefix = scope, args, 1); text!(local = scope, args, 2);
                dom.create_element_ns(&namespace, &prefix, &local).and_then(|id| pinned(dom, id))
            }
            "createCDATASection" => fn create_cdata(scope, args, dom) { text!(data = scope, args, 0); dom.create_cdata(&data).and_then(|id| pinned(dom, id)) }
            "createProcessingInstruction" => fn create_processing_instruction(scope, args, dom) {
                text!(target = scope, args, 0); text!(data = scope, args, 1);
                dom.create_processing_instruction(&target, &data).and_then(|id| pinned(dom, id))
            }
            "processingInstructionTarget" => fn processing_instruction_target(scope, args, dom) { let id = id(scope, &args, 0);
            dom.processing_instruction_target(id) }
            "createDocument" => fn create_document_node(scope, args, dom) {
                text!(interface = scope, args, 0); text!(content_type = scope, args, 1); text!(url = scope, args, 2);
                dom.create_document(&interface, &content_type, &url).and_then(|id| pinned(dom, id))
            }
            "documentInfo" => fn document_info(scope, args, dom) { let id = id(scope, &args, 0); dom.document_info(id).map(Vec::from) }
            "parseXml" => fn parse_xml(scope, args, dom) {
                text!(text = scope, args, 0); text!(content_type = scope, args, 1); text!(url = scope, args, 2);
                dom.parse_xml(&text, &content_type, &url).and_then(|id| pinned(dom, id))
            }
            "ownerDocument" => fn owner_document(scope, args, dom) { let id = id(scope, &args, 0); dom.owner_document(id).map(Id) }
            "adopt" => fn adopt(scope, args, dom) { let (id, doc) = (id(scope, &args, 0), id(scope, &args, 1)); dom.adopt(id, doc) }
            "inHtmlDocument" => fn in_html_document(scope, args, dom) { let id = id(scope, &args, 0); dom.in_html_document(id) }
            "namespaceURI" => fn namespace_uri(scope, args, dom) { let id = id(scope, &args, 0); dom.namespace_uri(id) }
            "prefix" => fn prefix(scope, args, dom) { let id = id(scope, &args, 0); dom.prefix(id) }
            "attributesNS" => fn attributes_ns(scope, args, dom) { let id = id(scope, &args, 0); dom.attributes_ns(id) }
            "getAttributeNS" => fn get_attribute_ns(scope, args, dom) {
                let id = id(scope, &args, 0); text!(namespace = scope, args, 1); text!(local = scope, args, 2);
                dom.get_attribute_ns(id, &namespace, &local)
            }
            "setAttributeNS" => fn set_attribute_ns(scope, args, dom) {
                let id = id(scope, &args, 0); text!(namespace = scope, args, 1); text!(prefix = scope, args, 2);
                text!(local = scope, args, 3); text!(value = scope, args, 4);
                dom.set_attribute_ns(id, &namespace, &prefix, &local, &value)
            }
            "removeAttributeNS" => fn remove_attribute_ns(scope, args, dom) {
                let id = id(scope, &args, 0); text!(namespace = scope, args, 1); text!(local = scope, args, 2);
                dom.remove_attribute_ns(id, &namespace, &local)
            }
            "serializeXml" => fn serialize_xml(scope, args, dom) { let id = id(scope, &args, 0); dom.serialize_xml(id) }
            "getElementsByTagName" => fn get_elements_by_tag_name(scope, args, dom) {
                let root = id(scope, &args, 0); text!(name = scope, args, 1);
                dom.get_elements_by_tag_name(root, &name).map(Ids)
            }
            "value" => fn value(scope, args, dom) { let id = id(scope, &args, 0); dom.value(id) }
            "setValue" => fn set_value(scope, args, dom) {
                let id = id(scope, &args, 0); text!(value = scope, args, 1);
                dom.set_value(id, &value)
            }
            "checked" => fn checked(scope, args, dom) { let id = id(scope, &args, 0); dom.checked(id) }
            "setChecked" => fn set_checked(scope, args, dom) {
                let (id, on) = (id(scope, &args, 0), arg_bool(scope, &args, 1));
                dom.set_checked(id, on)
            }
            "selectedIndex" => fn selected_index(scope, args, dom) { let id = id(scope, &args, 0); dom.selected_index(id) }
            "setSelectedIndex" => fn set_selected_index(scope, args, dom) {
                let (id, index) = (id(scope, &args, 0), f(scope, &args, 1) as i32);
                dom.set_selected_index(id, index)
            }
            "options" => fn options(scope, args, dom) { let id = id(scope, &args, 0); dom.options(id).map(Ids) }
            "optionSelected" => fn option_selected(scope, args, dom) { let id = id(scope, &args, 0); dom.option_selected(id) }
            "setOptionSelected" => fn set_option_selected(scope, args, dom) {
                let (id, on) = (id(scope, &args, 0), arg_bool(scope, &args, 1));
                dom.set_option_selected(id, on)
            }
            "resetSelect" => fn reset_select(scope, args, dom) { let id = id(scope, &args, 0); dom.reset_select(id) }
            "listBoxOptionAt" => fn list_box_option_at(scope, args, dom) {
                let (id, x, y) = (id(scope, &args, 0), f(scope, &args, 1), f(scope, &args, 2));
                dom.list_box_option_at(id, x, y)
            }
            "openPicker" => fn open_picker(scope, args, dom) { let id = id(scope, &args, 0); dom.open_picker(id) }
            "closePicker" => fn close_picker(scope, args, dom) { dom.close_picker(); Ok(()) }
            "pickerState" => fn picker_state(scope, args, dom) { Ok(Floats(dom.picker_state().to_vec())) }
            "pickerOptionAt" => fn picker_option_at(scope, args, dom) {
                let (x, y) = (f(scope, &args, 0), f(scope, &args, 1));
                Ok(dom.picker_option_at(x, y))
            }
            "pickerOptionRect" => fn picker_option_rect(scope, args, dom) {
                let id = id(scope, &args, 0);
                dom.picker_option_rect(id).map(|q| q.map(|q| Floats(q.to_vec())))
            }
            "setPickerActive" => fn set_picker_active(scope, args, dom) { let index = f(scope, &args, 0) as i32; dom.set_picker_active(index); Ok(()) }
            "setSelectionRange" => fn set_selection_range(scope, args, dom) {
                let (id, start, end) = (id(scope, &args, 0), f(scope, &args, 1) as u32, f(scope, &args, 2) as u32);
                dom.set_selection_range(id, start, end)
            }
            "setFocus" => fn set_focus(scope, args, dom) {
                let (id, visible) = (id(scope, &args, 0), arg_bool(scope, &args, 1));
                dom.set_focus(id, visible)
            }
            "setActive" => fn set_active(scope, args, dom) { let id = id(scope, &args, 0); dom.set_active(id) }
            "setOpenState" => fn set_open_state(scope, args, dom) {
                let (id, modal, open) = (id(scope, &args, 0), arg_bool(scope, &args, 1), arg_bool(scope, &args, 2));
                dom.set_open_state(id, modal, open)
            }
            "setSelection" => fn set_selection(scope, args, dom) {
                let (a, ao, b, bo) = (id(scope, &args, 0), f(scope, &args, 1) as u32, id(scope, &args, 2), f(scope, &args, 3) as u32);
                dom.set_selection(a, ao, b, bo)
            }
            "rect" => fn rect(scope, args, dom) { let id = id(scope, &args, 0); dom.rect(id).map(|q| Floats(q.to_vec())) }
            "clientRects" => fn client_rects(scope, args, dom) { let id = id(scope, &args, 0); dom.client_rects(id).map(quads) }
            "metrics" => fn metrics(scope, args, dom) { let id = id(scope, &args, 0); dom.metrics(id) }
            "hitTest" => fn hit_test(scope, args, dom) {
                let (x, y) = (f(scope, &args, 0), f(scope, &args, 1));
                Ok(dom.hit_test(x, y).map_or(-1.0, f64::from))
            }
            "renderReport" => fn render_report(scope, args, dom) { dom.render_report() }
            "scrollbarAt" => fn scrollbar_at(scope, args, dom) { Ok(Floats(dom.scrollbar_at().map(|s| s.to_vec()).unwrap_or_default())) }
            "hitTestAll" => fn hit_test_all(scope, args, dom) {
                let (x, y) = (f(scope, &args, 0), f(scope, &args, 1));
                Ok(Ids(dom.hit_test_all(x, y)))
            }
            "computedStyle" => fn computed_style(scope, args, dom) {
                let id = id(scope, &args, 0); text!(pseudo = scope, args, 1); text!(property = scope, args, 2);
                dom.computed_style(id, &pseudo, &property)
            }
            "computedStyleAll" => fn computed_style_all(scope, args, dom) {
                let id = id(scope, &args, 0); text!(pseudo = scope, args, 1);
                dom.computed_style_all(id, &pseudo)
            }
            "cssSupports" => fn css_supports(scope, args, dom) {
                text!(condition = scope, args, 0);
                dom.css_supports(&condition)
            }
            "cssPropertySupported" => fn css_property_supported(scope, args, dom) {
                text!(name = scope, args, 0);
                Ok(dom.css_property_supported(&name))
            }
            "cssSupportsDeclaration" => fn css_supports_declaration(scope, args, dom) {
                text!(property = scope, args, 0); text!(value = scope, args, 1);
                dom.css_supports_declaration(&property, &value)
            }
            "inlineStyleEdit" => fn inline_style_edit(scope, args, dom) {
                let id = id(scope, &args, 0);
                let edits = strings(scope, &args, 1).unwrap_or_default();
                dom.inline_style_edit(id, &edits)
            }
            "inlineStyleText" => fn inline_style_text(scope, args, dom) {
                let id = id(scope, &args, 0); text!(text = scope, args, 1);
                dom.inline_style_text(id, &text)
            }
            "styleText" => fn style_text(scope, args, dom) { text!(text = scope, args, 0); Ok(dom.style_text(&text)) }
            "styleNames" => fn style_names(scope, args, dom) { text!(text = scope, args, 0); Ok(dom.style_names(&text)) }
            "styleGet" => fn style_get(scope, args, dom) {
                text!(text = scope, args, 0); text!(name = scope, args, 1);
                Ok(dom.style_get(&text, &name))
            }
            "stylePriority" => fn style_priority(scope, args, dom) {
                text!(text = scope, args, 0); text!(name = scope, args, 1);
                Ok(dom.style_priority(&text, &name))
            }
            "styleSet" => fn style_set(scope, args, dom) {
                text!(text = scope, args, 0); text!(name = scope, args, 1); text!(value = scope, args, 2);
                Ok(dom.style_set(&text, &name, &value, f(scope, &args, 3) != 0.0))
            }
            "cssRegisterProperty" => fn css_register_property(scope, args, dom) {
                text!(name = scope, args, 0); text!(syntax = scope, args, 1);
                let (inherits, has_initial) = (f(scope, &args, 2) != 0.0, f(scope, &args, 3) != 0.0);
                text!(initial = scope, args, 4);
                dom.css_register_property(&name, &syntax, inherits, has_initial.then_some(&*initial))
            }
            "caretRect" => fn caret_rect(scope, args, dom) {
                let (id, offset) = (id(scope, &args, 0), f(scope, &args, 1) as u32);
                dom.caret_rect(id, offset).map(|q| Floats(q.to_vec()))
            }
            "caretFromPoint" => fn caret_from_point(scope, args, dom) {
                let (x, y) = (f(scope, &args, 0), f(scope, &args, 1));
                Ok(dom.caret_from_point(x, y))
            }
            "textRects" => fn text_rects(scope, args, dom) {
                let (id, start, end) = (id(scope, &args, 0), f(scope, &args, 1) as u32, f(scope, &args, 2) as u32);
                dom.text_rects(id, start, end).map(quads)
            }
            "matchMedia" => fn match_media(scope, args, dom) { text!(query = scope, args, 0); Ok(dom.match_media(&query)) }
            "parseColor" => fn parse_color(scope, args, dom) { text!(color = scope, args, 0); Ok(dom.parse_color(&color).map(|c| Floats(c.to_vec()))) }
            "sheetRuleCount" => fn sheet_rule_count(scope, args, dom) {
                let id = id(scope, &args, 0);
                dom.sheet_rule_count(id).map(|n| n.map_or(-1.0, f64::from))
            }
            "sheetRule" => fn sheet_rule(scope, args, dom) {
                let (id, index) = (id(scope, &args, 0), f(scope, &args, 1) as u32);
                dom.sheet_rule(id, index)
            }
            "sheetInsertRule" => fn sheet_insert_rule(scope, args, dom) {
                let id = id(scope, &args, 0); text!(rule = scope, args, 1); let index = f(scope, &args, 2) as u32;
                dom.sheet_insert_rule(id, &rule, index)
            }
            "sheetDeleteRule" => fn sheet_delete_rule(scope, args, dom) {
                let (id, index) = (id(scope, &args, 0), f(scope, &args, 1) as u32);
                dom.sheet_delete_rule(id, index)
            }
            "sheetDisabled" => fn sheet_disabled(scope, args, dom) { let id = id(scope, &args, 0); dom.sheet_disabled(id) }
            "setSheetDisabled" => fn set_sheet_disabled(scope, args, dom) {
                let (id, disabled) = (id(scope, &args, 0), arg_bool(scope, &args, 1));
                dom.set_sheet_disabled(id, disabled)
            }
            "scrollTo" => fn scroll_to(scope, args, dom) {
                let (id, left, top, smooth) = (id(scope, &args, 0), f(scope, &args, 1), f(scope, &args, 2), arg_bool(scope, &args, 3));
                dom.scroll_to(id, left, top, smooth)
            }
            "takeScrolled" => fn take_scrolled(scope, args, dom) { Ok(Ids(dom.take_scrolled())) }
            "imageState" => fn image_state(scope, args, dom) { let id = id(scope, &args, 0); dom.image_state(id).map(|s| Floats(s.to_vec())) }
            "takeLoaded" => fn take_loaded(scope, args, dom) { Ok(Ids(dom.take_loaded())) }
            "takeAnimationEvents" => fn take_animation_events(scope, args, dom) { Ok(dom.take_animation_events()) }
            "takeFrame" => fn take_frame(scope, args, dom) { let wanted = arg_bool(scope, &args, 0); Ok(dom.take_frame(wanted)) }
            "sheetState" => fn sheet_state(scope, args, dom) { let id = id(scope, &args, 0); dom.sheet_state(id).map(f64::from) }
            "sheetUrl" => fn sheet_url(scope, args, dom) { let id = id(scope, &args, 0); dom.sheet_url(id) }
            "sheetOpaque" => fn sheet_opaque(scope, args, dom) { let id = id(scope, &args, 0); dom.sheet_opaque(id) }
            "sheetSerial" => fn sheet_serial(scope, args, dom) { let id = id(scope, &args, 0); dom.sheet_serial(id).map(|n| n.map_or(-1.0, f64::from)) }
            "canvas" => fn canvas(scope, args, dom) {
                let id = id(scope, &args, 0);
                with_bytes(scope, &args, 1, |commands| dom.canvas(id, commands)).unwrap_or_else(|| dom.canvas(id, &[]))
            }
            "measureText" => fn measure_text(scope, args, dom) {
                let id = id(scope, &args, 0); text!(font = scope, args, 1); text!(text = scope, args, 2);
                let (letter, word, units) = (f(scope, &args, 3), f(scope, &args, 4), arg_u32(scope, &args, 5) as u8);
                dom.measure_text_spaced(id, &font, &text, letter, word, units).map(|m| Floats(vec![
                    m.width,
                    m.actual_bounding_box_left,
                    m.actual_bounding_box_right,
                    m.actual_bounding_box_ascent,
                    m.actual_bounding_box_descent,
                    m.font_bounding_box_ascent,
                    m.font_bounding_box_descent,
                ]))
            }
            "toDataURL" => fn to_data_url(scope, args, dom) {
                let id = id(scope, &args, 0); text!(kind = scope, args, 1);
                dom.to_data_url(id, &kind)
            }
            "getImageData" => fn get_image_data(scope, args, dom) {
                let (id, x, y, w, h) = (id(scope, &args, 0), f(scope, &args, 1), f(scope, &args, 2), f(scope, &args, 3), f(scope, &args, 4));
                dom.get_image_data(id, x, y, w, h)
            }
            "capture" => fn capture(scope, args, dom) {
                let id = id(scope, &args, 0);
                let scale = f(scope, &args, 1);
                dom.capture(id, if scale.is_finite() && scale > 0.0 { scale } else { 1.0 })
            }
            "setPanel" => fn set_panel(scope, args, dom) {
                let (id, x, y, w, h) = (id(scope, &args, 0), f(scope, &args, 1), f(scope, &args, 2), f(scope, &args, 3), f(scope, &args, 4));
                dom.set_panel(id, (w > 0.0 && h > 0.0).then_some([x, y, w, h]))
            }
            "setImeFloat" => fn set_ime_float(scope, args, dom) {
                let (id, x, y, w, h) = (id(scope, &args, 0), f(scope, &args, 1), f(scope, &args, 2), f(scope, &args, 3), f(scope, &args, 4));
                dom.set_ime_float(id, (w > 0.0 && h > 0.0).then_some([x, y, w, h]))
            }
            "highlight" => fn highlight(scope, args, dom) {
                let id = id(scope, &args, 0);
                if crate::runtime::dev_mode() { dom.highlight(id) } else { Ok(()) }
            }
            "unpin" => fn unpin(scope, args, dom) { let id = id(scope, &args, 0); dom.unpin(id) }
            "pinnedIn" => fn pinned_in(scope, args, dom) { let id = id(scope, &args, 0); dom.pinned_in(id).map(Ids) }
            "commit" => fn commit(scope, args, dom) { dom.commit(); Ok(()) }
            "semantics" => fn semantics(scope, args, dom) {
                let (id, limit, offscreen, invisible) = (id(scope, &args, 0), f(scope, &args, 1), arg_bool(scope, &args, 2), arg_bool(scope, &args, 3));
                dom.semantics(id, if limit.is_finite() && limit >= 1.0 { limit as u32 } else { 600 }, offscreen, invisible)
            }
            "stats" => fn stats(scope, args, dom) {
                let stats = dom.stats();
                if arg_bool(scope, &args, 0) {
                    dom.reset_timings();
                }
                Ok(stats)
            }
            "resize" => fn resize(scope, args, dom) {
                let (w, h, scale) = (f(scope, &args, 0) as u32, f(scope, &args, 1) as u32, f(scope, &args, 2) as f32);
                dom.resize(w, h, scale);
                Ok(())
            }
            "setDark" => fn set_dark(scope, args, dom) {
                dom.set_dark(arg_bool(scope, &args, 0));
                Ok(())
            }
            "setAccent" => fn set_accent(scope, args, dom) {
                dom.set_accent(&arg_string(scope, &args, 0));
                Ok(())
            }
            "setReducedMotion" => fn set_reduced_motion(scope, args, dom) {
                dom.set_reduced_motion(arg_bool(scope, &args, 0));
                Ok(())
            }
            "setGlass" => fn set_glass(scope, args, dom) {
                let (level, reduced) = (arg_u32(scope, &args, 0), arg_bool(scope, &args, 1));
                dom.set_glass(level, reduced);
                Ok(())
            }
        }
    };
}

pub(crate) use dom_natives;
