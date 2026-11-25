use std::cell::RefCell;
use std::sync::{Arc, Mutex};

use blitz_dom::FontContext;

use crate::host::binding::{Error, ErrorKind, Floats, Value};
use crate::render::{OffscreenCanvases, Spacing};

thread_local! {
    static OFFSCREEN: RefCell<Option<OffscreenCanvases>> = const { RefCell::new(None) };
}

pub type Fonts = Arc<Mutex<FontContext>>;

pub fn fonts() -> Option<Fonts> {
    crate::host::dom::with_dom(|dom| dom.font_context()).flatten().or_else(|| OFFSCREEN.with(|o| o.borrow().as_ref().map(OffscreenCanvases::fonts)))
}

pub fn adopt(fonts: Option<Fonts>) {
    let fonts = fonts.unwrap_or_else(|| Arc::new(Mutex::new(blitz_dom::system_font_ctx())));
    OFFSCREEN.with(|o| *o.borrow_mut() = Some(OffscreenCanvases::new(fonts)));
}

pub fn clear() {
    OFFSCREEN.with(|o| o.borrow_mut().take());
}

fn with<T: Into<Value>>(f: impl FnOnce(&mut OffscreenCanvases) -> crate::render::Result<T>) -> Result<Value, Error> {
    OFFSCREEN.with(|o| match o.borrow_mut().as_mut() {
        Some(offscreen) => f(offscreen).map(Into::into).map_err(Into::into),
        None => Err(Error::new(ErrorKind::Error, "InvalidStateError: no offscreen canvases on this thread")),
    })
}

crate::host::binding::natives! { pub(crate) OFFSCREEN_CANVAS:
    "resize" => fn resize(args) {
        let (id, width, height) = (args.u32(0), args.u32(1), args.u32(2));
        with(|o| Ok(o.resize(id, width, height)))
    }
    "parseColor" => fn parse_color(args) {
        let text = args.string(0);
        Ok(blitz_dom::acss::parse_color(&text).map(|c| Floats(c.to_vec())).into())
    }
    "canvasLimits" => fn canvas_limits(args) { Ok(super::natives::canvas_limits_floats().into()) }
    "release" => fn release(args) { let id = args.u32(0); with(|o| Ok(o.release(id))) }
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
        let id = args.u32(0);
        with(|o| Ok(o.canvas(id)?.data_url().unwrap_or_else(|| "data:,".into())))
    }
    "getImageData" => fn get_image_data(args) {
        let (id, x, y, w, h) = (args.u32(0), args.f64(1), args.f64(2), args.f64(3), args.f64(4));
        with(|o| o.canvas(id)?.read(x, y, w, h))
    }
}
