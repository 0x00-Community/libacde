use crate::host::bind;
use crate::host::rt::{self, Msg};

use super::{Args, Callback, DEPTH, Delivery, Error, ErrorKind, Input, Later, Native, Runner, Table, Value};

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

    fn callback(&mut self, i: usize) -> Option<Callback> {
        let function = v8::Local::<v8::Function>::try_from(self.args.get(Self::index(i))).ok()?;
        let token = CALLBACKS.with(|c| c.borrow_mut().add(v8::Global::new(self.scope, function)));
        let lp = rt::current();
        let (tx, open) = (lp.sender(), lp.open());
        Some(Callback::new(
            move |delivery: Delivery| {
                let deliver = move |scope: &mut v8::PinScope| {
                    delivery.run(|args| {
                        let Some(function) = CALLBACKS.with(|c| c.borrow().get(&token).cloned()) else { return };
                        let args: Vec<v8::Local<v8::Value>> = args.into_iter().map(|arg| to_v8(scope, arg)).collect();
                        bind::call(scope, &function, &args);
                    });
                };
                tx.send(Msg::Task(Box::new(deliver))).is_ok()
            },
            open,
            move || {
                let entry = CALLBACKS.with(|c| c.borrow_mut().remove(&token));
                drop(entry);
            },
        ))
    }
}

thread_local! {
    static CALLBACKS: std::cell::RefCell<bind::Slab<v8::Global<v8::Function>>> = std::cell::RefCell::default();
}

pub(crate) fn clear() {
    let callbacks = CALLBACKS.with(|c| std::mem::take(&mut *c.borrow_mut()));
    drop(callbacks);
}

#[allow(dead_code)]
fn input(scope: &mut v8::PinScope, value: v8::Local<v8::Value>, depth: usize) -> Input {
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
        Value::Uint8(bytes) => bind::uint8_array(scope, bytes).into(),
        Value::Uint32(list) => bind::uint32_array(scope, &list).into(),
        Value::Float64(list) => bind::float64_array(scope, &list).into(),
        Value::Array(items) => {
            let items: Vec<v8::Local<v8::Value>> = items.into_iter().map(|item| to_v8(scope, item)).collect();
            v8::Array::new_with_elements(scope, &items).into()
        }
        Value::Object(fields) => {
            let fields: Vec<(&str, v8::Local<v8::Value>)> = fields.into_iter().map(|(name, item)| (name, to_v8(scope, item))).collect();
            bind::object(scope, &fields).into()
        }
        Value::Json(value) => crate::host::offload::json(scope, &value),
        Value::Later(later) => {
            log::warn!("libacde: a pending result ({}) inside another value is dropped", later.name());
            v8::undefined(scope).into()
        }
    }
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

pub(crate) fn set_result(scope: &mut v8::PinScope, rv: &mut v8::ReturnValue, result: Result<Value, Error>) {
    match result {
        Ok(Value::Later(Later { runner: Runner::Thread(thread), work })) => crate::host::offload(scope, rv, thread, work, settle),
        Ok(Value::Later(Later { runner: Runner::On(executor), work })) => crate::host::offload::run_on(scope, rv, &*executor, work, settle),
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

fn native_of(scope: &mut v8::PinScope, data: v8::Local<v8::Value>) -> Option<Native> {
    let key = data.uint32_value(scope)?;
    let (table, index) = (key >> 16, key & 0xffff);
    TABLES.with(|t| t.borrow().get(table as usize).and_then(|table| table.get(index as usize)).map(|(_, native)| *native))
}

fn call<'s>(scope: &mut v8::PinScope<'s, '_>, args: v8::FunctionCallbackArguments<'s>, mut rv: v8::ReturnValue) {
    let Some(native) = native_of(scope, args.data()) else { return };
    let result = native(&mut V8Args { scope: &mut *scope, args: &args });
    set_result(scope, &mut rv, result);
}

pub(crate) fn install(scope: &mut v8::PinScope, target: v8::Local<v8::Object>, table: &'static Table) {
    let id = table_id(table);
    assert!(table.len() <= 0xffff, "libacde: a native table has at most 65535 entries");
    for (index, (name, _)) in table.iter().enumerate() {
        let data = v8::Integer::new_from_unsigned(scope, (id << 16) | index as u32);
        bind::method_with(scope, target, name, call, Some(data.into()));
    }
}
