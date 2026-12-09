use super::*;

impl Dom {
    pub fn value(&self, id: u32) -> Result<String> {
        self.on(id, |e, n| e.value(n))
    }

    pub fn set_value(&self, id: u32, value: &str) -> Result<()> {
        self.edit(id, |e, n| e.set_value(id, n, value)).flatten()
    }

    pub fn checked(&self, id: u32) -> Result<bool> {
        self.on(id, |e, n| e.checked(n))
    }

    pub fn set_checked(&self, id: u32, checked: bool) -> Result<()> {
        self.edit(id, |e, n| e.set_checked(n, checked))
    }

    pub fn selected_index(&self, id: u32) -> Result<i32> {
        self.on(id, |e, n| e.selected_index(n))
    }

    pub fn set_selected_index(&self, id: u32, index: i32) -> Result<()> {
        self.edit(id, |e, node| e.set_selected_index(node, index))
    }

    pub fn options(&self, id: u32) -> Result<Vec<u32>> {
        self.read(|e| {
            let node = e.n(id)?;
            let options = e.options(node);
            Ok(e.outs(options))
        })
    }

    pub fn option_selected(&self, id: u32) -> Result<bool> {
        self.on(id, |e, n| e.selectedness(n))
    }

    pub fn set_option_selected(&self, id: u32, selected: bool) -> Result<()> {
        self.edit(id, |e, n| e.set_option_selected(n, selected))
    }

    pub fn reset_select(&self, id: u32) -> Result<()> {
        self.edit(id, |e, n| e.reset_select(n))
    }

    pub fn list_box_option_at(&self, id: u32, x: f64, y: f64) -> Result<i32> {
        self.on(id, |e, n| e.list_box_option_at(n, x, y))
    }

    pub fn open_picker(&self, id: u32) -> Result<bool> {
        self.write(|e| {
            let node = e.n(id)?;
            Ok(e.open_picker(node))
        })
    }

    pub fn close_picker(&self) {
        let _ = self.update(|e| e.close_picker());
    }

    pub fn picker_state(&self) -> [f64; 3] {
        self.read(|e| Ok(e.picker_state())).unwrap_or([-1.0, -1.0, 0.0])
    }

    pub fn picker_option_at(&self, x: f64, y: f64) -> i32 {
        self.read(|e| Ok(e.picker_option_at(x, y))).unwrap_or(-2)
    }

    pub fn picker_option_rect(&self, id: u32) -> Result<Option<Quad>> {
        self.on(id, |e, option| {
            let select = e.owner_select(option)?;
            e.picker_rects(select).into_iter().find(|(o, _)| *o == option).map(|(_, r)| quad(r))
        })
    }

    pub fn set_picker_active(&self, option: i32) {
        let _ = self.update(|e| e.set_picker_active(option));
    }

    pub fn set_selection_range(&self, id: u32, start: u32, end: u32) -> Result<()> {
        self.edit(id, |e, n| e.set_selection_range(n, start, end))
    }

    pub fn set_focus(&self, id: u32, visible: bool) -> Result<()> {
        self.write(|e| e.maybe(id).map(|n| e.set_focus(n, visible)))
    }

    pub fn set_open_state(&self, id: u32, modal: bool, open: bool) -> Result<()> {
        self.write(|e| {
            let node = e.n(id)?;
            let state = if modal { ElementState::MODAL } else { ElementState::POPOVER_OPEN };
            e.doc.change_state(node, |n| {
                if let Some(data) = n.element_data_mut() {
                    data.element_state.set(state, open);
                }
            });
            Ok(())
        })
    }

    pub fn set_active(&self, id: u32) -> Result<()> {
        self.write(|e| e.maybe(id).map(|n| e.set_active(n)))
    }

    pub fn set_selection(&self, anchor: u32, anchor_offset: u32, focus: u32, focus_offset: u32) -> Result<()> {
        self.write(|e| {
            if anchor == NONE || focus == NONE {
                e.doc.clear_text_selection();
                return Ok(());
            }
            let (anchor, focus) = (e.n(anchor)?, e.n(focus)?);
            e.set_selection(anchor, anchor_offset, focus, focus_offset);
            Ok(())
        })
    }

    pub fn rect(&self, id: u32) -> Result<Quad> {
        self.on(id, |e, n| {
            let rect = Geometry { doc: e.resolved() }.client_rect(n);
            e.option_row(n).or_else(|| e.svg_rect(n)).or(rect).map_or([0.0; 4], quad)
        })
    }

    pub fn layout_rect(&self, id: u32) -> Result<Quad> {
        self.on(id, |e, n| e.resolved().get_client_bounding_rect(n).map_or([0.0; 4], |r| quad(r.into())))
    }

    pub fn svg_bbox(&self, id: u32) -> Result<Option<Quad>> {
        self.on(id, |e, n| {
            e.resolved();
            e.doc.svg_bbox(n).map(|b| b.map(f64::from))
        })
    }

    pub fn client_rects(&self, id: u32) -> Result<Vec<Quad>> {
        self.on(id, |e, node| {
            e.resolved();
            if let Some(row) = e.option_row(node).or_else(|| e.svg_rect(node)) {
                return vec![quad(row)];
            }
            let Some(geometry) = shown(&e.doc, node) else { return Vec::new() };
            geometry.doc.node_client_rects(node).into_iter().map(|r| quad(geometry.map(node, r.into()))).collect()
        })
    }

    pub fn metrics(&self, id: u32) -> Result<Option<Metrics>> {
        self.on(id, Engine::dom_metrics)
    }

    pub fn frame_size(&self, id: u32) -> Result<(u32, u32, f64)> {
        self.on(id, |e, node| Geometry { doc: e.laid_out() }.frame_size(node))
    }

    pub fn nest(&self, id: u32, render: crate::render::RenderHandle, page: Arc<crate::model::Inbox>, size: (u32, u32, f64)) -> Result<crate::render::Nesting> {
        let shown = render.clone();
        let serial = self.shared.call(&self.wake, |e| {
            e.n(id)?;
            Ok(e.nested.add(id, render, page, size))
        })?;
        let nesting = crate::render::Nesting::new(id, serial, &self.shared, self.wake.clone());
        shown.set_waker(nesting.waker());
        shown.on_cursor(nesting.cursor_listener());
        Ok(nesting)
    }

    pub fn frame_point(&self, id: u32, x: f64, y: f64) -> Result<Option<(f64, f64)>> {
        self.on(id, |e, node| Geometry { doc: e.laid_out() }.frame_point(node, x, y))
    }

    pub fn hit_test(&self, x: f64, y: f64) -> Option<u32> {
        self.read(|e| {
            let hit = e.laid_out().element_from_point(x as f32, y as f32);
            let Some(node) = hit.and_then(|n| e.element_of(n)) else { return Ok(None) };
            let node = e.svg_target(node, x, y).unwrap_or_else(|| e.hit_option(node, x, y));
            Ok(Some(e.ids.id_of(node)))
        })
        .ok()
        .flatten()
    }

    pub fn render_report(&self) -> Result<String> {
        self.read(|e| Ok(e.render_report()))
    }

    pub fn scrollbar_at(&self) -> Option<[f64; 3]> {
        self.read(|e| {
            let Some(bar) = e.doc.hovered_scrollbar() else { return Ok(None) };
            let Some(ratio) = e.doc.get_node(bar.node_id).map(|n| n.scrollbar_drag_ratio(bar.axis)) else { return Ok(None) };
            let axis = match bar.axis {
                acdom::taffy::AbsoluteAxis::Horizontal => 0.0,
                acdom::taffy::AbsoluteAxis::Vertical => 1.0,
            };
            Ok(Some([f64::from(e.ids.id_of(bar.node_id)), axis, ratio]))
        })
        .ok()
        .flatten()
    }

    pub fn hit_test_all(&self, x: f64, y: f64) -> Vec<u32> {
        self.read(|e| {
            let hits = e.laid_out().elements_from_point(x as f32, y as f32);
            let mut nodes: Vec<NodeId> = Vec::new();
            for hit in hits {
                if let Some(node) = e.element_of(hit)
                    && !nodes.contains(&node)
                {
                    if let Some(inner) = e.svg_target(node, x, y) {
                        nodes.extend(e.ancestors(inner).into_iter().take_while(|&n| n != node));
                    }
                    let option = e.hit_option(node, x, y);
                    if option != node {
                        nodes.push(option);
                    }
                    nodes.push(node);
                }
            }
            Ok(e.outs(nodes))
        })
        .unwrap_or_default()
    }

    pub fn computed_style(&self, id: u32, pseudo: &str, property: &str) -> Result<String> {
        self.on(id, |e, node| {
            e.resolved();
            e.styled(node, pseudo).map(|n| e.doc.resolved_style_value(n, property)).unwrap_or_default()
        })
    }

    pub fn css_supports(&self, condition: &str) -> Result<bool> {
        self.read(|e| Ok(e.doc.css_supports_condition(condition)))
    }

    pub fn css_property_supported(&self, name: &str) -> bool {
        acdom::css_property_is_supported(name)
    }

    pub fn inline_style_edit(&self, id: u32, edits: &[String]) -> Result<Option<String>> {
        let edits: Vec<acdom::InlineEdit<'_>> =
            edits.as_chunks::<3>().0.iter().map(|[name, value, important]| acdom::InlineEdit::Set(name, value, important == "1")).collect();
        self.write(|e| {
            let node = e.n(id)?;
            Ok(e.doc.edit_inline_style(node, &edits))
        })
    }

    pub fn inline_style_text(&self, id: u32, text: &str) -> Result<Option<String>> {
        self.write(|e| {
            let node = e.n(id)?;
            Ok(e.doc.edit_inline_style(node, &[acdom::InlineEdit::Text(text)]))
        })
    }

    pub fn style_text(&self, text: &str) -> String {
        acdom::acss::style_attr_serialize(text)
    }

    pub fn style_names(&self, text: &str) -> Vec<String> {
        acdom::acss::style_attr_property_names(text)
    }

    pub fn style_get(&self, text: &str, name: &str) -> String {
        acdom::acss::style_attr_get_property(text, name)
    }

    pub fn style_priority(&self, text: &str, name: &str) -> bool {
        acdom::acss::style_attr_property_priority(text, name)
    }

    pub fn style_set(&self, text: &str, name: &str, value: &str, important: bool) -> Option<String> {
        acdom::acss::style_attr_set_property(text, name, value, important)
    }

    pub fn css_supports_declaration(&self, property: &str, value: &str) -> Result<bool> {
        self.read(|e| Ok(e.doc.css_supports_declaration(property, value)))
    }

    pub fn css_register_property(&self, name: &str, syntax: &str, inherits: bool, initial: Option<&str>) -> Result<u32> {
        use acdom::acss::properties::registry::RegisterError;
        self.write(|e| {
            Ok(match e.doc.register_custom_property(name, syntax, inherits, initial) {
                Ok(()) => 0,
                Err(RegisterError::Syntax) => 1,
                Err(RegisterError::AlreadyRegistered) => 2,
                Err(RegisterError::TooMany) => 3,
            })
        })
    }

    /// CSS Font Loading: whether `bytes` hold a font (the `FontFace` constructor's parse)
    pub fn font_face_valid(&self, bytes: &[u8]) -> bool {
        acdom::font_face_bytes_valid(bytes)
    }

    /// CSS Font Loading: the face `key` of `family` from `bytes` joins the document's fonts
    /// (`document.fonts.add`); false when `bytes` hold no font
    pub fn font_face_add(&self, key: u32, bytes: &[u8], family: &str, descriptors: acdom::FaceDescriptors) -> Result<bool> {
        self.write(|e| Ok(e.doc.register_font_face(u64::from(key), bytes, family, descriptors)))
    }

    /// CSS Font Loading: the face `key` leaves the document's fonts (`document.fonts.delete` / `clear`)
    pub fn font_face_remove(&self, key: u32) -> Result<()> {
        self.write(|e| {
            e.doc.unregister_font_face(u64::from(key));
            Ok(())
        })
    }

    pub fn computed_style_all(&self, id: u32, pseudo: &str) -> Result<Vec<String>> {
        self.on(id, |e, node| {
            e.resolved();
            let Some(target) = e.styled(node, pseudo) else { return Vec::new() };
            acdom::resolved_style_property_names().iter().flat_map(|&name| [name.to_owned(), e.doc.resolved_style_value(target, name)]).collect()
        })
    }

    pub fn caret_rect(&self, id: u32, offset: u32) -> Result<Quad> {
        self.on(id, |e, n| Caret { doc: e.resolved() }.rect(n, offset).map_or([0.0; 4], quad))
    }

    pub fn caret_from_point(&self, x: f64, y: f64) -> Option<CaretPosition> {
        self.read(|e| {
            let found = Caret { doc: e.resolved() }.position_at(x as f32, y as f32);
            Ok(found.map(|(node, offset)| CaretPosition { node: e.ids.id_of(node), offset }))
        })
        .ok()
        .flatten()
    }

    pub fn text_rects(&self, id: u32, start: u32, end: u32) -> Result<Vec<Quad>> {
        self.on(id, |e, n| Caret { doc: e.resolved() }.text_rects(n, start, end).map(|rects| rects.into_iter().map(quad).collect()).unwrap_or_default())
    }

    pub fn match_media(&self, query: &str) -> bool {
        self.read(|e| Ok(e.match_media(query))).unwrap_or(false)
    }

    pub fn scroll_to(&self, id: u32, left: f64, top: f64, smooth: bool) -> Result<()> {
        self.write(|e| e.n(id).map(|n| e.scroll_to(n, left, top, smooth)))
    }

    pub fn take_scrolled(&self) -> Vec<u32> {
        self.read(|e| Ok(e.take_scrolled())).unwrap_or_default()
    }

    pub fn image_state(&self, id: u32) -> Result<[f64; 3]> {
        self.on(id, |e, node| {
            e.settle_loads();
            let (width, height, state, _) = Engine::image(&e.doc, node);
            let state = if state == NO_SRC { FAILED } else { state };
            [width, height, f64::from(state)]
        })
    }

    pub fn take_loaded(&self) -> Vec<u32> {
        self.read(|e| Ok(e.take_loaded())).unwrap_or_default()
    }

    /// The page listens for CSS animation and transition events: from now on new ones wake it and are
    /// no longer dropped when the engine keeps too many
    pub fn want_animation_events(&self) -> Result<()> {
        self.read(|e| {
            e.animation_events_wanted = true;
            Ok(())
        })
    }

    pub fn wake_page_with(&self, wake: Box<dyn Fn() + Send>) -> Result<()> {
        self.read(|e| {
            e.page_waker = Some(wake);
            Ok(())
        })
    }

    pub fn take_animation_events(&self) -> AnimationEvents {
        self.read(|e| Ok(e.take_animation_events())).unwrap_or_default()
    }

    pub fn take_frame(&self, animation_events: bool) -> FrameTake {
        self.read(|e| {
            e.page_framed = true;
            Ok(FrameTake {
                scrolled: e.take_scrolled(),
                loaded: e.take_loaded(),
                animation: match animation_events {
                    true => Some(e.take_animation_events()),
                    false => {
                        e.drop_animation_events();
                        None
                    }
                },
                regions: e.take_drag_regions(),
            })
        })
        .unwrap_or_default()
    }

    pub fn sheet_state(&self, id: u32) -> Result<u8> {
        self.on(id, |e, node| {
            e.settle_loads();
            match e.doc.stylesheet_load(node) {
                Some(acdom::net::SheetLoadState::Loading) => LOADING,
                Some(acdom::net::SheetLoadState::Loaded) => LOADED,
                Some(acdom::net::SheetLoadState::Failed) => FAILED,
                None => NO_SRC,
            }
        })
    }

    pub fn sheet_url(&self, id: u32) -> Result<Option<String>> {
        self.on(id, |e, node| e.doc.stylesheet_source(node).map(|(url, _, _)| url.to_owned()))
    }

    pub fn sheet_opaque(&self, id: u32) -> Result<bool> {
        self.on(id, |e, node| e.doc.stylesheet_source(node).is_some_and(|(_, opaque, _)| opaque))
    }

    pub fn sheet_serial(&self, id: u32) -> Result<Option<u32>> {
        self.on(id, |e, node| e.doc.stylesheet_source(node).map(|(_, _, request)| request as u32))
    }

    pub fn canvas(&self, id: u32, commands: &[u8]) -> Result<()> {
        self.write_paint(id, |e| {
            e.n(id)?;
            e.tree().canvas(id, commands).map_err(|err| fail("InvalidStateError", err))
        })
    }

    pub fn canvas_image(&self, id: u32, image: Option<peniko::ImageData>) -> Result<()> {
        self.write_paint(id, |e| {
            e.n(id)?;
            e.tree().canvas_image(id, image).map_err(|err| fail("InvalidStateError", err))
        })
    }

    pub(crate) fn canvas_frame(&self, frame: crate::render::CanvasFrame) -> Result<()> {
        let id = frame.placeholder;
        self.write_paint(id, |e| {
            e.n(id)?;
            e.tree().canvas_frame(frame).map_err(|err| fail("InvalidStateError", err))
        })
    }

    pub fn video_image(&self, id: u32, image: Option<peniko::ImageData>, foreign: bool) -> Result<()> {
        self.touched();
        self.shared.script_call(&self.wake, |engine| {
            engine.uncommitted = true;
            let (stale, dirty) = (engine.stale, engine.dirty);
            let resized = engine.n(id).and_then(|_| engine.tree().video_image(id, image, foreign).map_err(|err| fail("InvalidStateError", err)));
            let shown = engine.ids.node(id).is_ok_and(|n| engine.connected(n));
            engine.stale = stale || (shown && matches!(resized, Ok(true)));
            engine.dirty = dirty || shown;
            resized.map(|_| ())
        })
    }

    pub fn image_pixels(&self, id: u32) -> Result<Option<crate::render::Pixels>> {
        self.on(id, |e, node| e.image_pixels(id, node)).flatten()
    }

    pub fn measure_text(&self, id: u32, font: &str, text: &str) -> Result<TextMetrics> {
        self.measure_text_spaced(id, font, text, 0.0, 0.0, 0)
    }

    /// `measureText` with the context's `letterSpacing` / `wordSpacing`: lengths in canvas pixels,
    /// or in `em` when bit 1 (letter) / bit 2 (word) of `units` is set.
    pub fn measure_text_spaced(&self, id: u32, font: &str, text: &str, letter: f64, word: f64, units: u8) -> Result<TextMetrics> {
        let spacing = Spacing::new(letter, word, units);
        self.on(id, |e, _| Canvas::measure(&mut e.doc, font, text, spacing))
    }

    pub(crate) fn font_context(&self) -> Option<std::sync::Arc<std::sync::Mutex<acdom::FontContext>>> {
        self.read(|e| Ok(e.doc.font_context())).ok()
    }

    pub fn to_data_url(&self, id: u32, kind: &str, quality: f64) -> Result<String> {
        self.on(id, |e, node| e.with_canvas(id, node, |c| c.data_url(kind, quality))).flatten()
    }

    pub fn origin_clean(&self, id: u32) -> Result<bool> {
        self.on(id, |e, _| !e.ids.foreign.contains(&id))
    }

    pub fn get_image_data(&self, id: u32, x: f64, y: f64, width: f64, height: f64) -> Result<Vec<u8>> {
        self.on(id, |e, node| e.with_canvas(id, node, |c| c.read(x, y, width, height)).flatten()).flatten()
    }

    pub fn capture(&self, id: u32, scale: f64) -> Result<Option<Capture>> {
        self.on(id, |e, n| Capture::of(e.resolved(), n, scale))
    }

    pub fn set_panel(&self, id: u32, rect: Option<[f64; 4]>) -> Result<()> {
        self.write(|e| e.n(id).map(|n| e.set_panel(n, id, rect)))
    }

    pub fn pin(&self, id: u32) -> Result<()> {
        self.on(id, |e, n| e.ids.pin(n, true))
    }

    pub fn unpin(&self, id: u32) -> Result<()> {
        self.touched();
        self.on(id, |e, n| {
            e.ids.pin(n, false);
            e.ids.unpinned.push(n);
        })
    }

    pub fn pinned_in(&self, root: u32) -> Result<Vec<u32>> {
        self.on(root, |e, root| e.subtree(root).into_iter().filter(|&n| e.ids.pinned(n)).filter_map(|n| e.ids.handle(n)).collect())
    }

    pub fn input(&self, trace: crate::log::Trace) {
        _ = self.read(|e| {
            e.input = crate::log::Trace::earliest(e.input, Some(trace));
            Ok(())
        });
    }

    pub fn commit(&self) {
        self.shared.tasks.fetch_add(1, Ordering::AcqRel);
        if !self.shared.touched.swap(false, Ordering::Relaxed) && self.shared.commits.load(Ordering::Relaxed) != 0 {
            return;
        }
        let committed = self.read(|e| {
            let mut candidates = std::mem::take(&mut e.ids.fresh);
            candidates.append(&mut e.ids.unpinned);
            e.collect(&candidates);
            let changed = std::mem::take(&mut e.uncommitted);
            self.shared.requeue(std::mem::take(&mut e.held), &self.wake);
            let now = crate::log::now_ms();
            if !changed && e.committed != 0 {
                e.input = e.input.filter(|t| now - t.input < INPUT_TTL_MS);
                return Ok(false);
            }
            let seq = self.shared.commits.fetch_add(1, Ordering::Relaxed) + 1;
            e.committed = e.committed.max(seq);
            e.trace = crate::log::Trace::earliest(
                e.trace,
                e.input.take().filter(|t| now - t.input < INPUT_TTL_MS).map(|t| crate::log::Trace { committed: now, ..t }),
            );
            e.want_present = true;
            Ok(true)
        });
        if committed.unwrap_or(false) {
            _ = self.wake.send(());
        }
    }

    pub fn stats(&self) -> Stats {
        self.read(|e| Ok(e.stats())).unwrap_or_default()
    }

    pub fn reset_timings(&self) {
        _ = self.read(|e| {
            e.reset_timings();
            Ok(())
        });
    }

    pub fn describe(&self, id: u32) -> Result<(NodeType, Ns, bool, String, u32)> {
        self.on(id, |e, node| {
            let node_type = e.kind(node);
            let (namespace, local_name) = match node_type {
                NodeType::Element => match e.doc.get_node(node).and_then(|n| n.element_data()) {
                    Some(data) => (ns_of(&data.name), data.name.local.to_string()),
                    None => (Ns::Html, String::new()),
                },
                NodeType::Document => match e.ids.documents.get(&node) {
                    Some(info) => (Ns::Html, info.interface.to_owned()),
                    None => (Ns::Html, String::new()),
                },
                _ => (Ns::Html, String::new()),
            };
            let connected = e.connected(node);
            let root = e.tree_root(node);
            let root = e.ids.id_of(root);
            e.ids.pin(node, true);
            (node_type, namespace, connected, local_name, root)
        })
    }

    pub fn tree_roots(&self, ids: &[u32]) -> Result<Vec<u32>> {
        self.read(|e| {
            Ok(ids
                .iter()
                .map(|&id| match e.n(id) {
                    Ok(node) => {
                        let root = e.tree_root(node);
                        e.ids.id_of(root)
                    }
                    Err(_) => NONE,
                })
                .collect())
        })
    }

    pub fn parse_inert(&self, html: &str, url: &str) -> Result<u32> {
        self.create(|e| {
            let holder = e.new_fragment();
            e.ids.documents.insert(holder, DocumentInfo::new("html", "text/html", url));
            let parsed = {
                let mut tree = e.tree();
                crate::render::parse::document(&mut tree.m, holder, html)
            };
            e.adopt(parsed);
            e.adopt_into(holder, Some(holder));
            e.register(holder);
            Ok(holder)
        })
    }

    pub fn parse_color(&self, color: &str) -> Option<[f64; 4]> {
        self.read(|e| Ok(e.parse_color(color))).ok().flatten()
    }

    pub fn sheet_rule_count(&self, id: u32) -> Result<Option<u32>> {
        self.read(|e| {
            let node = readable_sheet(e, id)?;
            Ok(e.connected(node).then(|| e.doc.stylesheet_rule_count(node, &[])).flatten().map(|n| n as u32))
        })
    }

    pub fn sheet_rule(&self, id: u32, index: u32) -> Result<String> {
        self.read(|e| {
            e.doc
                .stylesheet_rule_info(readable_sheet(e, id)?, &[index as usize])
                .map(|info| info.css_text)
                .ok_or_else(|| fail("IndexSizeError", format!("no rule {index}")))
        })
    }

    pub fn sheet_font_faces(&self, id: u32) -> Result<Vec<String>> {
        self.on(id, |e, node| {
            let mut faces = Vec::new();
            if e.connected(node) {
                font_faces_at(&e.doc, node, &mut Vec::new(), &mut faces);
            }
            faces
        })
    }

    pub fn sheet_insert_rule(&self, id: u32, rule: &str, index: u32) -> Result<u32> {
        self.write(|e| {
            e.doc
                .stylesheet_insert_rule(readable_sheet(e, id)?, &[], rule, index as usize)
                .map(|at| at as u32)
                .map_err(|err| fail(err.dom_exception_name(), format!("cannot insert '{rule}' at {index}")))
        })
    }

    pub fn sheet_disabled(&self, id: u32) -> Result<bool> {
        self.on(id, |e, node| e.doc.stylesheet_disabled(node))
    }

    pub fn set_sheet_disabled(&self, id: u32, disabled: bool) -> Result<()> {
        self.write(|e| {
            let node = e.n(id)?;
            e.doc.set_stylesheet_disabled(node, disabled);
            Ok(())
        })
    }

    pub fn sheet_delete_rule(&self, id: u32, index: u32) -> Result<()> {
        self.write(|e| {
            e.doc
                .stylesheet_delete_rule(readable_sheet(e, id)?, &[], index as usize)
                .map_err(|err| fail(err.dom_exception_name(), format!("cannot delete rule {index}")))
        })
    }

    pub fn constructed_sheet(&self, key: u32, text: &str, media: &str, disabled: bool, base_url: Option<&str>) -> Result<()> {
        self.update(|e| e.doc.set_constructed_sheet(key, text, media, disabled, base_url))
    }

    pub fn drop_constructed_sheet(&self, key: u32) -> Result<()> {
        self.update(|e| e.doc.drop_constructed_sheet(key))
    }

    pub fn adopt_sheets(&self, root: u32, keys: &[u32]) -> Result<()> {
        self.write(|e| {
            let tree = e.adopting_tree(root)?;
            e.doc.set_adopted_sheets(tree, keys);
            Ok(())
        })
    }

    pub fn adopted_sheets(&self, root: u32) -> Result<Vec<u32>> {
        self.read(|e| {
            let tree = e.adopting_tree(root)?;
            Ok(e.doc.adopted_sheet_keys(tree))
        })
    }
}

fn readable_sheet(e: &Engine, id: u32) -> Result<NodeId> {
    let node = e.n(id)?;
    match e.doc.stylesheet_source(node) {
        Some((_, true, _)) => Err(fail("SecurityError", "the rules of a style sheet of another origin cannot be read or changed")),
        _ => Ok(node),
    }
}

const FACE_DESCRIPTORS: [&str; 12] = [
    "font-family",
    "font-style",
    "font-weight",
    "font-stretch",
    "font-display",
    "unicode-range",
    "font-feature-settings",
    "font-variation-settings",
    "ascent-override",
    "descent-override",
    "line-gap-override",
    "size-adjust",
];

fn described_face(rule: &str) -> String {
    let body = rule.find('{').zip(rule.rfind('}')).filter(|(open, close)| open < close).map_or("", |(open, close)| &rule[open + 1..close]);
    let kept: String = declarations(body)
        .into_iter()
        .map(str::trim)
        .filter(|declaration| declaration.split_once(':').is_some_and(|(name, _)| FACE_DESCRIPTORS.contains(&name.trim().to_ascii_lowercase().as_str())))
        .map(|declaration| format!("{declaration}; "))
        .collect();
    format!("@font-face {{ {kept}}}")
}

fn declarations(body: &str) -> Vec<&str> {
    let (mut pieces, mut start, mut depth, mut quote, mut escaped) = (Vec::new(), 0, 0i32, None, false);
    for (at, c) in body.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match (quote, c) {
            (_, '\\') => escaped = true,
            (Some(open), c) if c == open => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') => depth -= 1,
            (None, ';') if depth <= 0 => {
                pieces.push(&body[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    pieces.push(&body[start..]);
    pieces.retain(|piece| !piece.trim().is_empty());
    pieces
}

fn font_faces_at(doc: &BaseDocument, node: NodeId, path: &mut Vec<usize>, faces: &mut Vec<String>) {
    for index in 0..doc.stylesheet_rule_count(node, path).unwrap_or(0) {
        path.push(index);
        match doc.stylesheet_rule_info(node, path) {
            Some(info) if info.interface == "CSSFontFaceRule" => faces.push(described_face(&info.css_text)),
            Some(info) if info.has_style_sheet => font_faces_at(doc, node, path, faces),
            _ => {}
        }
        path.pop();
    }
}

#[cfg(test)]
mod tests {
    use crate::render::{Document, Options};

    #[test]
    fn the_rules_of_a_style_sheet_of_another_origin_never_leave_rust() {
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        let loader = crate::render::Loader::new(move |load| tx.lock().unwrap().send(load).unwrap());
        let doc = Document::new(400, 300, 1.0, &Options { loader: Some(loader), ..Options::default() }).unwrap();
        let dom = doc.dom();
        dom.parse_document(
            "<!doctype html><link id=far rel=stylesheet href='https://cdn.example/far.css'><link id=near rel=stylesheet href='https://cdn.example/near.css'>",
        )
        .unwrap();
        let mut loads: Vec<_> = (0..2).map(|_| rx.recv_timeout(std::time::Duration::from_secs(10)).expect("both sheets were asked for")).collect();
        loads.sort_by(|a, b| a.url.cmp(&b.url));
        let near = loads.pop().unwrap();
        let far = loads.pop().unwrap();
        far.finish_opaque(b"body { color: red } .J8PROBE { color: blue } @font-face { font-family: Probe; src: url('https://secret.example/J8PROBE;x.woff') format('woff'); font-weight: 700 }".to_vec());
        near.finish(Some(b"body { color: green }".to_vec()));
        let (far, near) = (dom.get_element_by_id("far"), dom.get_element_by_id("near"));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while [far, near].iter().any(|id| dom.sheet_state(*id).ok() != Some(super::LOADED)) {
            assert!(std::time::Instant::now() < deadline, "the sheets never arrived");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!((dom.sheet_opaque(far).ok(), dom.sheet_opaque(near).ok()), (Some(true), Some(false)));
        let refused = |result: Result<String, String>| result.is_err_and(|message| message.starts_with("SecurityError") && !message.contains("J8PROBE"));
        let text = |e: crate::render::Error| e.to_string();
        assert!(refused(dom.sheet_rule_count(far).map(|n| format!("{n:?}")).map_err(text)));
        assert!(refused(dom.sheet_rule(far, 1).map_err(text)));
        assert!(refused(dom.sheet_insert_rule(far, ".x { color: red }", 0).map(|n| n.to_string()).map_err(text)));
        assert!(refused(dom.sheet_delete_rule(far, 0).map(|()| String::new()).map_err(text)));
        let faces = dom.sheet_font_faces(far).unwrap_or_default();
        assert_eq!(faces.len(), 1, "{faces:?}");
        assert!(faces[0].contains("Probe") && faces[0].contains("700") && !faces[0].contains("J8PROBE") && !faces[0].contains("src"), "{faces:?}");
        assert_eq!(dom.sheet_rule_count(near).ok().flatten(), Some(1), "a sheet of the page's own reach stays readable");
        assert!(dom.sheet_rule(near, 0).is_ok_and(|rule| rule.contains("green")));
    }

    #[test]
    fn a_font_face_is_told_by_its_descriptors_alone() {
        assert_eq!(
            super::described_face(
                r#"@font-face { font-family: "a;b"; src: url(x;y.woff), url("z}.woff") format("woff"); FONT-WEIGHT: 100 900; unicode-range: U+0-7F; }"#
            ),
            r#"@font-face { font-family: "a;b"; FONT-WEIGHT: 100 900; unicode-range: U+0-7F; }"#
        );
        assert_eq!(super::described_face("@font-face { src: local(x) }"), "@font-face { }");
    }

    #[test]
    fn hit_testing_passes_through_an_inert_subtree_to_what_lies_under_it() {
        let doc = Document::new(400, 300, 1.0, &Options::default()).unwrap();
        let dom = doc.dom();
        dom.parse_document(
            "<!doctype html><style>body { margin: 0 } #under { display: block; width: 200px; height: 100px; border: 0 }
            #veil { position: absolute; left: 0; top: 0; width: 400px; height: 100px } #inside { display: block; height: 50px; pointer-events: auto !important }</style>
            <button id=under>Under</button><div id=veil inert><span id=inside>closing</span></div>",
        )
        .unwrap();
        let (under, veil, inside) = (dom.get_element_by_id("under"), dom.get_element_by_id("veil"), dom.get_element_by_id("inside"));
        let body = dom.query_selector(dom.document(), "body").unwrap();

        assert_eq!(dom.hit_test(10.0, 10.0), Some(under), "the inert veil and its child are passed through, even one asking for pointer events");
        assert_eq!(dom.hit_test(10.0, 75.0), Some(under));
        assert_eq!(dom.hit_test(300.0, 10.0), Some(body), "beside the button the point reaches the body");
        let all = dom.hit_test_all(10.0, 10.0);
        assert_eq!(all.first(), Some(&under), "{all:?}");
        assert!(!all.contains(&veil) && !all.contains(&inside), "{all:?}");

        dom.remove_attribute(veil, "inert").unwrap();
        assert_eq!(dom.hit_test(10.0, 10.0), Some(inside), "without inert the veil takes the point again");
        assert_eq!(dom.hit_test(10.0, 75.0), Some(veil));
        assert!(dom.hit_test_all(10.0, 10.0).starts_with(&[inside, veil]));

        dom.set_attribute(body, "inert", "").unwrap();
        let html = dom.query_selector(dom.document(), "html").unwrap();
        assert_eq!(dom.hit_test(10.0, 10.0), Some(html), "an inert body leaves only the root element to hit");
    }
}
