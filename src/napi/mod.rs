unsafe extern "C" {
    fn napi_register_module_v1(env: *mut std::ffi::c_void, exports: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
}

pub(crate) const REGISTER: unsafe extern "C" fn(*mut std::ffi::c_void, *mut std::ffi::c_void) -> *mut std::ffi::c_void = napi_register_module_v1;

pub fn open<'scope>(a: &mut j8::frame::Scope<'scope, '_>) -> Result<j8::frame::Value<'scope>, j8::frame::Error> {
    let register: j8::napi::RegisterFn = unsafe { std::mem::transmute(REGISTER) };
    j8::napi::Env::open(a, register)
}
