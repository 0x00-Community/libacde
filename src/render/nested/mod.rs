use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Weak};

use blitz_dom::BaseDocument;

use crate::gpu::PaintScene;
use crate::model::{Event, Inbox, Pacer};
use crate::render::geometry::Geometry;
use crate::render::tree::Ids;
use crate::render::{Cmd, RenderHandle, Shared};

pub struct Nesting {
    id: u32,
    serial: u64,
    parent: Weak<Shared>,
    wake: Sender<()>,
}

impl Nesting {
    pub(super) fn new(id: u32, serial: u64, parent: &Arc<Shared>, wake: Sender<()>) -> Self {
        Self { id, serial, parent: Arc::downgrade(parent), wake }
    }

    fn send(&self, cmd: Cmd) {
        if let Some(parent) = self.parent.upgrade() {
            parent.push(cmd, &self.wake);
        }
    }

    pub fn request_frame(&self) {
        self.send(Cmd::NestedFrame(self.id));
    }

    pub(super) fn cursor_listener(&self) -> crate::render::CursorListener {
        let (parent, wake, id) = (self.parent.clone(), self.wake.clone(), self.id);
        Box::new(move |cursor| {
            if let Some(parent) = parent.upgrade() {
                parent.push(Cmd::NestedCursor(id, cursor), &wake);
            }
        })
    }

    pub(super) fn waker(&self) -> crate::render::Waker {
        let (parent, wake) = (self.parent.clone(), self.wake.clone());
        Box::new(move || {
            if let Some(parent) = parent.upgrade() {
                parent.push(Cmd::Nested, &wake);
            }
        })
    }
}

impl Drop for Nesting {
    fn drop(&mut self) {
        self.send(Cmd::Unnest(self.id, self.serial));
    }
}

struct Child {
    serial: u64,
    render: RenderHandle,
    page: Arc<Inbox>,
    pacer: Pacer,
    size: (u32, u32, f64),
    hovered: bool,
    cursor: &'static str,
}

#[derive(Default)]
pub(crate) struct Nested {
    children: HashMap<u32, Child>,
    serial: u64,
}

impl Nested {
    pub(crate) fn add(&mut self, id: u32, render: RenderHandle, page: Arc<Inbox>, size: (u32, u32, f64)) -> u64 {
        self.serial += 1;
        let serial = self.serial;
        self.children.insert(id, Child { serial, render, page, pacer: Pacer::new(None), size, hovered: false, cursor: "default" });
        serial
    }

    pub(crate) fn remove(&mut self, id: u32, serial: u64, doc: &mut BaseDocument, ids: &Ids) {
        if self.children.get(&id).is_none_or(|child| child.serial != serial) {
            return;
        }
        self.children.remove(&id);
        if let Ok(node) = ids.node(id) {
            doc.set_canvas_picture(node, None);
        }
    }

    pub(crate) fn want_frame(&mut self, id: u32) {
        if let Some(child) = self.children.get_mut(&id) {
            child.pacer.want_frame = true;
        }
    }

    pub(crate) fn wants(&self) -> bool {
        self.children.values().any(|child| child.pacer.wants())
    }

    pub(crate) fn tick(&mut self) {
        for child in self.children.values_mut() {
            if let Some(now) = child.pacer.tick(&child.page) {
                child.render.tick(now);
            }
        }
    }

    pub(crate) fn pull(&mut self, doc: &mut BaseDocument, ids: &Ids) -> bool {
        let mut shown = false;
        for (id, child) in &mut self.children {
            let Some(frame) = child.render.frame().filter(|frame| frame.commit != 0) else { continue };
            child.pacer.animating = frame.animating;
            let Ok(node) = ids.node(*id) else { continue };
            let mut picture = crate::gpu::Scene::new();
            picture.append_scene(frame.whole(), kurbo::Affine::scale(1.0 / frame.scale));
            doc.set_canvas_picture(node, Some(Arc::new(picture)));
            shown = true;
        }
        shown
    }

    pub(crate) fn at(&self, doc: &BaseDocument, ids: &Ids, x: f64, y: f64) -> Option<(u32, f64, f64)> {
        let node = doc.hit(x as f32, y as f32)?.node_id;
        let id = ids.handle(node).filter(|id| self.children.contains_key(id))?;
        let geometry = Geometry { doc };
        let (x, y) = geometry.frame_point(node, x, y)?;
        let (width, height, _) = geometry.frame_size(node);
        ((0.0..f64::from(width)).contains(&x) && (0.0..f64::from(height)).contains(&y)).then_some((id, x, y))
    }

    pub(crate) fn hover(&mut self, over: Option<(u32, f64, f64)>, scale: f64) -> Option<&'static str> {
        let mut cursor = None;
        for (id, child) in &mut self.children {
            match over {
                Some((at, x, y)) if at == *id => {
                    child.hovered = true;
                    child.render.pointer((x * scale) as f32, (y * scale) as f32);
                    cursor = Some(child.cursor);
                }
                _ if child.hovered => {
                    child.hovered = false;
                    child.render.pointer(-1.0, -1.0);
                }
                _ => {}
            }
        }
        cursor
    }

    pub(crate) fn scroll(&self, (id, x, y): (u32, f64, f64), scale: f64, dx: f64, dy: f64) {
        if let Some(child) = self.children.get(&id) {
            child.render.scroll_at((x * scale) as f32, (y * scale) as f32, dx, dy);
        }
    }

    pub(crate) fn set_cursor(&mut self, id: u32, cursor: &'static str) -> Option<&'static str> {
        let child = self.children.get_mut(&id)?;
        child.cursor = cursor;
        child.hovered.then_some(cursor)
    }

    pub(crate) fn lay_out(&mut self, doc: &BaseDocument, ids: &Ids) {
        let geometry = Geometry { doc };
        for (id, child) in &mut self.children {
            let Ok(node) = ids.node(*id) else { continue };
            let size = geometry.frame_size(node);
            if size == child.size {
                continue;
            }
            child.size = size;
            let (width, height, scale) = size;
            child.page.push(Event { kind: "resize".into(), width: Some(width.into()), height: Some(height.into()), scale: Some(scale), ..Default::default() });
        }
    }
}
