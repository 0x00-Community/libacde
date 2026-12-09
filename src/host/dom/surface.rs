use std::sync::Arc;

use crate::gpu::GpuImage;
use crate::render::Pixels;

use super::offscreen::with_canvases;
use super::with_dom;

pub fn show(id: u32, image: Arc<GpuImage>) {
    let on_page = with_canvases(|o| o.show(id, image.clone())).is_none();
    if on_page && let Some(Err(e)) = with_dom(|dom| dom.canvas_image(id, Some(image.image()))) {
        log::warn!("canvas {id}: showing the image: {e}");
    }
}

pub fn pixels(id: u32) -> crate::render::Result<Option<Pixels>> {
    match with_canvases(|o| o.pixels(id)) {
        Some(found) => found,
        None => match with_dom(|dom| dom.image_pixels(id)) {
            Some(Err(refused)) if refused.is_foreign() => Err(refused),
            Some(Ok(found)) => Ok(found),
            _ => Ok(None),
        },
    }
}
