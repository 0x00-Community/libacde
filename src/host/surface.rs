use std::collections::HashMap;

pub use crate::model::{Event, Waker};
pub use crate::render::DragImage;
use crate::render::{RenderHandle, SurfaceCommand as C};

pub struct Surface {
    window: Box<dyn crate::host::platform::Window>,
    drag: std::sync::Mutex<Option<crate::host::drags::Held>>,
}

pub struct PanelOpening {
    pub id: u32,
    pub token: u64,
    pub rect: [i32; 4],
    pub exclusive: bool,
    pub user_only: bool,
    pub popup: bool,
    pub parent: Option<u32>,
    pub kind: u32,
}

impl PanelOpening {
    pub const FLOATING: u32 = 1;
}

macro_rules! commands {
    ($($name:ident($($arg:ident: $t:ty),*) => $command:expr;)*) => {$(
        pub fn $name(&self, $($arg: $t),*) {
            self.window.send($command)
        }
    )*};
}

impl Surface {
    pub(crate) fn of(window: Box<dyn crate::host::platform::Window>) -> Self {
        Surface { window, drag: std::sync::Mutex::default() }
    }

    fn held_drag(&self) -> std::sync::MutexGuard<'_, Option<crate::host::drags::Held>> {
        self.drag.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn claim(
        platform: &crate::host::platform::Shared,
        token: u64,
        render: RenderHandle,
        frame: crate::render::WindowFrame,
        app: Option<String>,
    ) -> Result<Self, String> {
        platform.claim(token, render, frame, app).map(Surface::of)
    }

    pub fn minimizable(&self) -> bool {
        self.window.minimizable()
    }

    pub fn host_controls(&self) -> bool {
        self.window.host_controls()
    }

    pub fn size(&self) -> Option<(u32, u32, f64)> {
        self.window.size()
    }

    pub fn hosted(&self) -> bool {
        self.window.hosted()
    }

    pub fn pointer_lock(&self) -> bool {
        self.window.pointer_lock()
    }

    pub fn window(&self) -> u32 {
        self.window.window()
    }

    pub fn content_offset(&self) -> (f64, f64) {
        self.window.content_offset()
    }

    pub fn open_panel(&self, panel: PanelOpening) -> bool {
        let PanelOpening { id, token, rect, exclusive, user_only, popup, parent, kind } = panel;
        self.window.open_panel(C::OpenPanel { id, token, rect, exclusive, user_only, popup, parent, kind })
    }

    pub fn text_input(&self) -> bool {
        self.window.text_input()
    }

    pub fn pump(&self) -> Vec<Event> {
        let mut events = self.window.pump();
        for event in &mut events {
            if matches!(&*event.kind, "dragend" | "pointerup" | "pointercancel") {
                self.held_drag().take();
            }
            crate::host::drags::settle(event);
        }
        events
    }

    pub fn has_events(&self) -> bool {
        self.window.has_events()
    }

    pub fn set_waker(&self, waker: Option<Waker>) {
        self.window.set_waker(waker)
    }

    pub fn set_clipboard(&self, entries: Vec<crate::render::ClipboardEntry>, files: Vec<crate::runtime::Outgoing>) {
        self.window.set_clipboard_with_files(entries, files)
    }

    pub fn start_drag(&self, mut data: HashMap<String, String>, icon: Option<DragImage>, files: Vec<crate::runtime::Outgoing>) {
        if !data.is_empty() {
            crate::host::drags::tag(&mut data);
        }
        if self.window.starts_drags() && (!data.is_empty() || !files.is_empty()) {
            *self.held_drag() = Some(crate::host::drags::Held::start());
        }
        self.window.start_drag_with_files(data, icon, files)
    }

    pub fn clipboard_files(&self, reply: crate::host::platform::ClipboardFilesReply) {
        self.window.clipboard_files(reply)
    }

    commands! {
        request_frame() => C::RequestFrame;
        clipboard_types(reply: crate::render::ClipboardTypesReply) => C::ClipboardTypes(reply);
        read_clipboard(mime: String, reply: crate::render::ClipboardReadReply) => C::ReadClipboard { mime, reply };
        request_mode(mode: u32) => C::Mode(mode);
        request_state(state: u32) => C::State(state);
        set_grab_hint(rect: [i32; 4], edges: u32) => C::GrabHint(rect, edges);
        set_backdrop(rect: [i32; 4], effect: [f64; 5]) => C::Backdrop(rect, effect);
        request_activate() => C::Activate;
        request_grab(kind: u32, on: bool) => C::Grab(kind, on);
        lock_pointer(on: bool) => C::PointerLock(on);
        place_panel(id: u32, rect: [i32; 4], input: [i32; 4]) => C::PlacePanel { id, rect, input };
        close_panel(id: u32) => C::ClosePanel(id);
        reserve_panel(id: u32, edge: u32, thickness: f64) => C::ReservePanel { id, edge, thickness };
        set_double_click(action: u32) => C::DoubleClick(action);
        set_frame_theme(theme: crate::render::FrameTheme) => C::FrameTheme(theme);
        set_page_dark(dark: bool) => C::PageDark(dark);
        set_title(title: &str) => C::Title(title.to_owned());
        set_ime_area(rect: [f64; 4]) => C::ImeArea(rect);
        set_text_input(state: Option<crate::render::TextInput>) => C::TextInput(state);
        set_window_look(look: Option<crate::render::WindowLook>) => C::WindowLook(look);
        set_material(material: crate::render::WindowMaterial) => C::Material(material);
        set_bounds(bounds: [f64; 4]) => C::Bounds(bounds);
        set_size_limits(limits: [f64; 4]) => C::SizeLimits(limits);
        center() => C::Center;
        set_visible(visible: bool) => C::Visible(visible);
        set_frame(frame: crate::render::WindowFrame, controls: crate::render::WindowControls) => C::Frame(frame, controls);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    #[derive(Default)]
    struct Queue {
        events: Mutex<Vec<Event>>,
        nested: bool,
    }

    struct Queued(Arc<Queue>);

    impl crate::host::platform::Window for Queued {
        fn window(&self) -> u32 {
            1
        }

        fn content_offset(&self) -> (f64, f64) {
            (0.0, 0.0)
        }

        fn pump(&self) -> Vec<Event> {
            std::mem::take(&mut *self.0.events.lock().unwrap())
        }

        fn has_events(&self) -> bool {
            !self.0.events.lock().unwrap().is_empty()
        }

        fn set_waker(&self, _: Option<Waker>) {}

        fn send(&self, _: C) {}

        fn starts_drags(&self) -> bool {
            !self.0.nested
        }
    }

    fn surface(nested: bool) -> (Arc<Queue>, Surface) {
        let queue = Arc::new(Queue { nested, ..Queue::default() });
        (queue.clone(), Surface::of(Box::new(Queued(queue))))
    }

    fn data() -> HashMap<String, String> {
        HashMap::from([("text/plain".to_owned(), "x".to_owned())])
    }

    #[test]
    fn a_drag_is_held_until_its_window_reports_the_end_or_the_release() {
        for end in ["dragend", "pointerup", "pointercancel"] {
            let (queue, surface) = surface(false);
            surface.start_drag(data(), None, Vec::new());
            assert!(surface.held_drag().is_some());
            queue.events.lock().unwrap().push(Event::named("pointermove"));
            surface.pump();
            assert!(surface.held_drag().is_some(), "a move does not end the drag");
            queue.events.lock().unwrap().push(Event::named(end));
            surface.pump();
            assert!(surface.held_drag().is_none(), "{end} ends it");
        }
    }

    #[test]
    fn only_a_window_that_can_start_a_drag_holds_one() {
        let (_, frame) = surface(true);
        frame.start_drag(data(), None, Vec::new());
        assert!(frame.held_drag().is_none(), "a frame's drag never reaches the platform");
        let (_, window) = surface(false);
        window.start_drag(HashMap::new(), None, Vec::new());
        assert!(window.held_drag().is_none(), "nothing to drag");
    }
}
