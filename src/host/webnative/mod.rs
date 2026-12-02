use std::cell::RefCell;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use crate::host::bind;
use crate::host::realm::realm_local;
use crate::host::surface::{Event, Surface};

mod dialog;
mod surface;

pub(crate) use dialog::{DIALOG_ANSWER, page_stopping, watch_stopping};
pub(crate) use surface::{SURFACE, clipboard_files};

#[derive(Default)]
struct State {
    app: Option<String>,
    platform: Option<crate::host::platform::Shared>,
    surface: Option<Surface>,
    armed: Arc<AtomicBool>,
    wake: Arc<Mutex<surface::Wake>>,
}

realm_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn install(scope: &mut v8::PinScope, natives: v8::Local<v8::Object>) {
    let surface = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, surface, SURFACE);
    bind::set(scope, natives, "surface", surface.into());
    let dialog = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, dialog, dialog::DIALOG);
    bind::set(scope, natives, "dialog", dialog.into());
}

pub fn release_surface() {
    let surface = STATE.with(|s| s.borrow_mut().surface.take());
    drop(surface);
}

pub(crate) fn adopt(app: Option<String>, platform: crate::host::platform::Shared) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.app = app;
        s.platform = Some(platform);
    });
}

pub fn clear() {
    let state = STATE.with(|s| std::mem::take(&mut *s.borrow_mut()));
    drop(state);
}

fn traced(events: &[Event]) {
    if !log::log_enabled!(target: "perf::latency", log::Level::Debug) {
        return;
    }
    let pumped = crate::log::now_ms();
    let trace = events
        .iter()
        .filter_map(|e| {
            let kind = match &*e.kind {
                "pointerdown" => "pointerdown",
                "pointerup" => "pointerup",
                "keydown" => "keydown",
                "wheel" => "wheel",
                _ => return None,
            };
            Some(crate::log::Trace { pumped, ..crate::log::Trace::input(kind, e.stamp?) })
        })
        .fold(None, |a, b| crate::log::Trace::earliest(a, Some(b)));
    if let Some(trace) = trace {
        crate::host::dom::with_dom(|dom| dom.input(trace));
    }
}

pub fn event_value(event: Event) -> crate::host::binding::Value {
    crate::host::binding::Value::Object(surface::event_value(event))
}

pub(crate) fn request_frame_now() {
    STATE.with(|s| s.borrow().surface.as_ref().map(Surface::request_frame));
}
