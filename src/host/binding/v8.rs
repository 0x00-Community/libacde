use crate::host::bind;
use crate::host::realm::{self, RealmId};
use crate::host::rt::{self, Msg};

use super::{Args, Buffer, Callback, DEPTH, Delivery, Done, Error, ErrorKind, Hold, Input, Later, Native, Post, Runner, Slab, Store, Table, Value, View};

struct V8Args<'a, 's, 'i> {
    scope: &'a mut v8::PinScope<'s, 'i>,
    args: &'a v8::FunctionCallbackArguments<'s>,
}

impl V8Args<'_, '_, '_> {
    fn index(i: usize) -> i32 {
        i32::try_from(i).unwrap_or(i32::MAX)
    }
}

impl Args for V8Args<'_, '_, '_> {
    fn given(&mut self, i: usize) -> bool {
        !self.args.get(Self::index(i)).is_null_or_undefined()
    }

    fn is_string(&mut self, i: usize) -> bool {
        self.args.get(Self::index(i)).is_string()
    }

    fn is_undefined(&mut self, i: usize) -> bool {
        self.args.get(Self::index(i)).is_undefined()
    }

    fn utf16(&mut self, i: usize) -> Vec<u16> {
        let value = self.args.get(Self::index(i));
        let Some(text) = value.to_string(self.scope) else { return Vec::new() };
        let mut units = vec![0u16; text.length()];
        text.write_v2(self.scope, 0, &mut units, v8::WriteFlags::empty());
        units
    }

    fn input(&mut self, i: usize) -> Input {
        let value = self.args.get(Self::index(i));
        input(self.scope, value, DEPTH)
    }

    fn f64(&mut self, i: usize) -> f64 {
        bind::arg_f64(self.scope, self.args, Self::index(i))
    }

    fn bool(&mut self, i: usize) -> bool {
        bind::arg_bool(self.scope, self.args, Self::index(i))
    }

    fn string(&mut self, i: usize) -> String {
        bind::arg_string(self.scope, self.args, Self::index(i))
    }

    fn bytes(&mut self, i: usize) -> Option<Vec<u8>> {
        bind::bytes(self.args.get(Self::index(i)))
    }

    fn strings(&mut self, i: usize) -> Option<Vec<String>> {
        bind::strings(self.scope, self.args.get(Self::index(i)))
    }

    fn json(&mut self, i: usize) -> Option<serde_json::Value> {
        let value = self.args.get(Self::index(i));
        let text = v8::json::stringify(self.scope, value)?.to_rust_string_lossy(self.scope);
        serde_json::from_str(&text).ok()
    }

    fn with_bytes(&mut self, i: usize, f: &mut dyn FnMut(&[u8])) -> bool {
        bind::with_bytes(self.args.get(Self::index(i)), |bytes| f(bytes)).is_some()
    }

    fn with_bytes_mut(&mut self, i: usize, f: &mut dyn FnMut(&mut [u8])) -> bool {
        let value = self.args.get(Self::index(i));
        let (buffer, offset, len) = if let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(value) {
            (view.buffer(self.scope), view.byte_offset(), view.byte_length())
        } else if let Ok(buffer) = v8::Local::<v8::ArrayBuffer>::try_from(value) {
            (Some(buffer), 0, buffer.byte_length())
        } else {
            return false;
        };
        let Some(buffer) = buffer else { return false };
        match buffer.data() {
            Some(data) => f(unsafe { std::slice::from_raw_parts_mut(data.as_ptr().cast::<u8>().add(offset), len) }),
            None => f(&mut []),
        }
        true
    }

    fn take(&mut self, i: usize) -> Option<Store> {
        let buffer = v8::Local::<v8::ArrayBuffer>::try_from(self.args.get(Self::index(i))).ok().filter(|b| b.is_detachable())?;
        let store = buffer.get_backing_store();
        let (ptr, len) = (store.data().map_or(std::ptr::null_mut(), |p| p.as_ptr().cast::<u8>()), store.byte_length());
        if buffer.detach(None) != Some(true) {
            return None;
        }
        Some(unsafe { Store::from_raw(ptr, len, Box::new(store)) })
    }

    fn detach(&mut self, i: usize) -> bool {
        let buffer = v8::Local::<v8::ArrayBuffer>::try_from(self.args.get(Self::index(i))).ok().filter(|b| b.is_detachable());
        buffer.is_some_and(|buffer| buffer.detach(None) == Some(true))
    }

    fn post(&mut self) -> Post {
        post_here()
    }

    fn hold(&mut self) -> Hold {
        let lp = rt::current();
        lp.keep_alive(true);
        let tx = lp.sender();
        Hold::new(move || _ = tx.send(Msg::Task(Box::new(|_| rt::current().keep_alive(false)))))
    }

    fn exit(&mut self, code: i32) {
        rt::current().exit(code);
        self.scope.terminate_execution();
    }

    fn callback(&mut self, i: usize) -> Option<Callback> {
        let function = v8::Local::<v8::Function>::try_from(self.args.get(Self::index(i))).ok()?;
        let token = CALLBACKS.with(|c| c.borrow_mut().add(v8::Global::new(self.scope, function)));
        let lp = rt::current();
        let (tx, open, id) = (lp.sender(), lp.open(), realm::current());
        let liveness = realm::liveness(id);
        Some(Callback::new(
            move |delivery: Delivery| {
                let deliver = move |scope: &mut v8::PinScope| {
                    delivery.run(|args| {
                        let Some(function) = CALLBACKS.with(|c| c.borrow().get(&token).cloned()) else { return };
                        let args: Vec<v8::Local<v8::Value>> = args.into_iter().map(|arg| to_v8(scope, arg)).collect();
                        bind::call(scope, &function, &args);
                    });
                };
                tx.send(Msg::Task(realm::v8::task(id, deliver))).is_ok()
            },
            move || open() && liveness.alive(),
            move || {
                let entry = CALLBACKS.with(|c| c.borrow_mut().remove(&token));
                drop(entry);
            },
        ))
    }
}

crate::host::realm::realm_local! {
    static CALLBACKS: std::cell::RefCell<Slab<v8::Global<v8::Function>>> = std::cell::RefCell::default();
}

pub(crate) fn clear() {
    let callbacks = CALLBACKS.with(|c| std::mem::take(&mut *c.borrow_mut()));
    drop(callbacks);
}

pub(crate) fn input(scope: &mut v8::PinScope, value: v8::Local<v8::Value>, depth: usize) -> Input {
    if value.is_undefined() {
        return Input::Undefined;
    }
    if value.is_null() {
        return Input::Null;
    }
    if value.is_boolean() {
        return Input::Bool(value.is_true());
    }
    if value.is_number() {
        return Input::Number(value.number_value(scope).unwrap_or(f64::NAN));
    }
    if value.is_string() {
        return Input::String(value.to_rust_string_lossy(scope));
    }
    if value.is_array_buffer() || value.is_array_buffer_view() {
        return bind::bytes(value).map_or(Input::Other, Input::Bytes);
    }
    if depth == 0 || value.is_function() {
        return Input::Other;
    }
    if let Ok(array) = v8::Local::<v8::Array>::try_from(value) {
        return Input::Array((0..array.length()).map(|n| array.get_index(scope, n).map_or(Input::Undefined, |v| input(scope, v, depth - 1))).collect());
    }
    let Ok(object) = v8::Local::<v8::Object>::try_from(value) else { return Input::Other };
    let Some(names) = object.get_own_property_names(
        scope,
        v8::GetPropertyNamesArgs { mode: v8::KeyCollectionMode::OwnOnly, key_conversion: v8::KeyConversionMode::ConvertToString, ..Default::default() },
    ) else {
        return Input::Object(Vec::new());
    };
    let fields = (0..names.length())
        .filter_map(|n| {
            let key = names.get_index(scope, n)?;
            let field = object.get(scope, key)?;
            Some((key.to_rust_string_lossy(scope), input(scope, field, depth - 1)))
        })
        .collect();
    Input::Object(fields)
}

pub(crate) fn to_v8<'s>(scope: &mut v8::PinScope<'s, '_>, value: Value) -> v8::Local<'s, v8::Value> {
    match value {
        Value::Undefined => v8::undefined(scope).into(),
        Value::Null => v8::null(scope).into(),
        Value::Bool(b) => v8::Boolean::new(scope, b).into(),
        Value::Number(n) => v8::Number::new(scope, n).into(),
        Value::String(s) => bind::string(scope, &s).into(),
        Value::Utf16(units) => v8::String::new_from_two_byte(scope, &units, v8::NewStringType::Normal).map_or_else(|| v8::undefined(scope).into(), Into::into),
        Value::Buffer(buffer) => buffer_value(scope, buffer),
        Value::Array(items) => {
            let items: Vec<v8::Local<v8::Value>> = items.into_iter().map(|item| to_v8(scope, item)).collect();
            v8::Array::new_with_elements(scope, &items).into()
        }
        Value::Object(fields) => {
            let fields: Vec<(&str, v8::Local<v8::Value>)> = fields.into_iter().map(|(name, item)| (name, to_v8(scope, item))).collect();
            bind::object(scope, &fields).into()
        }
        Value::Fields(fields) => {
            let object = v8::Object::new(scope);
            for (name, item) in fields {
                let item = to_v8(scope, item);
                bind::set(scope, object, &name, item);
            }
            object.into()
        }
        Value::Json(value) => crate::host::offload::json(scope, &value),
        Value::Natives(table, values) => {
            let object = v8::Object::new(scope);
            install(scope, object, table);
            set_values(scope, object, values);
            object.into()
        }
        Value::Later(later) => {
            log::warn!("libacde: a pending result ({}) inside another value is dropped", later.name());
            v8::undefined(scope).into()
        }
    }
}

unsafe extern "C" fn drop_owner(_: *mut std::ffi::c_void, _: usize, owner: *mut std::ffi::c_void) {
    drop(unsafe { Box::from_raw(owner.cast::<Box<dyn Send>>()) });
}

fn backing(store: Store) -> v8::SharedRef<v8::BackingStore> {
    match store {
        Store::Owned(bytes) => v8::ArrayBuffer::new_backing_store_from_vec(bytes).make_shared(),
        Store::External(external) => {
            let (ptr, len, owner) = external.into_parts();
            if len == 0 {
                drop(owner);
                return v8::ArrayBuffer::new_backing_store_from_vec(Vec::new()).make_shared();
            }
            let owner = Box::into_raw(Box::new(owner)).cast::<std::ffi::c_void>();
            unsafe { v8::ArrayBuffer::new_backing_store_from_ptr(ptr.cast(), len, drop_owner, owner) }.make_shared()
        }
    }
}

fn buffer_value<'s>(scope: &mut v8::PinScope<'s, '_>, buffer: Buffer) -> v8::Local<'s, v8::Value> {
    let (count, view) = (buffer.count(), buffer.view);
    let store = backing(buffer.store);
    let array = v8::ArrayBuffer::with_backing_store(scope, &store);
    let typed: Option<v8::Local<v8::Value>> = match view {
        View::ArrayBuffer => Some(array.into()),
        View::Uint8 => v8::Uint8Array::new(scope, array, 0, count).map(Into::into),
        View::Int32 => v8::Int32Array::new(scope, array, 0, count).map(Into::into),
        View::Uint32 => v8::Uint32Array::new(scope, array, 0, count).map(Into::into),
        View::Float32 => v8::Float32Array::new(scope, array, 0, count).map(Into::into),
        View::Float64 => v8::Float64Array::new(scope, array, 0, count).map(Into::into),
    };
    typed.unwrap_or_else(|| v8::undefined(scope).into())
}

pub(crate) fn error_value<'s>(scope: &mut v8::PinScope<'s, '_>, error: &Error) -> v8::Local<'s, v8::Value> {
    let message = bind::string(scope, &error.message);
    let thrown = match error.kind {
        ErrorKind::Error => v8::Exception::error(scope, message),
        ErrorKind::Type => v8::Exception::type_error(scope, message),
        ErrorKind::Range => v8::Exception::range_error(scope, message),
    };
    if let Ok(object) = v8::Local::<v8::Object>::try_from(thrown) {
        for (name, value) in error.fields() {
            let value = to_v8(scope, value);
            bind::set(scope, object, name, value);
        }
    }
    thrown
}

pub(crate) fn throw(scope: &mut v8::PinScope, error: &Error) {
    let thrown = error_value(scope, error);
    scope.throw_exception(thrown);
}

fn settle(scope: &mut v8::PinScope, resolver: v8::Local<v8::PromiseResolver>, result: Result<Value, Error>) {
    match result {
        Ok(value) => {
            let value = to_v8(scope, value);
            resolver.resolve(scope, value);
        }
        Err(error) => {
            let thrown = error_value(scope, &error);
            resolver.reject(scope, thrown);
        }
    }
}

fn deferred(scope: &mut v8::PinScope, rv: &mut v8::ReturnValue, slot: &std::sync::Mutex<super::later::Slot>) {
    let Some((token, promise)) = bind::promise(scope) else { return };
    let lp = rt::current();
    let (tx, id) = (lp.sender(), realm::current());
    lp.keep_alive(true);
    rv.set(promise.into());
    let deliver = move |done: Done| {
        _ = tx.send(Msg::Task(Box::new(move |scope| {
            rt::current().keep_alive(false);
            realm::v8::run_in(scope, id, |scope| {
                if let Some(resolver) = bind::resolver(scope, token) {
                    finish(scope, resolver, done);
                }
            });
        })));
    };
    super::later::Slot::bind(slot, Box::new(deliver));
}

fn finish(scope: &mut v8::PinScope, resolver: v8::Local<v8::PromiseResolver>, done: Done) {
    settle(scope, resolver, done.finish());
}

pub(crate) fn set_result(scope: &mut v8::PinScope, rv: &mut v8::ReturnValue, result: Result<Value, Error>) {
    match result {
        Ok(Value::Later(Later { runner: Runner::Thread(thread), work })) => crate::host::offload(scope, rv, thread, work, finish),
        Ok(Value::Later(Later { runner: Runner::On(executor), work })) => crate::host::offload::run_on(scope, rv, &*executor, work, finish),
        Ok(Value::Later(Later { runner: Runner::Deferred(slot), .. })) => deferred(scope, rv, &slot),
        Ok(value) => rv.set(to_v8(scope, value)),
        Err(error) => throw(scope, &error),
    }
}

thread_local! {
    static TABLES: std::cell::RefCell<Vec<&'static Table>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn table_id(table: &'static Table) -> u32 {
    TABLES.with(|t| {
        let mut tables = t.borrow_mut();
        let found = tables.iter().position(|known| std::ptr::eq(*known, table));
        let id = found.unwrap_or_else(|| {
            tables.push(table);
            tables.len() - 1
        });
        u32::try_from(id).unwrap_or(u32::MAX)
    })
}

fn native_of(scope: &mut v8::PinScope, data: v8::Local<v8::Value>) -> Option<(RealmId, Native)> {
    let key = u64::try_from(data.integer_value(scope)?).ok()?;
    let (realm, table, index) = (RealmId::from_u32((key >> 32) as u32), (key >> 16) & 0xffff, key & 0xffff);
    let native = TABLES.with(|t| t.borrow().get(table as usize).and_then(|table| table.get(index as usize)).map(|(_, native)| *native))?;
    Some((realm, native))
}

fn call<'s>(scope: &mut v8::PinScope<'s, '_>, args: v8::FunctionCallbackArguments<'s>, mut rv: v8::ReturnValue) {
    let Some((id, native)) = native_of(scope, args.data()) else { return };
    realm::enter(id, || {
        let result = native(&mut V8Args { scope: &mut *scope, args: &args });
        set_result(scope, &mut rv, result);
    });
}

pub(crate) fn set_values(scope: &mut v8::PinScope, target: v8::Local<v8::Object>, values: super::Values) {
    for (name, value) in values {
        let value = to_v8(scope, value);
        bind::set(scope, target, name, value);
    }
}

pub(crate) fn install(scope: &mut v8::PinScope, target: v8::Local<v8::Object>, table: &'static Table) {
    let id = table_id(table);
    assert!(table.len() <= 0xffff, "libacde: a native table has at most 65535 entries");
    let realm = u64::from(realm::current().get()) << 32;
    for (index, (name, _)) in table.iter().enumerate() {
        let data = v8::Number::new(scope, (realm | u64::from((id << 16) | index as u32)) as f64);
        bind::plain_method_with(scope, target, name, call, Some(data.into()));
    }
}

pub(crate) fn add<'s>(scope: &mut v8::PinScope<'s, '_>, target: v8::Local<'s, v8::Object>, name: &str, table: &'static Table) -> v8::Local<'s, v8::Object> {
    let object = v8::Object::new(scope);
    install(scope, object, table);
    bind::set(scope, target, name, object.into());
    object
}

pub(crate) fn post_here() -> Post {
    let (tx, id) = (rt::current().sender(), realm::current());
    Post::new(move |job| tx.send(Msg::Task(realm::v8::task(id, move |_| job()))).is_ok())
}
