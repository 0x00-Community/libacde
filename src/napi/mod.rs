// Copyright 2018-2026 the Deno authors. MIT license.

#![allow(non_camel_case_types, reason = "matches Node-API naming conventions")]
#![allow(non_upper_case_globals, reason = "matches Node-API naming conventions")]
#![allow(clippy::undocumented_unsafe_blocks, reason = "pervasive FFI unsafe blocks throughout NAPI implementation")]
#![allow(clippy::missing_safety_doc, reason = "Node-API entry points, called by addons")]

#[cfg(not(feature = "engine-j8"))]
macro_rules! put {
    ($ptr:expr, $value:expr) => {
        unsafe { *$ptr = $value }
    };
}

#[cfg(not(feature = "engine-j8"))]
macro_rules! put_opt {
    ($ptr:expr, $value:expr) => {
        if !$ptr.is_null() {
            put!($ptr, $value)
        }
    };
}

#[cfg(not(feature = "engine-j8"))]
macro_rules! object {
    ($scope:expr, $value:expr) => {
        match $value.and_then(|o| o.to_object($scope)) {
            Some(object) => object,
            None => return napi_object_expected,
        }
    };
}

#[cfg(not(feature = "engine-j8"))]
macro_rules! napi_is {
    ($($name:ident $test:ident;)*) => {$(
        #[napi_sym]
        fn $name(env: *mut Env, value: napi_value, result: *mut bool) -> napi_status {
            let env = check_env!(env);
            check_arg!(env, value);
            check_arg!(env, result);
            put!(result, value.unwrap().$test());
            napi_clear_last_error(env)
        }
    )*};
}

#[cfg(not(feature = "engine-j8"))]
mod env;
#[cfg(not(feature = "engine-j8"))]
pub mod function;
#[cfg(not(feature = "engine-j8"))]
pub mod js_native_api;
#[cfg(not(feature = "engine-j8"))]
pub mod node_api;
#[cfg(not(feature = "engine-j8"))]
pub mod util;
#[cfg(not(feature = "engine-j8"))]
mod value;

#[cfg(not(feature = "engine-j8"))]
pub use env::*;

use std::rc::Rc;
use std::sync::Arc;

pub type ScopeTask = Box<dyn FnOnce(&mut v8::PinScope<'_, '_>) + Send>;
pub type LocalTask = Box<dyn FnOnce(&mut v8::PinScope<'_, '_>)>;

#[derive(Clone)]
pub struct V8CrossThreadTaskSpawner(Arc<dyn Fn(ScopeTask) + Send + Sync>);

impl V8CrossThreadTaskSpawner {
    pub fn new(spawn: impl Fn(ScopeTask) + Send + Sync + 'static) -> Self {
        Self(Arc::new(spawn))
    }

    pub fn spawn(&self, task: impl FnOnce(&mut v8::PinScope<'_, '_>) + Send + 'static) {
        (self.0)(Box::new(task))
    }
}

#[derive(Clone)]
pub struct V8TaskSpawner(Rc<dyn Fn(LocalTask)>);

impl V8TaskSpawner {
    pub fn new(spawn: impl Fn(LocalTask) + 'static) -> Self {
        Self(Rc::new(spawn))
    }

    pub fn spawn(&self, task: impl FnOnce(&mut v8::PinScope<'_, '_>) + 'static) {
        (self.0)(Box::new(task))
    }
}

#[derive(Clone)]
pub struct ExternalOpsTracker(Arc<dyn Fn(bool) + Send + Sync>);

impl ExternalOpsTracker {
    pub fn new(count: impl Fn(bool) + Send + Sync + 'static) -> Self {
        Self(Arc::new(count))
    }

    pub fn ref_op(&self) {
        (self.0)(true)
    }

    pub fn unref_op(&self) {
        (self.0)(false)
    }
}

unsafe extern "C" {
    fn napi_register_module_v1(env: *mut std::ffi::c_void, exports: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
}

pub(crate) const REGISTER: unsafe extern "C" fn(*mut std::ffi::c_void, *mut std::ffi::c_void) -> *mut std::ffi::c_void = napi_register_module_v1;

#[cfg(feature = "engine-j8")]
pub fn open<'scope>(a: &mut j8::frame::Scope<'scope, '_>) -> Result<j8::frame::Value<'scope>, j8::frame::Error> {
    let register: j8::napi::RegisterFn = unsafe { std::mem::transmute(REGISTER) };
    j8::napi::Env::open(a, register)
}
