use std::ptr::NonNull;

pub struct External {
    ptr: NonNull<u8>,
    len: usize,
    owner: Box<dyn Send>,
}

unsafe impl Send for External {}

unsafe impl Sync for External {}

impl External {
    pub fn into_parts(self) -> (*mut u8, usize, Box<dyn Send>) {
        (self.ptr.as_ptr(), self.len, self.owner)
    }
}

pub enum Store {
    Owned(Vec<u8>),
    External(External),
}

impl Store {
    pub fn from_owner<T: AsMut<[u8]> + Send + 'static>(owner: T) -> Self {
        let mut owner = Box::new(owner);
        let bytes = (*owner).as_mut();
        let (ptr, len) = (NonNull::new(bytes.as_mut_ptr()).unwrap_or(NonNull::dangling()), bytes.len());
        Self::External(External { ptr, len, owner })
    }

    /// Bytes someone else allocated, kept alive by `owner`.
    ///
    /// # Safety
    ///
    /// Unless `len` is 0, `ptr` points to `len` bytes that are readable and writable, from any thread, for as long as
    /// `owner` lives, and nothing else writes them while the store or what [`External::into_parts`] gives uses them.
    pub unsafe fn from_raw(ptr: *mut u8, len: usize, owner: Box<dyn Send>) -> Self {
        Self::External(External { ptr: NonNull::new(ptr).unwrap_or(NonNull::dangling()), len, owner })
    }

    pub fn as_slice(&self) -> &[u8] {
        match self {
            Self::Owned(bytes) => bytes,
            Self::External(External { len: 0, .. }) => &[],
            Self::External(external) => unsafe { std::slice::from_raw_parts(external.ptr.as_ptr(), external.len) },
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Self::Owned(bytes) => bytes.len(),
            Self::External(external) => external.len,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl AsRef<[u8]> for Store {
    fn as_ref(&self) -> &[u8] {
        self.as_slice()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    ArrayBuffer,
    Uint8,
    Int32,
    Uint32,
    Float32,
    Float64,
}

impl View {
    pub fn size(self) -> usize {
        match self {
            Self::ArrayBuffer | Self::Uint8 => 1,
            Self::Int32 | Self::Uint32 | Self::Float32 => 4,
            Self::Float64 => 8,
        }
    }
}

pub trait Element: Copy + Send + 'static {
    const VIEW: View;

    fn from_bytes(bytes: &[u8]) -> Self;
}

macro_rules! elements {
    ($($t:ty => $view:ident),*) => {$(
        impl Element for $t {
            const VIEW: View = View::$view;

            fn from_bytes(bytes: &[u8]) -> Self {
                let mut raw = [0u8; std::mem::size_of::<$t>()];
                raw.copy_from_slice(&bytes[..std::mem::size_of::<$t>()]);
                <$t>::from_ne_bytes(raw)
            }
        }
    )*};
}

elements!(i32 => Int32, u32 => Uint32, f32 => Float32, f64 => Float64);

struct Elements<T>(Vec<T>);

impl<T: Element> AsMut<[u8]> for Elements<T> {
    fn as_mut(&mut self) -> &mut [u8] {
        let len = std::mem::size_of_val(self.0.as_slice());
        unsafe { std::slice::from_raw_parts_mut(self.0.as_mut_ptr().cast::<u8>(), len) }
    }
}

pub struct Buffer {
    pub store: Store,
    pub view: View,
}

impl Buffer {
    pub fn new(store: Store, view: View) -> Self {
        Self { store, view }
    }

    pub fn bytes(bytes: Vec<u8>) -> Self {
        Self::new(Store::Owned(bytes), View::Uint8)
    }

    pub fn elements<T: Element>(list: Vec<T>) -> Self {
        Self::new(Store::from_owner(Elements(list)), T::VIEW)
    }

    pub fn count(&self) -> usize {
        self.store.len() / self.view.size()
    }
}

pub fn rgba_len(width: u32, height: u32) -> Option<usize> {
    (width as usize).checked_mul(height as usize)?.checked_mul(4)
}

pub fn read_elements<T: Element, R>(bytes: &[u8], f: impl FnOnce(&[T]) -> R) -> R {
    let (head, body, tail) = unsafe { bytes.align_to::<T>() };
    if head.is_empty() && tail.is_empty() {
        return f(body);
    }
    let copied: Vec<T> = bytes.chunks_exact(std::mem::size_of::<T>()).map(T::from_bytes).collect();
    f(&copied)
}
