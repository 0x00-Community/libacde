pub(crate) trait Args {
    fn given(&mut self, i: usize) -> bool;

    fn f64(&mut self, i: usize) -> f64;

    fn bool(&mut self, i: usize) -> bool;

    fn string(&mut self, i: usize) -> String;

    fn bytes(&mut self, i: usize) -> Option<Vec<u8>>;

    fn strings(&mut self, i: usize) -> Option<Vec<String>>;

    fn json(&mut self, i: usize) -> Option<serde_json::Value>;

    fn callback(&mut self, i: usize) -> Option<super::Callback>;

    fn u32(&mut self, i: usize) -> u32 {
        let n = self.f64(i);
        if n.is_finite() && n >= 0.0 { n as u32 } else { 0 }
    }

    fn id(&mut self, i: usize) -> u32 {
        let n = self.f64(i);
        if n >= 0.0 && n < f64::from(crate::render::NONE) { n as u32 } else { crate::render::NONE }
    }
}
