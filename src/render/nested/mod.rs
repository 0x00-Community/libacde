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
    parent: Weak<Shared>,
    wake: Sender<()>,
}

impl Nesting {
    pub(super) fn new(id: u32, parent: &Arc<Shared>, wake: Sender<()>) -> Self {
        Self { id, parent: Arc::downgrade(parent), wake }
    }

    fn send(&self, cmd: Cmd) {
        if let Some(parent) = self.parent.upgrade() {
            parent.push(cmd, &self.wake);
        }
    }

    pub fn request_frame(&self) {
        self.send(Cmd::NestedFrame(self.id));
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
        self.send(Cmd::Unnest(self.id));
    }
}

struct Child {
    render: RenderHandle,
    page: Arc<Inbox>,
    pacer: Pacer,
    size: (u32, u32, f64),
}

#[derive(Default)]
pub(crate) struct Nested {
    children: HashMap<u32, Child>,
}

impl Nested {
    pub(crate) fn add(&mut self, id: u32, render: RenderHandle, page: Arc<Inbox>, size: (u32, u32, f64)) {
        self.children.insert(id, Child { render, page, pacer: Pacer::new(None), size });
    }

    pub(crate) fn remove(&mut self, id: u32, doc: &mut BaseDocument, ids: &Ids) {
        if self.children.remove(&id).is_some()
            && let Ok(node) = ids.node(id)
        {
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
