// Copyright 2018-2026 the Deno authors. MIT license.

#![allow(non_upper_case_globals, reason = "native code")]
#![deny(unsafe_op_in_unsafe_fn)]

use std::ptr::NonNull;

use napi_sym::napi_sym;
use std::ffi::c_int;

use super::util::check_new_from_utf8;
use super::util::check_new_from_utf8_len;
use super::util::get_array_buffer_ptr;
use super::util::make_external_backing_store;
use super::util::napi_clear_last_error;
use super::util::napi_set_last_error;
use super::util::v8_name_from_property_descriptor;
use crate::check_arg;
use crate::check_env;
use crate::napi::function::CallbackInfo;
use crate::napi::function::CallbackInfoScope;
use crate::napi::function::create_function;
use crate::napi::function::create_function_template;
use crate::napi::*;

#[derive(Debug, Clone, Copy, PartialEq)]
enum ReferenceOwnership {
    Runtime,
    Userland,
}

enum ReferenceState {
    Strong(v8::Global<v8::Value>),
    Weak(v8::Weak<v8::Value>),
}

struct Reference {
    env: *mut Env,
    state: ReferenceState,
    ref_count: u32,
    ownership: ReferenceOwnership,
    finalize_cb: Option<napi_finalize>,
    finalize_data: *mut c_void,
    finalize_hint: *mut c_void,
}

impl Reference {
    fn new(
        env: *mut Env,
        value: v8::Local<v8::Value>,
        initial_ref_count: u32,
        ownership: ReferenceOwnership,
        finalize_cb: Option<napi_finalize>,
        finalize_data: *mut c_void,
        finalize_hint: *mut c_void,
    ) -> Box<Self> {
        let isolate = unsafe { (*env).isolate() };

        let mut reference = Box::new(Reference {
            env,
            state: ReferenceState::Strong(v8::Global::new(isolate, value)),
            ref_count: initial_ref_count,
            ownership,
            finalize_cb,
            finalize_data,
            finalize_hint,
        });

        if initial_ref_count == 0 {
            reference.set_weak();
        }

        reference
    }

    fn ref_(&mut self) -> u32 {
        self.ref_count += 1;
        if self.ref_count == 1 {
            self.set_strong();
        }
        self.ref_count
    }

    fn unref(&mut self) -> u32 {
        let old_ref_count = self.ref_count;
        if self.ref_count > 0 {
            self.ref_count -= 1;
        }
        if old_ref_count == 1 && self.ref_count == 0 {
            self.set_weak();
        }
        self.ref_count
    }

    fn reset(&mut self) {
        self.finalize_cb = None;
        self.finalize_data = std::ptr::null_mut();
        self.finalize_hint = std::ptr::null_mut();
    }

    fn set_strong(&mut self) {
        if let ReferenceState::Weak(w) = &self.state {
            let isolate = unsafe { (*self.env).isolate() };
            if let Some(g) = w.to_global(isolate) {
                self.state = ReferenceState::Strong(g);
            }
        }
    }

    fn set_weak(&mut self) {
        let reference = self as *mut Reference;
        if let ReferenceState::Strong(g) = &self.state {
            let cb = Box::new(move |_: &mut v8::Isolate| Reference::weak_callback(reference));
            let isolate = unsafe { (*self.env).isolate() };
            self.state = ReferenceState::Weak(v8::Weak::with_finalizer(isolate, g, cb));
        }
    }

    fn weak_callback(reference: *mut Reference) {
        let reference = unsafe { &mut *reference };

        let finalize_cb = reference.finalize_cb;
        let finalize_data = reference.finalize_data;
        let finalize_hint = reference.finalize_hint;
        let ownership = reference.ownership;
        let env_ptr = reference.env;
        reference.reset();

        if let Some(finalize_cb) = finalize_cb {
            unsafe {
                Env::defer_gc_finalizer(env_ptr, finalize_cb, finalize_data, finalize_hint);
            }
        }

        if ownership == ReferenceOwnership::Runtime {
            unsafe { drop(Reference::from_raw(reference)) }
        }
    }

    fn into_raw(r: Box<Reference>) -> *mut Reference {
        Box::into_raw(r)
    }

    unsafe fn from_raw(r: *mut Reference) -> Box<Reference> {
        unsafe { Box::from_raw(r) }
    }

    unsafe fn remove(r: *mut Reference) {
        let r = unsafe { &mut *r };
        if r.ownership == ReferenceOwnership::Userland {
            r.reset();
        } else {
            unsafe { drop(Reference::from_raw(r)) }
        }
    }
}

#[napi_sym]
fn napi_get_last_error_info(env: *mut Env, result: *mut *const napi_extended_error_info) -> napi_status {
    let env = check_env!(env);
    check_arg!(env, result);

    if env.last_error.error_code.get() == napi_ok {
        napi_clear_last_error(env);
    } else {
        env.last_error.error_message = ERROR_MESSAGES[env.last_error.error_code.get() as usize].as_ptr();
    }

    put!(result, &env.last_error);

    napi_ok
}

#[napi_sym]
fn napi_create_function<'s>(
    env: &'s mut Env,
    name: *const c_char,
    length: usize,
    cb: Option<napi_callback>,
    data: *mut c_void,
    result: *mut napi_value<'s>,
) -> napi_status {
    let env_ptr = env as *mut Env;
    check_arg!(env, result);
    check_arg!(env, cb);

    let name = if !name.is_null() {
        match unsafe { check_new_from_utf8_len(env, name, length) } {
            Ok(s) => Some(s),
            Err(status) => return status,
        }
    } else {
        None
    };

    unsafe {
        v8::callback_scope!(unsafe scope, env.context());
        *result = create_function(scope, env_ptr, name, cb.unwrap(), data).into();
    }

    napi_ok
}

#[napi_sym]
#[allow(clippy::too_many_arguments, reason = "matches Node-API signature")]
fn napi_define_class<'s>(
    env: &'s mut Env,
    utf8name: *const c_char,
    length: usize,
    constructor: Option<napi_callback>,
    callback_data: *mut c_void,
    property_count: usize,
    properties: *const napi_property_descriptor,
    result: *mut napi_value<'s>,
) -> napi_status {
    let env_ptr = env as *mut Env;
    check_arg!(env, result);
    check_arg!(env, constructor);

    if property_count > 0 {
        check_arg!(env, properties);
    }

    let name = match unsafe { check_new_from_utf8_len(env, utf8name, length) } {
        Ok(string) => string,
        Err(status) => return status,
    };

    v8::callback_scope!(unsafe scope, env.context());

    let tpl = { create_function_template(scope, env_ptr, Some(name), constructor.unwrap(), callback_data) };

    let napi_properties: &[napi_property_descriptor] = if property_count > 0 { unsafe { std::slice::from_raw_parts(properties, property_count) } } else { &[] };
    let mut static_property_count = 0;

    for p in napi_properties {
        if p.attributes & napi_static != 0 {
            static_property_count += 1;
            continue;
        }

        let name = match unsafe { v8_name_from_property_descriptor(env_ptr, p) } {
            Ok(name) => name,
            Err(status) => return status,
        };

        let mut accessor_property = v8::PropertyAttribute::NONE;

        if p.attributes & napi_enumerable == 0 {
            accessor_property = accessor_property | v8::PropertyAttribute::DONT_ENUM;
        }
        if p.attributes & napi_configurable == 0 {
            accessor_property = accessor_property | v8::PropertyAttribute::DONT_DELETE;
        }

        if p.getter.is_some() || p.setter.is_some() {
            let getter = p.getter.map(|g| create_function_template(scope, env_ptr, None, g, p.data));
            let setter = p.setter.map(|s| create_function_template(scope, env_ptr, None, s, p.data));
            let proto = tpl.prototype_template(scope);
            proto.set_accessor_property(name, getter, setter, accessor_property);
        } else if let Some(method) = p.method {
            let function = create_function_template(scope, env_ptr, None, method, p.data);
            let proto = tpl.prototype_template(scope);
            proto.set_with_attr(name, function.into(), accessor_property);
        } else {
            let proto = tpl.prototype_template(scope);
            if (p.attributes & napi_writable) == 0 {
                accessor_property = accessor_property | v8::PropertyAttribute::READ_ONLY;
            }
            proto.set_with_attr(name, p.value.unwrap().into(), accessor_property);
        }
    }

    let value: v8::Local<v8::Value> = tpl.get_function(scope).unwrap().into();

    put!(result, value.into());

    if static_property_count > 0 {
        let mut static_descriptors = Vec::with_capacity(static_property_count);

        for p in napi_properties {
            if p.attributes & napi_static != 0 {
                static_descriptors.push(*p);
            }
        }

        crate::status_call!(unsafe { napi_define_properties(env_ptr, *result, static_descriptors.len(), static_descriptors.as_ptr(),) });
    }

    napi_ok
}

#[napi_sym]
fn napi_get_property_names<'s>(env: &'s mut Env, object: napi_value, result: *mut napi_value<'s>) -> napi_status {
    check_arg!(env, result);

    v8::callback_scope!(unsafe scope, env.context());

    let obj = object!(scope, object);

    let filter = v8::GetPropertyNamesArgsBuilder::new()
        .mode(v8::KeyCollectionMode::IncludePrototypes)
        .property_filter(v8::PropertyFilter::ONLY_ENUMERABLE | v8::PropertyFilter::SKIP_SYMBOLS)
        .index_filter(v8::IndexFilter::IncludeIndices)
        .key_conversion(v8::KeyConversionMode::ConvertToString)
        .build();

    let Some(property_names) = obj.get_property_names(scope, filter) else {
        return napi_generic_failure;
    };

    put!(result, property_names.into());

    napi_ok
}

#[napi_sym]
fn napi_set_property(env: &mut Env, object: napi_value, key: napi_value, value: napi_value) -> napi_status {
    check_arg!(env, key);
    check_arg!(env, value);

    v8::callback_scope!(unsafe scope, env.context());

    let object = object!(scope, object);

    if object.set(scope, key.unwrap(), value.unwrap()).is_none() {
        return napi_generic_failure;
    };

    napi_ok
}

#[napi_sym]
fn napi_has_property(env: &mut Env, object: napi_value, key: napi_value, result: *mut bool) -> napi_status {
    check_arg!(env, key);
    check_arg!(env, result);

    v8::callback_scope!(unsafe scope, env.context());

    let object = object!(scope, object);

    let Some(has) = object.has(scope, key.unwrap()) else {
        return napi_generic_failure;
    };

    put!(result, has);

    napi_ok
}

#[napi_sym]
fn napi_get_property<'s>(env: &'s mut Env, object: napi_value, key: napi_value, result: *mut napi_value<'s>) -> napi_status {
    check_arg!(env, key);
    check_arg!(env, result);

    v8::callback_scope!(unsafe scope, env.context());

    let object = object!(scope, object);

    let Some(value) = object.get(scope, key.unwrap()) else {
        return napi_generic_failure;
    };

    put!(result, value.into());

    napi_ok
}

#[napi_sym]
fn napi_delete_property(env: &mut Env, object: napi_value, key: napi_value, result: *mut bool) -> napi_status {
    check_arg!(env, key);

    v8::callback_scope!(unsafe scope, env.context());

    let object = object!(scope, object);

    let Some(deleted) = object.delete(scope, key.unwrap()) else {
        return napi_generic_failure;
    };

    put_opt!(result, deleted);

    napi_ok
}

#[napi_sym]
fn napi_has_own_property(env: &mut Env, object: napi_value, key: napi_value, result: *mut bool) -> napi_status {
    check_arg!(env, key);
    check_arg!(env, result);

    v8::callback_scope!(unsafe scope, env.context());

    let object = object!(scope, object);

    let Ok(key) = v8::Local::<v8::Name>::try_from(key.unwrap()) else {
        return napi_name_expected;
    };

    let Some(has_own) = object.has_own_property(scope, key) else {
        return napi_generic_failure;
    };

    put!(result, has_own);

    napi_ok
}

#[napi_sym]
fn napi_has_named_property<'s>(env: &'s mut Env, object: napi_value<'s>, utf8name: *const c_char, result: *mut bool) -> napi_status {
    let env_ptr = env as *mut Env;
    check_arg!(env, result);

    v8::callback_scope!(unsafe scope, env.context());
    let object = object!(scope, object);

    let key = match unsafe { check_new_from_utf8(env_ptr, utf8name) } {
        Ok(key) => key,
        Err(status) => return status,
    };

    let Some(has_property) = object.has(scope, key.into()) else {
        return napi_generic_failure;
    };

    put!(result, has_property);

    napi_ok
}

#[napi_sym]
fn napi_set_named_property<'s>(env: &'s mut Env, object: napi_value<'s>, utf8name: *const c_char, value: napi_value<'s>) -> napi_status {
    check_arg!(env, value);
    let env_ptr = env as *mut Env;
    v8::callback_scope!(unsafe scope, env.context());

    let object = object!(scope, object);

    let key = match unsafe { check_new_from_utf8(env_ptr, utf8name) } {
        Ok(key) => key,
        Err(status) => return status,
    };

    let value = value.unwrap();

    if !object.set(scope, key.into(), value).unwrap_or(false) {
        return napi_generic_failure;
    }

    napi_ok
}

#[napi_sym]
fn napi_get_named_property<'s>(env: &'s mut Env, object: napi_value<'s>, utf8name: *const c_char, result: *mut napi_value<'s>) -> napi_status {
    check_arg!(env, result);
    let env_ptr = env as *mut Env;

    v8::callback_scope!(unsafe scope, env.context());
    let object = object!(scope, object);

    let key = match unsafe { check_new_from_utf8(env_ptr, utf8name) } {
        Ok(key) => key,
        Err(status) => return status,
    };

    let Some(value) = object.get(scope, key.into()) else {
        return napi_generic_failure;
    };

    put!(result, value.into());

    napi_ok
}

#[napi_sym]
fn napi_set_element<'s>(env: &'s mut Env, object: napi_value<'s>, index: u32, value: napi_value<'s>) -> napi_status {
    check_arg!(env, value);

    v8::callback_scope!(unsafe scope, env.context());

    let object = object!(scope, object);

    if !object.set_index(scope, index, value.unwrap()).unwrap_or(false) {
        return napi_generic_failure;
    }

    napi_ok
}

#[napi_sym]
fn napi_has_element(env: &mut Env, object: napi_value, index: u32, result: *mut bool) -> napi_status {
    check_arg!(env, result);

    v8::callback_scope!(unsafe scope, env.context());

    let object = object!(scope, object);

    let Some(has) = object.has_index(scope, index) else {
        return napi_generic_failure;
    };

    put!(result, has);

    napi_ok
}

#[napi_sym]
fn napi_get_element<'s>(env: &'s mut Env, object: napi_value, index: u32, result: *mut napi_value<'s>) -> napi_status {
    check_arg!(env, result);

    v8::callback_scope!(unsafe scope, env.context());

    let object = object!(scope, object);

    let Some(value) = object.get_index(scope, index) else {
        return napi_generic_failure;
    };

    put!(result, value.into());

    napi_ok
}

#[napi_sym]
fn napi_delete_element(env: &mut Env, object: napi_value, index: u32, result: *mut bool) -> napi_status {
    v8::callback_scope!(unsafe scope, env.context());

    let object = object!(scope, object);

    let Some(deleted) = object.delete_index(scope, index) else {
        return napi_generic_failure;
    };

    put_opt!(result, deleted);

    napi_ok
}

#[napi_sym]
fn napi_define_properties(env: &mut Env, object: napi_value, property_count: usize, properties: *const napi_property_descriptor) -> napi_status {
    let env_ptr = env as *mut Env;

    if property_count > 0 {
        check_arg!(env, properties);
    }

    v8::callback_scope!(unsafe scope, env.context());

    let object = object!(scope, object);

    let properties = if property_count == 0 { &[] } else { unsafe { std::slice::from_raw_parts(properties, property_count) } };
    for property in properties {
        let property_name = match unsafe { v8_name_from_property_descriptor(env_ptr, property) } {
            Ok(name) => name,
            Err(status) => return status,
        };

        let writable = property.attributes & napi_writable != 0;
        let enumerable = property.attributes & napi_enumerable != 0;
        let configurable = property.attributes & napi_configurable != 0;

        let (desc, failure) = if property.getter.is_some() || property.setter.is_some() {
            let getter: v8::Local<v8::Value> = match property.getter {
                Some(getter) => create_function(scope, env_ptr, None, getter, property.data).into(),
                None => v8::undefined(scope).into(),
            };
            let setter: v8::Local<v8::Value> = match property.setter {
                Some(setter) => create_function(scope, env_ptr, None, setter, property.data).into(),
                None => v8::undefined(scope).into(),
            };
            (v8::PropertyDescriptor::new_from_get_set(getter, setter), napi_invalid_arg)
        } else if let Some(method) = property.method {
            let method = create_function(scope, env_ptr, None, method, property.data);
            (v8::PropertyDescriptor::new_from_value_writable(method.into(), writable), napi_generic_failure)
        } else if enumerable & writable & configurable {
            if !object.create_data_property(scope, property_name, property.value.unwrap()).unwrap_or(false) {
                return napi_invalid_arg;
            }
            continue;
        } else {
            (v8::PropertyDescriptor::new_from_value_writable(property.value.unwrap(), writable), napi_invalid_arg)
        };

        let mut desc = desc;
        desc.set_enumerable(enumerable);
        desc.set_configurable(configurable);
        if !object.define_property(scope, property_name, &desc).unwrap_or(false) {
            return failure;
        }
    }

    napi_ok
}

napi_is! {
    napi_is_array is_array;
    napi_is_error is_native_error;
    napi_is_arraybuffer is_array_buffer;
    napi_is_promise is_promise;
}

#[napi_sym]
fn napi_get_array_length(env: &mut Env, value: napi_value, result: *mut u32) -> napi_status {
    check_arg!(env, value);
    check_arg!(env, result);

    let value = value.unwrap();

    match v8::Local::<v8::Array>::try_from(value) {
        Ok(array) => {
            put!(result, array.length());
            napi_ok
        }
        Err(_) => napi_array_expected,
    }
}

#[napi_sym]
fn napi_strict_equals(env: &mut Env, lhs: napi_value, rhs: napi_value, result: *mut bool) -> napi_status {
    check_arg!(env, lhs);
    check_arg!(env, rhs);
    check_arg!(env, result);

    put!(result, lhs.unwrap().strict_equals(rhs.unwrap()));

    napi_ok
}

#[napi_sym]
fn napi_get_prototype<'s>(env: &'s mut Env, object: napi_value, result: *mut napi_value<'s>) -> napi_status {
    check_arg!(env, result);

    v8::callback_scope!(unsafe scope, env.context());

    let object = object!(scope, object);

    let Some(proto) = object.get_prototype(scope) else {
        return napi_generic_failure;
    };

    put!(result, proto.into());

    napi_ok
}

macro_rules! napi_make {
    ($($name:ident($($arg:ident: $ty:ty),*) |$env:ident $(, $scope:ident)?| $make:expr;)*) => {$(
        #[napi_sym]
        fn $name(env_ptr: *mut Env, $($arg: $ty,)* result: *mut napi_value) -> napi_status {
            let $env = check_env!(env_ptr);
            check_arg!($env, result);
            $(v8::callback_scope!(unsafe $scope, $env.context());)?
            put!(result, $make.into());
            napi_clear_last_error(env_ptr)
        }
    )*};
}

napi_make! {
    napi_create_object() |env, scope| v8::Object::new(scope);
    napi_create_array() |env, scope| v8::Array::new(scope, 0);
    napi_create_array_with_length(length: usize) |env, scope| v8::Array::new(scope, length as _);
    napi_create_double(value: f64) |env, scope| v8::Number::new(scope, value);
    napi_create_int32(value: i32) |env, scope| v8::Integer::new(scope, value);
    napi_create_uint32(value: u32) |env, scope| v8::Integer::new_from_unsigned(scope, value);
    napi_create_int64(value: i64) |env, scope| v8::Number::new(scope, value as _);
    napi_create_bigint_int64(value: i64) |env, scope| v8::BigInt::new_from_i64(scope, value);
    napi_create_bigint_uint64(value: u64) |env, scope| v8::BigInt::new_from_u64(scope, value);
    napi_get_boolean(value: bool) |env| v8::Boolean::new(env.isolate(), value);
    napi_get_undefined() |env| v8::undefined(env.isolate());
    napi_get_null() |env| v8::null(env.isolate());
    napi_get_global() |env, scope| v8::Local::new(scope, &env.global);
}

fn create_string(env_ptr: *mut Env, string: *const c_char, length: usize, result: *mut napi_value, latin1: bool) -> napi_status {
    let env = check_env!(env_ptr);
    check_arg!(env, result);
    if length > 0 {
        check_arg!(env, string);
    }
    crate::return_status_if_false!(env, (length == NAPI_AUTO_LENGTH) || length <= c_int::MAX as usize, napi_invalid_arg);

    let buffer = if length > 0 {
        unsafe { std::slice::from_raw_parts(string as _, if length == NAPI_AUTO_LENGTH { std::ffi::CStr::from_ptr(string).to_bytes().len() } else { length }) }
    } else {
        &[]
    };

    let Some(string) = ({
        v8::callback_scope!(unsafe scope, env.context());
        if latin1 {
            v8::String::new_from_one_byte(scope, buffer, v8::NewStringType::Normal)
        } else {
            v8::String::new_from_utf8(scope, buffer, v8::NewStringType::Normal)
        }
    }) else {
        return napi_set_last_error(env_ptr, napi_generic_failure);
    };

    put!(result, string.into());

    napi_clear_last_error(env_ptr)
}

#[napi_sym]
fn napi_create_string_latin1(env_ptr: *mut Env, string: *const c_char, length: usize, result: *mut napi_value) -> napi_status {
    create_string(env_ptr, string, length, result, true)
}

#[napi_sym]
pub(crate) fn napi_create_string_utf8(env_ptr: *mut Env, string: *const c_char, length: usize, result: *mut napi_value) -> napi_status {
    create_string(env_ptr, string, length, result, false)
}

#[napi_sym]
pub(crate) fn napi_create_string_utf16(env_ptr: *mut Env, string: *const u16, length: usize, result: *mut napi_value) -> napi_status {
    let env = check_env!(env_ptr);
    check_arg!(env, result);
    if length > 0 {
        check_arg!(env, string);
    }

    let length = if length == NAPI_AUTO_LENGTH {
        let mut end = 0;
        while end <= c_int::MAX as usize && unsafe { string.add(end).read() } != 0 {
            end += 1;
        }
        end
    } else {
        length
    };
    crate::return_status_if_false!(env, length <= c_int::MAX as usize, napi_invalid_arg);

    let buffer = if length == 0 { &[] } else { unsafe { std::slice::from_raw_parts(string, length) } };
    v8::callback_scope!(unsafe scope, env.context());
    let Some(value) = v8::String::new_from_two_byte(scope, buffer, v8::NewStringType::Normal) else {
        return napi_set_last_error(env_ptr, napi_generic_failure);
    };
    put!(result, value.into());
    napi_clear_last_error(env_ptr)
}

#[napi_sym]
fn napi_create_bigint_words<'s>(env: &'s mut Env, sign_bit: bool, word_count: usize, words: *const u64, result: *mut napi_value<'s>) -> napi_status {
    check_arg!(env, words);
    check_arg!(env, result);

    if word_count > c_int::MAX as usize {
        return napi_invalid_arg;
    }

    v8::callback_scope!(unsafe scope, env.context());
    match v8::BigInt::new_from_words(scope, sign_bit, unsafe { std::slice::from_raw_parts(words, word_count) }) {
        Some(value) => put!(result, value.into()),
        None => return napi_generic_failure,
    }

    napi_ok
}

fn set_code(scope: &mut v8::PinScope, error: v8::Local<v8::Value>, code: Option<v8::Local<v8::Value>>) -> bool {
    let Some(code) = code else {
        return true;
    };
    let error: v8::Local<v8::Object> = error.try_into().unwrap();
    let key = v8::String::new(scope, "code").unwrap();
    error.set(scope, key.into(), code).unwrap_or(false)
}

macro_rules! napi_create_error_impl {
    ($($name:ident $error:ident;)*) => {$(
        #[napi_sym]
        fn $name(env_ptr: *mut Env, code: napi_value, msg: napi_value, result: *mut napi_value) -> napi_status {
            let env = check_env!(env_ptr);
            check_arg!(env, msg);
            check_arg!(env, result);
            let Some(message) = msg.and_then(|v| v8::Local::<v8::String>::try_from(v).ok()) else {
                return napi_set_last_error(env_ptr, napi_string_expected);
            };
            v8::callback_scope!(unsafe scope, env.context());
            let error = v8::Exception::$error(scope, message);
            if !set_code(scope, error, *code) {
                return napi_set_last_error(env_ptr, napi_generic_failure);
            }
            put!(result, error.into());
            napi_clear_last_error(env_ptr)
        }
    )*};
}

napi_create_error_impl! {
    napi_create_error error;
    napi_create_type_error type_error;
    napi_create_range_error range_error;
}

pub fn get_value_type(value: v8::Local<v8::Value>) -> Option<napi_valuetype> {
    if value.is_number() {
        Some(napi_number)
    } else if value.is_big_int() {
        Some(napi_bigint)
    } else if value.is_string() {
        Some(napi_string)
    } else if value.is_function() {
        Some(napi_function)
    } else if value.is_external() {
        Some(napi_external)
    } else if value.is_object() {
        Some(napi_object)
    } else if value.is_boolean() {
        Some(napi_boolean)
    } else if value.is_undefined() {
        Some(napi_undefined)
    } else if value.is_symbol() {
        Some(napi_symbol)
    } else if value.is_null() {
        Some(napi_null)
    } else {
        None
    }
}

#[napi_sym]
fn napi_typeof(env: *mut Env, value: napi_value, result: *mut napi_valuetype) -> napi_status {
    let env = check_env!(env);
    check_arg!(env, value);
    check_arg!(env, result);

    let Some(ty) = get_value_type(value.unwrap()) else {
        return napi_set_last_error(env, napi_invalid_arg);
    };

    put!(result, ty);

    napi_clear_last_error(env)
}

#[napi_sym]
fn napi_get_cb_info(
    env: *mut Env,
    cbinfo: napi_callback_info,
    argc: *mut i32,
    argv: *mut napi_value,
    this_arg: *mut napi_value,
    data: *mut *mut c_void,
) -> napi_status {
    let env = check_env!(env);
    check_arg!(env, cbinfo);

    let cbinfo: &CallbackInfoScope = unsafe { &*(cbinfo as *const CallbackInfoScope) };
    let function_info: &CallbackInfo = unsafe { &*cbinfo.function_info };
    let args = unsafe { &*(cbinfo.args as *const v8::FunctionCallbackArguments) };

    if !argv.is_null() {
        check_arg!(env, argc);
        let argc = unsafe { *argc as usize };
        for i in 0..argc {
            let arg = args.get(i as _);
            put!(argv.add(i), arg.into());
        }
    }

    put_opt!(argc, args.length());

    put_opt!(this_arg, args.this().into());

    put_opt!(data, function_info.data);

    napi_clear_last_error(env);
    napi_ok
}

#[napi_sym]
fn napi_call_function<'s>(
    env: &'s mut Env,
    recv: napi_value<'s>,
    func: napi_value<'s>,
    argc: usize,
    argv: *const napi_value<'s>,
    result: *mut napi_value<'s>,
) -> napi_status {
    check_arg!(env, recv);
    let args = if argc > 0 {
        check_arg!(env, argv);
        unsafe { std::slice::from_raw_parts(argv as *mut v8::Local<v8::Value>, argc) }
    } else {
        &[]
    };

    let Some(func) = func.and_then(|f| v8::Local::<v8::Function>::try_from(f).ok()) else {
        return napi_function_expected;
    };

    v8::callback_scope!(unsafe scope, env.context());
    let Some(v) = func.call(scope, recv.unwrap(), args) else {
        return napi_generic_failure;
    };

    put_opt!(result, v.into());

    napi_ok
}

#[napi_sym]
fn napi_throw(env: *mut Env, error: napi_value) -> napi_status {
    let env = check_env!(env);
    check_arg!(env, error);

    if env.last_exception.is_some() {
        return napi_pending_exception;
    }

    let error = {
        let error = error.unwrap();
        v8::callback_scope!(unsafe scope, env.context());
        v8::Global::new(scope, error)
    };
    env.last_exception = Some(error);

    napi_clear_last_error(env)
}

macro_rules! napi_throw_error_impl {
    ($($name:ident $error:ident;)*) => {$(
        #[napi_sym]
        fn $name(env: *mut Env, code: *const c_char, msg: *const c_char) -> napi_status {
            let env = check_env!(env);
            let env_ptr = env as *mut Env;
            if env.last_exception.is_some() {
                return napi_pending_exception;
            }
            let message = match unsafe { check_new_from_utf8(env_ptr, msg) } {
                Ok(s) => s,
                Err(status) => return status,
            };
            let code = if code.is_null() {
                None
            } else {
                match unsafe { check_new_from_utf8(env_ptr, code) } {
                    Ok(s) => Some(s.into()),
                    Err(status) => return napi_set_last_error(env_ptr, status),
                }
            };
            let error = {
                v8::callback_scope!(unsafe scope, env.context());
                let error = v8::Exception::$error(scope, message);
                if !set_code(scope, error, code) {
                    return napi_set_last_error(env_ptr, napi_generic_failure);
                }
                v8::Global::new(scope, error)
            };
            env.last_exception = Some(error);
            napi_clear_last_error(env_ptr)
        }
    )*};
}

napi_throw_error_impl! {
    napi_throw_error error;
    napi_throw_type_error type_error;
    napi_throw_range_error range_error;
}

macro_rules! napi_get_value {
    ($($name:ident($ty:ty) $expected:ident |$value:ident $(, $scope:ident)?| $get:expr;)*) => {$(
        #[napi_sym]
        fn $name(env_ptr: *mut Env, $value: napi_value, result: *mut $ty) -> napi_status {
            let env = check_env!(env_ptr);
            check_arg!(env, $value);
            check_arg!(env, result);
            $(v8::callback_scope!(unsafe $scope, env.context());)?
            let Some(got) = ($get) else {
                return napi_set_last_error(env_ptr, $expected);
            };
            put!(result, got);
            napi_clear_last_error(env_ptr)
        }
    )*};
}

napi_get_value! {
    napi_get_value_double(f64) napi_number_expected |value| value.and_then(|v| v8::Local::<v8::Number>::try_from(v).ok()).map(|n| n.value());
    napi_get_value_int32(i32) napi_number_expected |value, scope| {
        let value = value.unwrap();
        value.try_cast::<v8::Int32>().map(|v| v.value()).ok().or_else(|| value.int32_value(scope))
    };
    napi_get_value_uint32(u32) napi_number_expected |value, scope| {
        let value = value.unwrap();
        value.try_cast::<v8::Uint32>().map(|v| v.value()).ok().or_else(|| value.uint32_value(scope))
    };
    napi_get_value_int64(i64) napi_number_expected |value| {
        value.and_then(|v| v8::Local::<v8::Number>::try_from(v).ok()).map(|n| if n.value().is_finite() { n.value() as _ } else { 0 })
    };
    napi_get_value_bool(bool) napi_boolean_expected |value| value.and_then(|v| v8::Local::<v8::Boolean>::try_from(v).ok()).map(|b| b.is_true());
}

macro_rules! napi_get_value_bigint {
    ($($name:ident($ty:ty) $words:ident;)*) => {$(
        #[napi_sym]
        fn $name(env_ptr: *mut Env, value: napi_value, result: *mut $ty, lossless: *mut bool) -> napi_status {
            let env = check_env!(env_ptr);
            check_arg!(env, value);
            check_arg!(env, result);
            check_arg!(env, lossless);
            let Some(bigint) = value.and_then(|v| v8::Local::<v8::BigInt>::try_from(v).ok()) else {
                return napi_set_last_error(env_ptr, napi_bigint_expected);
            };
            let (value, exact) = bigint.$words();
            put!(result, value);
            put!(lossless, exact);
            napi_clear_last_error(env_ptr)
        }
    )*};
}

napi_get_value_bigint! {
    napi_get_value_bigint_int64(i64) i64_value;
    napi_get_value_bigint_uint64(u64) u64_value;
}

#[napi_sym]
fn napi_get_value_bigint_words(env_ptr: *mut Env, value: napi_value, sign_bit: *mut i32, word_count: *mut usize, words: *mut u64) -> napi_status {
    let env = check_env!(env_ptr);
    check_arg!(env, value);
    check_arg!(env, word_count);

    let Some(bigint) = value.and_then(|v| v8::Local::<v8::BigInt>::try_from(v).ok()) else {
        return napi_set_last_error(env_ptr, napi_bigint_expected);
    };

    let word_count_int;

    if sign_bit.is_null() && words.is_null() {
        word_count_int = bigint.word_count();
    } else {
        check_arg!(env, sign_bit);
        check_arg!(env, words);
        let out_words = unsafe { std::slice::from_raw_parts_mut(words, *word_count) };
        let (sign, slice_) = bigint.to_words_array(out_words);
        word_count_int = slice_.len();
        put!(sign_bit, sign as i32);
    }

    put!(word_count, word_count_int);

    return napi_clear_last_error(env_ptr);
}

#[allow(deprecated, reason = "needed for compatibility")]
#[napi_sym]
fn napi_get_value_string_utf8(env_ptr: *mut Env, value: napi_value, buf: *mut u8, bufsize: usize, result: *mut usize) -> napi_status {
    let env = check_env!(env_ptr);
    check_arg!(env, value);

    v8::callback_scope!(unsafe scope, env.context());
    let Some(value) = value.and_then(|v| v8::Local::<v8::String>::try_from(v).ok()) else {
        return napi_set_last_error(env_ptr, napi_string_expected);
    };

    if buf.is_null() {
        check_arg!(env, result);
        put!(result, value.utf8_length(scope));
    } else if bufsize != 0 {
        let buffer = unsafe { std::slice::from_raw_parts_mut(buf as _, bufsize - 1) };
        let copied = value.write_utf8_v2(scope, buffer, v8::WriteFlags::kReplaceInvalidUtf8, None);
        unsafe {
            buf.add(copied).write(0);
        }
        put_opt!(result, copied);
    } else if !result.is_null() {
        put!(result, 0);
    }

    napi_clear_last_error(env_ptr)
}

#[napi_sym]
fn napi_coerce_to_string<'s>(env: &'s mut Env, value: napi_value, result: *mut napi_value<'s>) -> napi_status {
    check_arg!(env, value);
    check_arg!(env, result);

    v8::callback_scope!(unsafe scope, env.context());
    let Some(coerced) = value.unwrap().to_string(scope) else {
        return napi_string_expected;
    };

    put!(result, coerced.into());

    napi_ok
}

#[napi_sym]
fn napi_wrap(
    env: &mut Env,
    js_object: napi_value,
    native_object: *mut c_void,
    finalize_cb: Option<napi_finalize>,
    finalize_hint: *mut c_void,
    result: *mut napi_ref,
) -> napi_status {
    check_arg!(env, js_object);
    let env_ptr = env as *mut Env;

    let Some(obj) = js_object.and_then(|v| v8::Local::<v8::Object>::try_from(v).ok()) else {
        return napi_invalid_arg;
    };

    v8::callback_scope!(unsafe scope, env.context());
    let napi_wrap = v8::Local::new(scope, &env.shared().napi_wrap);

    if obj.has_private(scope, napi_wrap).unwrap_or(false) {
        return napi_invalid_arg;
    }

    if !result.is_null() {
        check_arg!(env, finalize_cb);
    }

    let ownership = if result.is_null() { ReferenceOwnership::Runtime } else { ReferenceOwnership::Userland };
    let reference = Reference::new(env_ptr, obj.into(), 0, ownership, finalize_cb, native_object, finalize_hint);

    let reference = Reference::into_raw(reference) as *mut c_void;

    if !result.is_null() {
        check_arg!(env, finalize_cb);
        put!(result, reference);
    }

    let external = v8::External::new(scope, reference);
    assert!(obj.set_private(scope, napi_wrap, external.into()).unwrap());

    napi_ok
}

fn unwrap(env: &mut Env, obj: napi_value, result: *mut *mut c_void, keep: bool) -> napi_status {
    check_arg!(env, obj);
    if keep {
        check_arg!(env, result);
    }

    let Some(obj) = obj.and_then(|v| v8::Local::<v8::Object>::try_from(v).ok()) else {
        return napi_invalid_arg;
    };
    v8::callback_scope!(unsafe scope, env.context());

    let napi_wrap = v8::Local::new(scope, &env.shared().napi_wrap);
    let Some(val) = obj.get_private(scope, napi_wrap) else {
        return napi_invalid_arg;
    };

    let Ok(external) = v8::Local::<v8::External>::try_from(val) else {
        return napi_invalid_arg;
    };

    let reference = external.value() as *mut Reference;
    let reference = unsafe { &mut *reference };

    put_opt!(result, reference.finalize_data);

    if !keep {
        assert!(obj.delete_private(scope, napi_wrap).unwrap_or(false));
        unsafe { Reference::remove(reference) };
    }

    napi_ok
}

#[napi_sym]
fn napi_unwrap(env: &mut Env, obj: napi_value, result: *mut *mut c_void) -> napi_status {
    unwrap(env, obj, result, true)
}

#[napi_sym]
fn napi_remove_wrap(env: &mut Env, obj: napi_value, result: *mut *mut c_void) -> napi_status {
    unwrap(env, obj, result, false)
}

struct ExternalWrapper {
    data: *mut c_void,
    type_tag: Option<napi_type_tag>,
}

#[napi_sym]
fn napi_create_external<'s>(
    env: &'s mut Env,
    data: *mut c_void,
    finalize_cb: Option<napi_finalize>,
    finalize_hint: *mut c_void,
    result: *mut napi_value<'s>,
) -> napi_status {
    let env_ptr = env as *mut Env;
    check_arg!(env, result);

    let wrapper = Box::new(ExternalWrapper { data, type_tag: None });

    let wrapper = Box::into_raw(wrapper);
    v8::callback_scope!(unsafe scope, env.context());
    let external = v8::External::new(scope, wrapper as _);

    if finalize_cb.is_some() {
        Reference::into_raw(Reference::new(env_ptr, external.into(), 0, ReferenceOwnership::Runtime, finalize_cb, data, finalize_hint));
    }

    put!(result, external.into());

    napi_ok
}

#[napi_sym]
fn napi_type_tag_object(env: &mut Env, object_or_external: napi_value, type_tag: *const napi_type_tag) -> napi_status {
    check_arg!(env, object_or_external);
    check_arg!(env, type_tag);

    let val = object_or_external.unwrap();

    if let Ok(external) = v8::Local::<v8::External>::try_from(val) {
        let wrapper_ptr = external.value() as *mut ExternalWrapper;
        let wrapper = unsafe { &mut *wrapper_ptr };
        if wrapper.type_tag.is_some() {
            return napi_invalid_arg;
        }
        wrapper.type_tag = Some(unsafe { *type_tag });
        return napi_ok;
    }

    v8::callback_scope!(unsafe scope, env.context());
    let Some(object) = val.to_object(scope) else {
        return napi_object_expected;
    };

    let key = v8::Local::new(scope, &env.shared().type_tag);

    if object.has_private(scope, key).unwrap_or(false) {
        return napi_invalid_arg;
    }

    let slice = unsafe { std::slice::from_raw_parts(type_tag as *const u64, 2) };
    let Some(tag) = v8::BigInt::new_from_words(scope, false, slice) else {
        return napi_generic_failure;
    };

    if !object.set_private(scope, key, tag.into()).unwrap_or(false) {
        return napi_generic_failure;
    }

    napi_ok
}

#[napi_sym]
fn napi_check_object_type_tag(env: &mut Env, object_or_external: napi_value, type_tag: *const napi_type_tag, result: *mut bool) -> napi_status {
    check_arg!(env, object_or_external);
    check_arg!(env, type_tag);
    check_arg!(env, result);

    let type_tag = unsafe { *type_tag };

    let val = object_or_external.unwrap();

    if let Ok(external) = v8::Local::<v8::External>::try_from(val) {
        let wrapper_ptr = external.value() as *mut ExternalWrapper;
        let wrapper = unsafe { &mut *wrapper_ptr };
        put!(result, wrapper.type_tag == Some(type_tag));
        return napi_ok;
    }

    v8::callback_scope!(unsafe scope, env.context());
    let Some(object) = val.to_object(scope) else {
        return napi_object_expected;
    };

    let key = v8::Local::new(scope, &env.shared().type_tag);

    let Some(val) = object.get_private(scope, key) else {
        return napi_generic_failure;
    };

    put!(result, false);

    if let Ok(bigint) = v8::Local::<v8::BigInt>::try_from(val) {
        let mut words = [0u64; 2];
        let (sign, words) = bigint.to_words_array(&mut words);
        if !sign {
            let pass = if words.len() == 2 {
                type_tag.lower == words[0] && type_tag.upper == words[1]
            } else if words.len() == 1 {
                type_tag.lower == words[0] && type_tag.upper == 0
            } else if words.is_empty() {
                type_tag.lower == 0 && type_tag.upper == 0
            } else {
                false
            };
            put!(result, pass);
        }
    }

    napi_ok
}

#[napi_sym]
fn napi_get_value_external(env: *mut Env, value: napi_value, result: *mut *mut c_void) -> napi_status {
    let env = check_env!(env);
    check_arg!(env, value);
    check_arg!(env, result);

    let Some(external) = value.and_then(|v| v8::Local::<v8::External>::try_from(v).ok()) else {
        return napi_set_last_error(env, napi_invalid_arg);
    };

    let wrapper_ptr = external.value() as *const ExternalWrapper;
    let wrapper = unsafe { &*wrapper_ptr };

    put!(result, wrapper.data);

    napi_clear_last_error(env)
}

#[napi_sym]
fn napi_create_reference(env: *mut Env, value: napi_value, initial_refcount: u32, result: *mut napi_ref) -> napi_status {
    let env = check_env!(env);
    check_arg!(env, value);
    check_arg!(env, result);

    let value = value.unwrap();

    let reference = Reference::new(env, value, initial_refcount, ReferenceOwnership::Userland, None, std::ptr::null_mut(), std::ptr::null_mut());

    let ptr = Reference::into_raw(reference);

    put!(result, ptr as _);

    napi_clear_last_error(env)
}

#[napi_sym]
fn napi_delete_reference(env: *mut Env, ref_: napi_ref) -> napi_status {
    let env = check_env!(env);
    check_arg!(env, ref_);

    let reference = unsafe { Reference::from_raw(ref_ as _) };

    drop(reference);

    napi_clear_last_error(env)
}

#[napi_sym]
fn napi_reference_ref(env: *mut Env, ref_: napi_ref, result: *mut u32) -> napi_status {
    let env = check_env!(env);
    check_arg!(env, ref_);

    let reference = unsafe { &mut *(ref_ as *mut Reference) };

    let count = reference.ref_();

    put_opt!(result, count);

    napi_clear_last_error(env)
}

#[napi_sym]
fn napi_reference_unref(env: *mut Env, ref_: napi_ref, result: *mut u32) -> napi_status {
    let env = check_env!(env);
    check_arg!(env, ref_);

    let reference = unsafe { &mut *(ref_ as *mut Reference) };

    if reference.ref_count == 0 {
        return napi_set_last_error(env, napi_generic_failure);
    }

    let count = reference.unref();

    put_opt!(result, count);

    napi_clear_last_error(env)
}

#[napi_sym]
fn napi_get_reference_value(env_ptr: *mut Env, ref_: napi_ref, result: *mut napi_value) -> napi_status {
    let env = check_env!(env_ptr);
    check_arg!(env, ref_);
    check_arg!(env, result);

    let reference = unsafe { &mut *(ref_ as *mut Reference) };

    v8::callback_scope!(unsafe scope, env.context());

    let value = match &reference.state {
        ReferenceState::Strong(g) => Some(v8::Local::new(scope, g)),
        ReferenceState::Weak(w) => w.to_local(scope),
    };

    put!(result, value.into());

    napi_clear_last_error(env_ptr)
}

#[napi_sym]
fn napi_open_handle_scope(env: *mut Env, _result: *mut napi_handle_scope) -> napi_status {
    let env = check_env!(env);
    napi_clear_last_error(env)
}

#[napi_sym]
fn napi_close_handle_scope(env: *mut Env, _scope: napi_handle_scope) -> napi_status {
    let env = check_env!(env);
    napi_clear_last_error(env)
}

#[napi_sym]
fn napi_new_instance<'s>(env: &'s mut Env, constructor: napi_value, argc: usize, argv: *const napi_value, result: *mut napi_value<'s>) -> napi_status {
    check_arg!(env, constructor);
    if argc > 0 {
        check_arg!(env, argv);
    }
    check_arg!(env, result);

    let Some(func) = constructor.and_then(|v| v8::Local::<v8::Function>::try_from(v).ok()) else {
        return napi_invalid_arg;
    };

    let args = if argc > 0 { unsafe { std::slice::from_raw_parts(argv as *mut v8::Local<v8::Value>, argc) } } else { &[] };

    v8::callback_scope!(unsafe scope, env.context());

    let value_opt = func.new_instance(scope, args);
    let Some(value) = value_opt else {
        return napi_pending_exception;
    };

    put!(result, value.into());

    napi_ok
}

#[napi_sym]
fn napi_is_exception_pending(env_ptr: *mut Env, result: *mut bool) -> napi_status {
    let env = check_env!(env_ptr);
    check_arg!(env, result);

    put!(result, env.last_exception.is_some());

    napi_clear_last_error(env_ptr)
}

#[napi_sym]
fn napi_get_and_clear_last_exception(env_ptr: *mut Env, result: *mut napi_value) -> napi_status {
    let env = check_env!(env_ptr);
    check_arg!(env, result);

    let last_exception = env.last_exception.take();
    v8::callback_scope!(unsafe scope, env.context());
    let ex: v8::Local<v8::Value> = match last_exception {
        Some(last_exception) => v8::Local::new(scope, last_exception),
        _ => v8::undefined(scope).into(),
    };

    put!(result, ex.into());

    napi_clear_last_error(env_ptr)
}

#[napi_sym]
fn napi_create_arraybuffer<'s>(env: &'s mut Env, len: usize, data: *mut *mut c_void, result: *mut napi_value<'s>) -> napi_status {
    check_arg!(env, result);

    v8::callback_scope!(unsafe scope, env.context());
    let buffer = v8::ArrayBuffer::new(scope, len);

    put_opt!(data, get_array_buffer_ptr(buffer));

    put!(result, buffer.into());

    napi_ok
}

#[napi_sym]
fn napi_create_external_arraybuffer<'s>(
    env: &'s mut Env,
    data: *mut c_void,
    byte_length: usize,
    finalize_cb: Option<napi_finalize>,
    finalize_hint: *mut c_void,
    result: *mut napi_value<'s>,
) -> napi_status {
    check_arg!(env, result);

    let store = make_external_backing_store(env, data, byte_length, std::ptr::null_mut(), finalize_cb, finalize_hint);

    v8::callback_scope!(unsafe scope, env.context());
    let ab = v8::ArrayBuffer::with_backing_store(scope, &store.make_shared());
    let value: v8::Local<v8::Value> = ab.into();

    put!(result, value.into());

    napi_ok
}

#[napi_sym]
fn napi_get_arraybuffer_info(env: *mut Env, value: napi_value, data: *mut *mut c_void, length: *mut usize) -> napi_status {
    let env = check_env!(env);
    check_arg!(env, value);

    let Some(buf) = value.and_then(|v| v8::Local::<v8::ArrayBuffer>::try_from(v).ok()) else {
        return napi_set_last_error(env, napi_invalid_arg);
    };

    put_opt!(data, get_array_buffer_ptr(buf));

    put_opt!(length, buf.byte_length());

    napi_ok
}

#[napi_sym]
fn napi_create_promise<'s>(env: &'s mut Env, deferred: *mut napi_deferred, promise: *mut napi_value<'s>) -> napi_status {
    check_arg!(env, deferred);
    check_arg!(env, promise);

    v8::callback_scope!(unsafe scope, env.context());
    let resolver = v8::PromiseResolver::new(scope).unwrap();

    let global = v8::Global::new(scope, resolver);
    let global_ptr = global.into_raw().as_ptr() as napi_deferred;

    let p = resolver.get_promise(scope);

    put!(deferred, global_ptr);

    put!(promise, p.into());

    napi_ok
}

#[napi_sym]
fn napi_resolve_deferred(env: &mut Env, deferred: napi_deferred, result: napi_value) -> napi_status {
    check_arg!(env, result);
    check_arg!(env, deferred);

    v8::callback_scope!(unsafe scope, env.context());
    scope.set_microtasks_policy(v8::MicrotasksPolicy::Explicit);

    let deferred_ptr = unsafe { NonNull::new_unchecked(deferred as *mut v8::PromiseResolver) };
    let global = unsafe { v8::Global::from_raw(scope, deferred_ptr) };

    let resolver = v8::Local::new(scope, global);

    let success = resolver.resolve(scope, result.unwrap()).unwrap_or(false);

    scope.set_microtasks_policy(v8::MicrotasksPolicy::Explicit);

    if success { napi_ok } else { napi_generic_failure }
}

#[napi_sym]
fn napi_reject_deferred(env: &mut Env, deferred: napi_deferred, result: napi_value) -> napi_status {
    check_arg!(env, result);
    check_arg!(env, deferred);

    let deferred_ptr = unsafe { NonNull::new_unchecked(deferred as *mut v8::PromiseResolver) };
    let global = unsafe { v8::Global::from_raw(env.isolate(), deferred_ptr) };
    v8::callback_scope!(unsafe scope, env.context());
    let resolver = v8::Local::new(scope, global);

    if !resolver.reject(scope, result.unwrap()).unwrap_or(false) {
        return napi_generic_failure;
    }

    napi_ok
}

#[napi_sym]
fn napi_run_script<'s>(env: &'s mut Env, script: napi_value, result: *mut napi_value<'s>) -> napi_status {
    check_arg!(env, script);
    check_arg!(env, result);

    let Some(script) = script.and_then(|v| v8::Local::<v8::String>::try_from(v).ok()) else {
        return napi_string_expected;
    };

    v8::callback_scope!(unsafe scope, env.context());
    let Some(script) = v8::Script::compile(scope, script, None) else {
        return napi_generic_failure;
    };

    let Some(rv) = script.run(scope) else {
        return napi_generic_failure;
    };

    put!(result, rv.into());

    napi_ok
}

#[napi_sym]
fn napi_add_finalizer(
    env_ptr: *mut Env,
    value: napi_value,
    finalize_data: *mut c_void,
    finalize_cb: Option<napi_finalize>,
    finalize_hint: *mut c_void,
    result: *mut napi_ref,
) -> napi_status {
    let env = check_env!(env_ptr);
    check_arg!(env, value);
    check_arg!(env, finalize_cb);

    let Some(value) = value.and_then(|v| v8::Local::<v8::Object>::try_from(v).ok()) else {
        return napi_set_last_error(env, napi_invalid_arg);
    };

    let ownership = if result.is_null() { ReferenceOwnership::Runtime } else { ReferenceOwnership::Userland };

    let reference = Reference::new(env, value.into(), 0, ownership, finalize_cb, finalize_data, finalize_hint);

    let reference = Reference::into_raw(reference);

    put_opt!(result, reference as _);

    napi_clear_last_error(env_ptr)
}

#[napi_sym]
fn napi_adjust_external_memory(env: *mut Env, change_in_bytes: i64, adjusted_value: *mut i64) -> napi_status {
    let env = check_env!(env);
    check_arg!(env, adjusted_value);

    put!(adjusted_value, env.isolate().adjust_amount_of_external_allocated_memory(change_in_bytes));

    napi_clear_last_error(env)
}

#[napi_sym]
fn napi_set_instance_data(env: *mut Env, data: *mut c_void, finalize_cb: Option<napi_finalize>, finalize_hint: *mut c_void) -> napi_status {
    let env = check_env!(env);

    env.shared_mut().instance_data = Some(InstanceData { data, finalize_cb, finalize_hint });

    napi_clear_last_error(env)
}

#[napi_sym]
fn napi_get_instance_data(env: *mut Env, data: *mut *mut c_void) -> napi_status {
    let env = check_env!(env);
    check_arg!(env, data);

    let instance_data = match &env.shared().instance_data {
        Some(v) => v.data,
        None => std::ptr::null_mut(),
    };

    put!(data, instance_data);

    napi_clear_last_error(env)
}
