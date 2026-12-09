#[allow(dead_code)]
pub trait Args {
    fn given(&mut self, i: usize) -> bool;

    fn is_string(&mut self, i: usize) -> bool;

    fn is_undefined(&mut self, i: usize) -> bool;

    fn utf16(&mut self, i: usize) -> Vec<u16>;

    fn input(&mut self, i: usize) -> super::Input;

    fn f64(&mut self, i: usize) -> f64;

    fn bool(&mut self, i: usize) -> bool;

    fn string(&mut self, i: usize) -> String;

    fn bytes(&mut self, i: usize) -> Option<Vec<u8>>;

    fn strings(&mut self, i: usize) -> Option<Vec<String>>;

    fn json(&mut self, i: usize) -> Option<serde_json::Value>;

    fn callback(&mut self, i: usize) -> Option<super::Callback>;

    fn post(&mut self) -> super::Post;

    fn hold(&mut self) -> super::Hold;

    fn exit(&mut self, code: i32);

    fn with_bytes(&mut self, i: usize, f: &mut dyn FnMut(&[u8])) -> bool;

    fn with_bytes_mut(&mut self, i: usize, f: &mut dyn FnMut(&mut [u8])) -> bool;

    fn take(&mut self, i: usize) -> Option<super::Store>;

    fn detach(&mut self, i: usize) -> bool;

    fn reserve(&mut self, bytes: usize) -> bool {
        _ = bytes;
        true
    }

    fn u32(&mut self, i: usize) -> u32 {
        let n = self.f64(i);
        if n.is_finite() && n >= 0.0 { n as u32 } else { 0 }
    }

    fn id(&mut self, i: usize) -> u32 {
        let n = self.f64(i);
        if n >= 0.0 && n < f64::from(crate::render::NONE) { n as u32 } else { crate::render::NONE }
    }

    fn text(&mut self, i: usize) -> Option<String> {
        self.given(i).then(|| self.string(i))
    }

    fn flag(&mut self, i: usize) -> Option<bool> {
        self.given(i).then(|| self.bool(i))
    }

    fn count(&mut self, i: usize) -> Option<u64> {
        if !self.given(i) {
            return None;
        }
        let n = self.f64(i);
        (n.is_finite() && n >= 0.0 && n.fract() == 0.0 && n <= 9_007_199_254_740_991.0).then_some(n as u64)
    }

    fn data(&mut self, i: usize) -> Option<Vec<u8>> {
        if !self.given(i) {
            return None;
        }
        if self.is_string(i) { Some(self.string(i).into_bytes()) } else { self.bytes(i) }
    }

    fn given_json(&mut self, i: usize) -> Option<serde_json::Value> {
        if self.given(i) { self.json(i) } else { None }
    }
}

pub trait ByteSource {
    fn size(&mut self) -> Option<usize>;

    fn with(&mut self, f: &mut dyn FnMut(&[u8]));

    fn reserve(&mut self, bytes: usize) -> bool;
}

pub struct ArgBytes<'a> {
    pub args: &'a mut dyn Args,
    pub at: usize,
}

impl ByteSource for ArgBytes<'_> {
    fn size(&mut self) -> Option<usize> {
        let mut len = 0;
        self.args.with_bytes(self.at, &mut |bytes| len = bytes.len()).then_some(len)
    }

    fn with(&mut self, f: &mut dyn FnMut(&[u8])) {
        self.args.with_bytes(self.at, f);
    }

    fn reserve(&mut self, bytes: usize) -> bool {
        self.args.reserve(bytes)
    }
}

pub struct GivenBytes<'a>(pub &'a [u8]);

impl ByteSource for GivenBytes<'_> {
    fn size(&mut self) -> Option<usize> {
        Some(self.0.len())
    }

    fn with(&mut self, f: &mut dyn FnMut(&[u8])) {
        f(self.0);
    }

    fn reserve(&mut self, _: usize) -> bool {
        true
    }
}

#[allow(dead_code)]
impl dyn Args + '_ {
    pub fn read<R>(&mut self, i: usize, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
        let (mut f, mut out) = (Some(f), None);
        self.with_bytes(i, &mut |bytes| out = f.take().map(|f| f(bytes)));
        out
    }

    pub fn write<R>(&mut self, i: usize, f: impl FnOnce(&mut [u8]) -> R) -> Option<R> {
        let (mut f, mut out) = (Some(f), None);
        self.with_bytes_mut(i, &mut |bytes| out = f.take().map(|f| f(bytes)));
        out
    }

    pub fn read_elements<T: super::Element, R>(&mut self, i: usize, f: impl FnOnce(&[T]) -> R) -> Option<R> {
        self.read(i, |bytes| super::buffer::read_elements(bytes, f))
    }
}
