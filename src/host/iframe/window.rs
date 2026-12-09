use std::sync::Arc;

use crate::host::platform::{Platform, Window};
use crate::model::{Event, Inbox, Waker};
use crate::render::{Dom, Nesting, RenderHandle, SurfaceCommand};

pub(super) struct Embedding {
    pub(super) parent: Dom,
    pub(super) element: u32,
    pub(super) page: Arc<Inbox>,
    pub(super) size: (u32, u32, f64),
    pub(super) link: Arc<super::link::Link>,
}

impl Platform for Embedding {
    fn started(&self) {
        super::link::enter(self.link.clone());
    }

    fn claim(&self, _: u64, render: RenderHandle, _: crate::render::WindowFrame, _: Option<String>) -> Result<Box<dyn Window>, String> {
        let nesting = self.parent.nest(self.element, render, self.page.clone(), self.size).map_err(|e| e.to_string())?;
        Ok(Box::new(FrameWindow { inbox: self.page.clone(), nesting, size: self.size }))
    }
}

struct FrameWindow {
    inbox: Arc<Inbox>,
    nesting: Nesting,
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

    fn send(&self, command: SurfaceCommand) {
        if let SurfaceCommand::RequestFrame = command {
            self.nesting.request_frame();
        }
    }

    fn size(&self) -> Option<(u32, u32, f64)> {
        Some(self.size)
    }

    fn starts_drags(&self) -> bool {
        false
    }
}
