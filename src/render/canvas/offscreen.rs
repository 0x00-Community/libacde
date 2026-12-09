use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use acdom::{CanvasTextShaper, FontContext};

use super::{Canvas, Drawn, Env, Font, Shaper, Spacing, TextLayout};
use crate::gpu::{GpuImage, Scene};
use crate::render::error::{Error, Result};
use crate::render::{Pixels, TextMetrics};

pub struct OffscreenCanvases {
    shaper: CanvasTextShaper,
    canvases: HashMap<u32, Canvas>,
    placeholders: HashMap<u32, u32>,
    changed: HashSet<u32>,
    foreign: HashSet<u32>,
}

pub struct CanvasFrame {
    pub placeholder: u32,
    pub picture: Arc<Scene>,
    pub size: (f64, f64),
}

impl OffscreenCanvases {
    pub fn new(fonts: Arc<Mutex<FontContext>>) -> Self {
        let (canvases, placeholders) = (HashMap::new(), HashMap::new());
        Self { shaper: CanvasTextShaper::new(fonts), canvases, placeholders, changed: HashSet::new(), foreign: HashSet::new() }
    }

    pub fn resize(&mut self, id: u32, width: u32, height: u32) {
        self.canvases.insert(id, Canvas::new((width.into(), height.into())));
        self.changed.insert(id);
    }

    pub fn release(&mut self, id: u32) {
        self.canvases.remove(&id);
        self.placeholders.remove(&id);
        self.changed.remove(&id);
        self.foreign.remove(&id);
    }

    pub fn attach(&mut self, id: u32, placeholder: u32) {
        self.placeholders.insert(id, placeholder);
        self.changed.insert(id);
    }

    pub fn show(&mut self, id: u32, image: Arc<GpuImage>) {
        if let Some(canvas) = self.canvases.get_mut(&id) {
            *canvas = Canvas::image(image);
            self.changed.insert(id);
        }
    }

    pub fn pixels(&self, id: u32) -> Result<Option<Pixels>> {
        self.unread(id).map(|()| self.canvases.get(&id).and_then(Canvas::bitmap).map(Pixels::Gpu))
    }

    pub fn frames(&mut self) -> Vec<CanvasFrame> {
        self.canvases.values_mut().for_each(Canvas::carry);
        let changed = std::mem::take(&mut self.changed);
        let shown = changed.into_iter().filter_map(|id| Some((*self.placeholders.get(&id)?, self.canvases.get(&id)?)));
        shown.map(|(placeholder, canvas)| CanvasFrame { placeholder, picture: canvas.picture(), size: canvas.size() }).collect()
    }

    pub fn run(&mut self, id: u32, ops: &[u8]) -> Result<()> {
        let mut canvas = self.canvases.remove(&id).ok_or_else(|| Self::unknown(id))?;
        let result = canvas.run(&mut Lookup { shaper: &mut self.shaper, canvases: &self.canvases, foreign: &self.foreign }, ops);
        if canvas.foreign() {
            self.foreign.insert(id);
        }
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

    pub fn readable(&self, id: u32) -> Result<&Canvas> {
        self.unread(id).and_then(|()| self.canvas(id))
    }

    fn unread(&self, id: u32) -> Result<()> {
        match self.foreign.contains(&id) {
            true => Err(Error::foreign()),
            false => Ok(()),
        }
    }

    fn unknown(id: u32) -> Error {
        Error::new(format!("InvalidStateError: no offscreen canvas {id}"))
    }
}

struct Lookup<'a> {
    shaper: &'a mut CanvasTextShaper,
    canvases: &'a HashMap<u32, Canvas>,
    foreign: &'a HashSet<u32>,
}

impl Shaper for Lookup<'_> {
    fn shape(&mut self, text: &str, font: &Font, letter: f32, word: f32) -> TextLayout {
        self.shaper.shape(text, font, letter, word)
    }
}

impl Env for Lookup<'_> {
    fn source(&self, kind: u8, id: u32) -> Option<Drawn> {
        let canvas = self.canvases.get(&id).filter(|_| kind == 1)?;
        Some(Drawn { source: canvas.source(), foreign: self.foreign.contains(&id) })
    }
}
