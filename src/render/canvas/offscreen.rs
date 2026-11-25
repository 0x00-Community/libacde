use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use blitz_dom::{CanvasTextShaper, FontContext};

use super::{Canvas, Env, Font, Shaper, Source, Spacing, TextLayout};
use crate::render::TextMetrics;
use crate::render::error::{Error, Result};

pub struct OffscreenCanvases {
    fonts: Arc<Mutex<FontContext>>,
    shaper: CanvasTextShaper,
    canvases: HashMap<u32, Canvas>,
}

impl OffscreenCanvases {
    pub fn new(fonts: Arc<Mutex<FontContext>>) -> Self {
        Self { shaper: CanvasTextShaper::new(fonts.clone()), fonts, canvases: HashMap::new() }
    }

    pub fn fonts(&self) -> Arc<Mutex<FontContext>> {
        self.fonts.clone()
    }

    pub fn resize(&mut self, id: u32, width: u32, height: u32) {
        self.canvases.insert(id, Canvas::new((width.into(), height.into())));
    }

    pub fn release(&mut self, id: u32) {
        self.canvases.remove(&id);
    }

    pub fn run(&mut self, id: u32, ops: &[u8]) -> Result<()> {
        let mut canvas = self.canvases.remove(&id).ok_or_else(|| Self::unknown(id))?;
        let result = canvas.run(&mut Lookup { shaper: &mut self.shaper, canvases: &self.canvases }, ops);
        self.canvases.insert(id, canvas);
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
    fn source(&self, kind: u8, id: u32) -> Option<Source> {
        (kind == 1).then(|| self.canvases.get(&id).map(Canvas::source)).flatten()
    }
}
