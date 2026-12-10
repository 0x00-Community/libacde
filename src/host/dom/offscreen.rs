use std::cell::RefCell;
use std::sync::{Arc, Mutex};

use acdom::FontContext;

use crate::host::binding::{Error, ErrorKind, Floats, Post, Value};
use crate::render::{CanvasFrame, OffscreenCanvases, Spacing};

struct Thread {
    canvases: OffscreenCanvases,
    parent: Parent,
}

thread_local! {
    static OFFSCREEN: RefCell<Option<Thread>> = const { RefCell::new(None) };
}

pub type Fonts = Arc<Mutex<FontContext>>;

#[derive(Clone, Default)]
pub struct Parent {
    fonts: Option<Fonts>,
    page: Option<Post>,
}

pub fn parent(here: impl FnOnce() -> Post) -> Parent {
    match crate::host::dom::with_dom(|dom| dom.font_context()) {
        Some(fonts) => Parent { fonts, page: Some(here()) },
        None => OFFSCREEN.with(|o| o.borrow().as_ref().map(|t| t.parent.clone())).unwrap_or_default(),
    }
}

pub fn adopt(parent: Parent) {
    let fonts = parent.fonts.clone().unwrap_or_else(|| Arc::new(Mutex::new(acdom::system_font_ctx())));
    OFFSCREEN.with(|o| *o.borrow_mut() = Some(Thread { canvases: OffscreenCanvases::new(fonts), parent }));
}

fn show(frames: Vec<CanvasFrame>) {
    crate::host::dom::with_dom(|dom| {
        for frame in frames {
            if let Err(e) = dom.canvas_frame(frame) {
                log::warn!("offscreen canvas: {e}");
            }
        }
    });
}

pub fn clear() {
    OFFSCREEN.with(|o| o.borrow_mut().take());
}

pub fn with_canvases<R>(f: impl FnOnce(&mut OffscreenCanvases) -> R) -> Option<R> {
    OFFSCREEN.with(|o| o.borrow_mut().as_mut().map(|thread| f(&mut thread.canvases)))
}

fn with<T: Into<Value>>(f: impl FnOnce(&mut OffscreenCanvases) -> crate::render::Result<T>) -> Result<Value, Error> {
    let ran = with_canvases(|o| f(o).map(Into::into).map_err(Into::into));
    ran.unwrap_or_else(|| Err(Error::new(ErrorKind::Error, "InvalidStateError: no offscreen canvases on this thread")))
}

crate::host::binding::natives! { pub(crate) OFFSCREEN_CANVAS:
    "resize" => fn resize(args) {
        let (id, width, height) = (args.u32(0), args.u32(1), args.u32(2));
        with(|o| {
            o.resize(id, width, height);
            Ok(())
        })
    }
    "parseColor" => fn parse_color(args) {
        let text = args.string(0);
        Ok(acdom::acss::parse_color(&text).map(|c| Floats(c.to_vec())).into())
    }
    "canvasLimits" => fn canvas_limits(args) { Ok(super::natives::canvas_limits_floats().into()) }
    "attach" => fn attach(args) {
        let (id, placeholder) = (args.u32(0), args.u32(1));
        with(|o| {
            o.attach(id, placeholder);
            Ok(())
        })
    }
    "present" => fn present(args) {
        OFFSCREEN.with(|o| {
            let mut o = o.borrow_mut();
            let Some(Thread { canvases, parent: Parent { page: Some(page), .. } }) = o.as_mut() else { return };
            let frames = canvases.frames();
            if !frames.is_empty() {
                page.post(move || show(frames));
            }
        });
        Ok(Value::Undefined)
    }
    "release" => fn release(args) { let id = args.u32(0); with(|o| { o.release(id); Ok(()) }) }
    "canvas" => fn canvas(args) {
        let (id, ops) = (args.u32(0), args.bytes(1).unwrap_or_default());
        with(|o| o.run(id, &ops))
    }
    "measureText" => fn measure_text(args) {
        let (font, text) = (args.string(1), args.string(2));
        let spacing = Spacing::new(args.f64(3), args.f64(4), args.u32(5) as u8);
        with(|o| Ok(o.measure(&font, &text, spacing)))
    }
    "toDataURL" => fn to_data_url(args) {
        let (id, kind, quality) = (args.u32(0), args.string(1), args.f64(2));
        with(|o| Ok(o.readable(id)?.data_url(&kind, quality)))
    }
    "getImageData" => fn get_image_data(args) {
        let (id, x, y, w, h) = (args.u32(0), args.f64(1), args.f64(2), args.f64(3), args.f64(4));
        with(|o| o.readable(id)?.read(x, y, w, h))
    }
    "originClean" => fn origin_clean(args) {
        let id = args.u32(0);
        with(|o| Ok(o.readable(id).is_ok()))
    }
}
