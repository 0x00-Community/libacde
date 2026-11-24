use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use j8::Glue;
use j8::frame::{Error, ErrorKind, Scope, Value};

use crate::host::surface::{Event, Surface};

#[derive(Default)]
struct Wake {
    fired: AtomicBool,
    frame: AtomicBool,
    waker: Mutex<Option<Waker>>,
}

impl Wake {
    fn fire(&self) {
        self.fired.store(true, Ordering::SeqCst);
        if let Some(waker) = self.waker.lock().ok().and_then(|mut w| w.take()) {
            waker.wake();
        }
    }
}

struct Waiting(Arc<Wake>);

impl Future for Waiting {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if self.0.fired.swap(false, Ordering::SeqCst) {
            return Poll::Ready(());
        }
        if let Ok(mut waker) = self.0.waker.lock() {
            *waker = Some(cx.waker().clone());
        }
        if self.0.fired.swap(false, Ordering::SeqCst) { Poll::Ready(()) } else { Poll::Pending }
    }
}

thread_local! {
    static SURFACE: RefCell<Option<Surface>> = const { RefCell::new(None) };
    static WAKE: Arc<Wake> = Arc::new(Wake::default());
}

pub(super) fn clear() {
    let surface = SURFACE.with(|s| s.borrow_mut().take());
    drop(surface);
}

pub(super) fn frame_waker() -> Box<dyn Fn() + Send> {
    let wake = WAKE.with(Arc::clone);
    Box::new(move || {
        wake.frame.store(true, Ordering::SeqCst);
        wake.fire();
    })
}

fn with_surface<'s, R>(a: &mut Scope<'s, '_>, f: impl FnOnce(&Surface) -> R) -> Result<R, Error> {
    SURFACE.with(|s| s.borrow().as_ref().map(f)).ok_or_else(|| a.throw(ErrorKind::Error, "surface: not claimed"))
}

fn claim(frame: u32) -> Result<Surface, String> {
    let render = super::dom::render_handle().ok_or("claimSurface: this web has no document yet")?;
    let (token, app, platform) = super::with_start(|s| (s.token, s.app.clone(), s.platform.clone())).ok_or("claimSurface: no start")?;
    Surface::claim_on(&platform, token, render, frame, app)
}

fn event_json(event: Event) -> serde_json::Value {
    let mut fields = serde_json::Map::new();
    fields.insert("type".into(), event.kind.to_string().into());
    let numbers = [
        ("window", event.window.map(f64::from)),
        ("x", event.x),
        ("y", event.y),
        ("button", event.button.map(f64::from)),
        ("deltaX", event.delta_x),
        ("deltaY", event.delta_y),
        ("code", event.code.map(f64::from)),
        ("width", event.width),
        ("height", event.height),
        ("time", event.time),
        ("scale", event.scale),
        ("parent", event.parent.map(f64::from)),
    ];
    for (name, value) in numbers {
        if let Some(value) = value {
            fields.insert(name.into(), value.into());
        }
    }
    let strings = [("key", event.key), ("title", event.title), ("appId", event.app_id), ("state", event.state), ("previous", event.previous)];
    for (name, value) in strings {
        if let Some(value) = value {
            fields.insert(name.into(), value.into());
        }
    }
    serde_json::Value::Object(fields)
}

pub(super) struct SurfaceNatives;

#[j8::object("surface")]
impl SurfaceNatives {
    fn claim<'scope>(a: &mut Scope<'scope, '_>, frame: f64) -> Result<j8::Json<serde_json::Value>, Error> {
        let frame = if frame.is_finite() && frame >= 1.0 { frame.round().min(f64::from(u16::MAX)) as u32 } else { 0 };
        let surface = claim(frame).map_err(|e| a.throw(ErrorKind::Error, &e))?;
        if let Some((width, height, scale)) = surface.size() {
            super::dom::with_dom(|dom| dom.resize(width, height, scale as f32));
        }
        let wake = WAKE.with(Arc::clone);
        surface.set_waker(Some(Arc::new(move || wake.fire())));
        let (x, y) = surface.content_offset();
        let shape = serde_json::json!({
            "window": surface.window(), "hosted": surface.hosted(), "hostControls": surface.host_controls(),
            "minimizable": surface.minimizable(), "pointerLock": surface.pointer_lock(), "imeFloat": surface.ime_float(),
            "contentOffset": [x, y],
        });
        SURFACE.with(|s| *s.borrow_mut() = Some(surface));
        Ok(j8::Json(shape))
    }

    fn pump<'scope>(a: &mut Scope<'scope, '_>) -> Result<j8::Json<Vec<serde_json::Value>>, Error> {
        let frame = WAKE.with(|w| w.frame.swap(false, Ordering::SeqCst));
        let events = with_surface(a, |surface| {
            if frame {
                surface.request_frame();
            }
            surface.pump()
        })?;
        Ok(j8::Json(events.into_iter().map(event_json).collect()))
    }

    fn wait<'scope>(a: &mut Scope<'scope, '_>) -> Result<Value<'scope>, Error> {
        let wake = WAKE.with(Arc::clone);
        if SURFACE.with(|s| s.borrow().as_ref().is_none_or(Surface::has_events)) {
            wake.fired.store(true, Ordering::SeqCst);
        }
        Glue::spawn(a, async move {
            Waiting(wake).await;
            Glue::settle(())
        })
    }

    fn request_frame<'scope>(a: &mut Scope<'scope, '_>) -> Result<(), Error> {
        with_surface(a, Surface::request_frame)
    }

    fn set_title<'scope>(a: &mut Scope<'scope, '_>, title: String) -> Result<(), Error> {
        with_surface(a, |surface| surface.set_title(&title))
    }
}
