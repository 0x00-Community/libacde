use std::sync::Arc;

use crate::host::platform::{Platform, Window};
use crate::model::{Event, Inbox, Waker};
use crate::render::{RenderHandle, SurfaceCommand};

pub(super) struct Embedding {
    pub(super) size: (u32, u32, f64),
    pub(super) depth: u32,
}

impl Platform for Embedding {
    fn claim(&self, _: u64, _: RenderHandle, _: u32, _: Option<String>) -> Result<Box<dyn Window>, String> {
        super::enter(self.depth);
        Ok(Box::new(FrameWindow { inbox: Arc::default(), size: self.size }))
    }
}

struct FrameWindow {
    inbox: Arc<Inbox>,
    size: (u32, u32, f64),
}

impl Window for FrameWindow {
    fn window(&self) -> u32 {
        0
    }

    fn content_offset(&self) -> (f64, f64) {
        (0.0, 0.0)
    }

    fn pump(&self) -> Vec<Event> {
        self.inbox.drain()
    }

    fn has_events(&self) -> bool {
        !self.inbox.is_empty()
    }

    fn set_waker(&self, waker: Option<Waker>) {
        self.inbox.set_waker(waker);
    }

    fn send(&self, _: SurfaceCommand) {}

    fn size(&self) -> Option<(u32, u32, f64)> {
        Some(self.size)
    }
}
