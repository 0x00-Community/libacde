use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use blitz_dom::{CanvasTextShaper, FontContext};

use super::{Canvas, Env, Font, Shaper, Source, Spacing, TextLayout};
use crate::gpu::{GpuImage, Scene};
use crate::render::error::{Error, Result};
use crate::render::{Pixels, TextMetrics};

pub struct OffscreenCanvases {
    shaper: CanvasTextShaper,
    canvases: HashMap<u32, Canvas>,
    placeholders: HashMap<u32, u32>,
    changed: HashSet<u32>,
    tainted: HashSet<u32>,
}

pub struct CanvasFrame {
    pub placeholder: u32,
    pub picture: Arc<Scene>,
    pub size: (f64, f64),
    pub clean: bool,
}

impl OffscreenCanvases {
    pub fn new(fonts: Arc<Mutex<FontContext>>) -> Self {
        Self { shaper: CanvasTextShaper::new(fonts), canvases: HashMap::new(), placeholders: HashMap::new(), changed: HashSet::new(), tainted: HashSet::new() }
    }

    pub fn resize(&mut self, id: u32, width: u32, height: u32) {
        self.canvases.insert(id, Canvas::new((width.into(), height.into())));
        self.changed.insert(id);
    }

    pub fn release(&mut self, id: u32) {
        self.canvases.remove(&id);
        self.placeholders.remove(&id);
        self.changed.remove(&id);
    }

    pub fn attach(&mut self, id: u32, placeholder: u32) {
        self.placeholders.insert(id, placeholder);
        self.changed.insert(id);
    }

    pub fn taint(&mut self, id: u32) {
        self.tainted.insert(id);
        self.changed.insert(id);
    }

    pub fn show(&mut self, id: u32, image: Arc<GpuImage>) {
        if let Some(canvas) = self.canvases.get_mut(&id) {
            *canvas = Canvas::image(image);
            self.changed.insert(id);
        }
    }

    pub fn pixels(&self, id: u32) -> Option<Pixels> {
        self.canvases.get(&id)?.lend().map(Pixels::Gpu)
    }

    pub fn frames(&mut self) -> Vec<CanvasFrame> {
        self.canvases.values_mut().for_each(Canvas::carry);
        let changed = std::mem::take(&mut self.changed);
        let shown = changed.into_iter().filter_map(|id| Some((id, *self.placeholders.get(&id)?, self.canvases.get(&id)?)));
        shown
            .map(|(id, placeholder, canvas)| CanvasFrame { placeholder, picture: canvas.picture(), size: canvas.size(), clean: !self.tainted.contains(&id) })
            .collect()
    }

    pub fn run(&mut self, id: u32, ops: &[u8]) -> Result<()> {
        self.run_with(id, ops, &[])
    }

    pub fn run_with(&mut self, id: u32, ops: &[u8], attached: &[u8]) -> Result<()> {
        let mut canvas = self.canvases.remove(&id).ok_or_else(|| Self::unknown(id))?;
        let result = canvas.run(&mut Lookup { shaper: &mut self.shaper, canvases: &self.canvases }, ops, attached);
        self.canvases.insert(id, canvas);
        self.changed.insert(id);
        result
    }

    pub fn measure(&mut self, font: &str, text: &str, spacing: Spacing) -> TextMetrics {
        Canvas::measure(&mut self.shaper, font, text, spacing)
    }

    pub fn canvas(&self, id: u32) -> Result<&Canvas> {
        self.canvases.get(&id).ok_or_else(|| Self::unknown(id))
    }

    fn unknown(id: u32) -> Error {
        Error::new(format!("InvalidStateError: no offscreen canvas {id}"))
    }
}

struct Lookup<'a> {
    shaper: &'a mut CanvasTextShaper,
    canvases: &'a HashMap<u32, Canvas>,
}

impl Shaper for Lookup<'_> {
    fn shape(&mut self, text: &str, font: &Font, letter: f32, word: f32) -> TextLayout {
        self.shaper.shape(text, font, letter, word)
    }
}

impl Env for Lookup<'_> {
    fn source(&self, kind: u8, id: u32, _clean: bool) -> Option<Source> {
        (kind == 1).then(|| self.canvases.get(&id).map(Canvas::source)).flatten()
    }

    fn pattern(&self, kind: u8, id: u32) -> Option<peniko::ImageBrush> {
        (kind == 1).then(|| self.canvases.get(&id).and_then(Canvas::pattern)).flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tainted_offscreen_canvas_marks_its_frames_and_its_placeholder() {
        let doc = crate::render::Document::new(100, 100, 1.0, &crate::render::Options::default()).unwrap();
        let dom = doc.dom();
        dom.parse_document("<body><canvas id=p></canvas></body>").unwrap();
        let placeholder = dom.get_element_by_id("p");
        assert!(!dom.placeholder_clean(placeholder).unwrap(), "no frame yet: not known clean");
        let mut canvases = OffscreenCanvases::new(Arc::new(Mutex::new(FontContext::default())));
        canvases.resize(1, 10, 10);
        canvases.attach(1, placeholder);
        for frame in canvases.frames() {
            assert!(frame.clean);
            dom.canvas_frame(frame).unwrap();
        }
        assert!(dom.placeholder_clean(placeholder).unwrap());
        canvases.taint(1);
        let frames = canvases.frames();
        assert!(!frames.is_empty() && frames.iter().all(|f| !f.clean));
        for frame in frames {
            dom.canvas_frame(frame).unwrap();
        }
        assert!(!dom.placeholder_clean(placeholder).unwrap(), "once tainted the placeholder stays tainted");
    }
}
