use std::ffi::c_void;

use super::{LARGE, map, span, unmap};

const ARRAY_BUFFER_TAG: i32 = 242;

struct ArrayBuffers;

unsafe extern "C" fn allocate(_: &ArrayBuffers, len: usize) -> *mut c_void {
    if len >= LARGE { map(span(len), ARRAY_BUFFER_TAG).cast() } else { unsafe { libc::calloc(len, 1) } }
}

unsafe extern "C" fn allocate_uninitialized(_: &ArrayBuffers, len: usize) -> *mut c_void {
    if len >= LARGE { map(span(len), ARRAY_BUFFER_TAG).cast() } else { unsafe { libc::malloc(len) } }
}

unsafe extern "C" fn free(_: &ArrayBuffers, data: *mut c_void, len: usize) {
    if len >= LARGE { unmap(data.cast(), span(len)) } else { unsafe { libc::free(data) } }
}

unsafe extern "C" fn drop(_: *const ArrayBuffers) {}

static ARRAY_BUFFERS: ArrayBuffers = ArrayBuffers;
static VTABLE: v8::RustAllocatorVtable<ArrayBuffers> = v8::RustAllocatorVtable { allocate, allocate_uninitialized, free, drop };

pub(crate) fn array_buffers() -> v8::UniqueRef<v8::Allocator> {
    unsafe { v8::new_rust_allocator(&ARRAY_BUFFERS, &VTABLE) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::tests::{tag_at, zeroed};

    #[test]
    fn array_buffers_are_mapped_and_returned() {
        let at = unsafe { allocate(&ARRAY_BUFFERS, 4 << 20) };
        assert_eq!(tag_at(at.cast()), Some(ARRAY_BUFFER_TAG as u32));
        assert!(zeroed(at.cast(), 4 << 20));
        unsafe { free(&ARRAY_BUFFERS, at, 4 << 20) };
        assert_ne!(tag_at(at.cast()), Some(ARRAY_BUFFER_TAG as u32));
        let at = unsafe { allocate(&ARRAY_BUFFERS, 64) };
        assert!(zeroed(at.cast(), 64));
        unsafe { free(&ARRAY_BUFFERS, at, 64) };
    }
}
