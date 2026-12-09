use v8::{ValueDeserializerHelper, ValueSerializerHelper};

use crate::host::bind;
use crate::host::rt;

pub fn object<'s>(scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Object> {
    let obj = v8::Object::new(scope);
    crate::methods!(scope, obj, plain;
        "now" => now,
        "timeOrigin" => time_origin,
        "print" => print,
        "log" => log,
        "logEnabled" => log_enabled,
        "clock" => clock,
        "encodeUtf8" => encode_utf8,
        "parseUrl" => parse_url,
        "isProxy" => is_proxy,
        "randomBytes" => random_bytes,
        "randomUUID" => random_uuid,
    );
    crate::methods!(scope, obj,
        "setTimer" => set_timer,
        "clearTimer" => clear_timer,
        "refTimer" => ref_timer,
        "reportError" => report_error,
        "importModule" => import_module,
        "defineModule" => define_module,
        "refuseModule" => refuse_module,
        "setModuleBytes" => set_module_bytes,
        "runModule" => run_module,
        "runScript" => run_script,
        "runScriptBytes" => run_script_bytes,
        "readAsset" => read_asset,
        "readSourceMap" => read_source_map,
        "liveEdit" => live_edit,
        "inspected" => inspected,
        "devtoolsHandler" => crate::host::inspector::page_handler,
        "devtoolsSend" => crate::host::inspector::page_reply,
        "addImportMap" => add_import_map,
        "addUrlAlias" => add_url_alias,
        "urlAlias" => url_alias,
        "urlAliases" => url_aliases,
        "serialize" => serialize,
        "deserialize" => deserialize,
        "cloneHooks" => clone_hooks,
        "runMicrotasks" => run_microtasks,
        "queueMicrotask" => queue_microtask,
        "onTaskEnd" => on_task_end,
        "setReporter" => set_reporter,
    );
    crate::host::binding::v8::install(scope, obj, crate::host::encoding::ENCODING);
    crate::host::binding::v8::install(scope, obj, crate::host::schemes::SCHEMES_NATIVE);
    let compression = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, compression, crate::host::compression::COMPRESSION);
    bind::set(scope, obj, "compression", compression.into());
    let crypto = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, crypto, crate::host::crypto::CRYPTO);
    bind::set(scope, obj, "crypto", crypto.into());
    obj
}

fn now(_: &mut v8::PinScope, _: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    rv.set_double(rt::current().now());
}

fn time_origin(_: &mut v8::PinScope, _: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let lp = rt::current();
    let wall = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64() * 1000.0).unwrap_or(0.0);
    rv.set_double(wall - lp.now());
}

fn set_timer(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let ms = bind::arg_f64(scope, &args, 0);
    let Ok(callback) = v8::Local::<v8::Function>::try_from(args.get(1)) else {
        return bind::throw_type_error(scope, "setTimer: callback is not a function");
    };
    let refed = args.get(2).is_undefined() || args.get(2).boolean_value(scope);
    let callback = v8::Global::new(scope, callback);
    let id = rt::current().set_timer(if ms.is_finite() { ms } else { 0.0 }, callback, refed);
    rv.set_uint32(id);
}

fn clear_timer(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let id = bind::arg_f64(scope, &args, 0);
    if id.is_finite() {
        rt::current().clear_timer(id as u32);
    }
}

fn ref_timer(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let id = bind::arg_f64(scope, &args, 0);
    let refed = bind::arg_bool(scope, &args, 1);
    if id.is_finite() {
        rt::current().ref_timer(id as u32, refed);
    }
}

fn report_error(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let value = args.get(0);
    let thrown = Some(args.get(1)).filter(|thrown| !thrown.is_undefined()).unwrap_or(value);
    crate::host::inspector::thrown(scope, thrown);
    let origin = rt::origin_of(scope, value);
    let text = rt::describe_at(scope, value, origin.as_deref());
    let lines: Vec<&str> = text.lines().take(10).collect();
    log::error!(target: "js", "[{}] page error: {}", rt::web_name(), lines.join("\n  "));
}

fn print(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let level = print_level(bind::arg_f64(scope, &args, 0) as i32);
    let text = bind::arg_string(scope, &args, 1);
    log::log!(target: "js", level, "{text}");
}

pub(crate) fn print_level(level: i32) -> log::Level {
    match level {
        1 => log::Level::Warn,
        2 => log::Level::Error,
        3 => log::Level::Debug,
        _ => log::Level::Info,
    }
}

pub(crate) fn log_level(level: f64) -> Option<log::Level> {
    let level = match level as usize {
        1 => log::Level::Error,
        2 => log::Level::Warn,
        3 => log::Level::Info,
        4 => log::Level::Debug,
        5 => log::Level::Trace,
        _ => return None,
    };
    Some(level).filter(|l| *l <= log::max_level())
}

fn level(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments) -> Option<log::Level> {
    log_level(bind::arg_f64(scope, args, 0))
}

fn log(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let Some(level) = level(scope, &args) else { return };
    let target = bind::arg_string(scope, &args, 1);
    let text = bind::arg_string(scope, &args, 2);
    log::log!(target: &target, level, "{text}");
}

fn log_enabled(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let enabled = level(scope, &args).is_some_and(|level| {
        let target = bind::arg_string(scope, &args, 1);
        log::log_enabled!(target: &target, level)
    });
    rv.set_bool(enabled);
}

fn clock(_: &mut v8::PinScope, _: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    rv.set_double(crate::log::now_ms());
}

fn import_module(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let url = bind::arg_string(scope, &args, 0);
    if let Some(promise) = crate::host::modules::import(scope, &url) {
        rv.set(promise.into());
    }
}

fn define_module(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let url = bind::arg_string(scope, &args, 0);
    let Ok(exports) = v8::Local::<v8::Object>::try_from(args.get(1)) else {
        return bind::throw_type_error(scope, "defineModule(url, exports): exports is an object");
    };
    if !url.starts_with(crate::host::modules::SCHEME) {
        return bind::throw_type_error(scope, &format!("defineModule: {url} is not an {} module", crate::host::modules::SCHEME));
    }
    crate::host::modules::define(scope, &url, exports);
}

fn set_module_bytes(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let function = v8::Local::<v8::Function>::try_from(args.get(0)).ok().map(|f| v8::Global::new(scope, f));
    crate::host::modules::set_module_bytes(function);
}

fn refuse_module(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let url = bind::arg_string(scope, &args, 0);
    if !url.starts_with(crate::host::modules::SCHEME) {
        return bind::throw_type_error(scope, &format!("refuseModule: {url} is not an {} module", crate::host::modules::SCHEME));
    }
    let reason = bind::arg_string(scope, &args, 1);
    crate::host::modules::refuse(&url, &reason);
}

fn run_module(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let source = bind::arg_string(scope, &args, 0);
    let url = bind::arg_string(scope, &args, 1);
    if let Some(promise) = crate::host::modules::run(scope, &url, &source) {
        rv.set(promise.into());
    }
}

fn run_script(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let source = bind::arg_string(scope, &args, 0);
    let url = bind::arg_string(scope, &args, 1);
    if let Some(value) = bind::run_script(scope, &source, &url) {
        rv.set(value);
    }
}

fn run_script_bytes(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let url = bind::arg_string(scope, &args, 1);
    let compiled = bind::with_bytes(args.get(0), |source| crate::host::modules::compile_classic(scope, source, &url));
    match compiled {
        Some(Some(script)) => {
            if let Some(value) = script.run(scope) {
                rv.set(value);
            }
        }
        Some(None) => {}
        None => bind::throw_type_error(scope, "runScriptBytes(source, url): source is a Uint8Array"),
    }
}

fn read_asset(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let url = bind::arg_string(scope, &args, 0);
    match crate::host::dom::read_asset(&url) {
        Some(bytes) => rv.set(bind::uint8_array(scope, bytes).into()),
        None => rv.set_null(),
    }
}

fn read_source_map(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let url = bind::arg_string(scope, &args, 0);
    match crate::host::dom::read_source_map(&url) {
        Some(bytes) => rv.set(bind::uint8_array(scope, bytes).into()),
        None => rv.set_null(),
    }
}

fn pairs<'s>(scope: &mut v8::PinScope<'s, '_>, value: v8::Local<'s, v8::Value>) -> Vec<(String, v8::Local<'s, v8::Value>)> {
    let Ok(list) = v8::Local::<v8::Array>::try_from(value) else { return Vec::new() };
    (0..list.length())
        .filter_map(|i| {
            let pair = v8::Local::<v8::Array>::try_from(list.get_index(scope, i)?).ok()?;
            let key = pair.get_index(scope, 0)?.to_rust_string_lossy(scope);
            Some((key, pair.get_index(scope, 1)?))
        })
        .collect()
}

fn strings<'s>(scope: &mut v8::PinScope<'s, '_>, value: v8::Local<'s, v8::Value>) -> Vec<(String, String)> {
    pairs(scope, value).into_iter().map(|(k, v)| (k, v.to_rust_string_lossy(scope))).collect()
}

fn add_import_map<'s>(scope: &mut v8::PinScope<'s, '_>, args: v8::FunctionCallbackArguments<'s>, _: v8::ReturnValue) {
    let imports = strings(scope, args.get(0));
    let scopes = pairs(scope, args.get(1)).into_iter().map(|(prefix, map)| (prefix, strings(scope, map))).collect();
    crate::host::modules::add_import_map(imports, scopes);
}

fn add_url_alias(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let from = bind::arg_string(scope, &args, 0);
    let to = bind::arg_string(scope, &args, 1);
    let origin = bind::arg_string(scope, &args, 2);
    if let Err(message) = crate::host::modules::add_url_alias(&from, &to, &origin) {
        bind::throw_type_error(scope, &message);
    }
}

fn url_alias(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let url = bind::arg_string(scope, &args, 0);
    if let Some(found) = crate::host::modules::url_alias(&url).and_then(|found| v8::String::new(scope, &found)) {
        rv.set(found.into());
    }
}

fn url_aliases(scope: &mut v8::PinScope, _: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let pairs = crate::host::modules::url_aliases();
    let list = v8::Array::new(scope, pairs.len() as i32);
    for (i, (from, to)) in pairs.iter().enumerate() {
        let (Some(from), Some(to)) = (v8::String::new(scope, from), v8::String::new(scope, to)) else { continue };
        let pair = v8::Array::new_with_elements(scope, &[from.into(), to.into()]);
        list.set_index(scope, i as u32, pair.into());
    }
    rv.set(list.into());
}

fn encode_utf8(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let text = bind::arg_string(scope, &args, 0);
    rv.set(bind::uint8_array(scope, text.into_bytes()).into());
}

fn parse_url(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let input = bind::arg_string(scope, &args, 0);
    let base = args.get(1);
    let base = (!base.is_null_or_undefined()).then(|| base.to_rust_string_lossy(scope));
    let Some(fields) = url_fields(&input, base.as_deref()) else {
        return rv.set_null();
    };
    let fields: Vec<(&str, v8::Local<v8::Value>)> = fields.iter().map(|(name, value)| (*name, bind::string(scope, value).into())).collect();
    rv.set(bind::object(scope, &fields).into());
}

pub(crate) fn url_fields(input: &str, base: Option<&str>) -> Option<[(&'static str, String); 11]> {
    let url = match base {
        None => url::Url::parse(input),
        Some(base) => url::Url::parse(base).and_then(|base| base.join(input)),
    }
    .ok()?;
    let port = url.port().map(|p| p.to_string()).unwrap_or_default();
    let host = match url.port() {
        Some(port) => format!("{}:{port}", url.host_str().unwrap_or("")),
        None => url.host_str().unwrap_or("").to_owned(),
    };
    let search = url.query().filter(|q| !q.is_empty()).map(|q| format!("?{q}")).unwrap_or_default();
    let hash = url.fragment().filter(|f| !f.is_empty()).map(|f| format!("#{f}")).unwrap_or_default();
    Some([
        ("href", url.as_str().to_owned()),
        ("origin", crate::host::schemes::origin_of(&url).unwrap_or_else(|| url.origin().ascii_serialization())),
        ("protocol", format!("{}:", url.scheme())),
        ("username", url.username().to_owned()),
        ("password", url.password().unwrap_or("").to_owned()),
        ("host", host),
        ("hostname", url.host_str().unwrap_or("").to_owned()),
        ("port", port),
        ("pathname", url.path().to_owned()),
        ("search", search),
        ("hash", hash),
    ])
}

struct Clone;

struct Hooks {
    brand: v8::Global<v8::Symbol>,
    revive: v8::Global<v8::Function>,
    write: v8::Global<v8::Function>,
}

type Placeholder = (v8::Global<v8::Object>, v8::Global<v8::Value>);

crate::host::realm::realm_local! {
    static HOOKS: std::cell::RefCell<Option<Hooks>> = const { std::cell::RefCell::new(None) };
    static PLACEHOLDERS: std::cell::RefCell<Vec<Placeholder>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn hooks<'s>(scope: &mut v8::PinScope<'s, '_>) -> Option<(v8::Local<'s, v8::Symbol>, v8::Local<'s, v8::Function>)> {
    let (brand, revive) = HOOKS.with(|h| h.borrow().as_ref().map(|h| (h.brand.clone(), h.revive.clone())))?;
    Some((v8::Local::new(scope, brand), v8::Local::new(scope, revive)))
}

fn is_proxy(_: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    rv.set_bool(args.get(0).is_proxy());
}

fn run_microtasks(scope: &mut v8::PinScope, _: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    scope.perform_microtask_checkpoint();
}

pub fn clear() {
    let hooks = HOOKS.with(|h| h.borrow_mut().take());
    let placeholders = PLACEHOLDERS.with(|p| std::mem::take(&mut *p.borrow_mut()));
    drop((hooks, placeholders));
    crate::host::encoding::clear();
    crate::host::schemes::clear();
}

fn clone_hooks(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let (Ok(brand), Ok(revive), Ok(write)) =
        (v8::Local::<v8::Symbol>::try_from(args.get(0)), v8::Local::<v8::Function>::try_from(args.get(1)), v8::Local::<v8::Function>::try_from(args.get(2)))
    else {
        return bind::throw_type_error(scope, "cloneHooks: a symbol and two functions");
    };
    let hooks = Hooks { brand: v8::Global::new(scope, brand), revive: v8::Global::new(scope, revive), write: v8::Global::new(scope, write) };
    HOOKS.with(|h| *h.borrow_mut() = Some(hooks));
}

fn branded<'s>(scope: &mut v8::PinScope<'s, '_>, object: v8::Local<'s, v8::Object>) -> bool {
    let Some((brand, _)) = hooks(scope) else { return false };
    object.get(scope, brand.into()).is_some_and(|marker| marker.is_function())
}

fn host_writer<'s>(scope: &mut v8::PinScope<'s, '_>) -> Option<v8::Local<'s, v8::Function>> {
    let write = HOOKS.with(|h| h.borrow().as_ref().map(|h| h.write.clone()))?;
    Some(v8::Local::new(scope, write))
}

impl v8::ValueSerializerImpl for Clone {
    fn throw_data_clone_error<'s>(&self, scope: &mut v8::PinScope<'s, '_>, message: v8::Local<'s, v8::String>) {
        let text = format!("DataCloneError: {}", message.to_rust_string_lossy(scope));
        bind::throw_error(scope, &text);
    }

    fn has_custom_host_object(&self, _: &v8::Isolate) -> bool {
        HOOKS.with(|h| h.borrow().is_some())
    }

    fn is_host_object<'s>(&self, scope: &mut v8::PinScope<'s, '_>, object: v8::Local<'s, v8::Object>) -> Option<bool> {
        if object.is_proxy() {
            return Some(false);
        }
        Some(branded(scope, object))
    }

    fn write_host_object<'s>(
        &self,
        scope: &mut v8::PinScope<'s, '_>,
        object: v8::Local<'s, v8::Object>,
        serializer: &dyn ValueSerializerHelper,
    ) -> Option<bool> {
        let write = host_writer(scope)?;
        let receiver = v8::undefined(scope).into();
        let payload = write.call(scope, receiver, &[object.into()])?;
        let context = scope.get_current_context();
        serializer.write_value(context, payload)
    }
}

impl v8::ValueDeserializerImpl for Clone {
    fn read_host_object<'s>(&self, scope: &mut v8::PinScope<'s, '_>, deserializer: &dyn ValueDeserializerHelper) -> Option<v8::Local<'s, v8::Object>> {
        let context = scope.get_current_context();
        let payload = deserializer.read_value(context)?;
        let placeholder = v8::Object::new(scope);
        let entry = (v8::Global::new(scope, placeholder), v8::Global::new(scope, payload));
        PLACEHOLDERS.with(|p| p.borrow_mut().push(entry));
        Some(placeholder)
    }
}

fn serialize(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    if let Some(bytes) = serialize_value(scope, args.get(0)) {
        rv.set(bind::uint8_array(scope, bytes).into());
    }
}

fn deserialize(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let Some(bytes) = bind::bytes(args.get(0)) else {
        return bind::throw_type_error(scope, "deserialize: not bytes");
    };
    let value = deserialize_bytes(scope, &bytes);
    if let Some(value) = value {
        rv.set(value);
    }
}

pub fn deserialize_bytes<'s>(scope: &mut v8::PinScope<'s, '_>, bytes: &[u8]) -> Option<v8::Local<'s, v8::Value>> {
    deserialize_with(scope, bytes, &[])
}

pub fn deserialize_with<'s>(scope: &mut v8::PinScope<'s, '_>, bytes: &[u8], buffers: &[v8::SharedRef<v8::BackingStore>]) -> Option<v8::Local<'s, v8::Value>> {
    let outer = PLACEHOLDERS.with(|p| std::mem::take(&mut *p.borrow_mut()));
    let value = {
        let deserializer = v8::ValueDeserializer::new(scope, Box::new(Clone), bytes);
        for (i, store) in buffers.iter().enumerate() {
            let buffer = v8::ArrayBuffer::with_backing_store(scope, store);
            deserializer.transfer_array_buffer(i as u32, buffer);
        }
        let context = scope.get_current_context();
        deserializer.read_header(context).and_then(|_| deserializer.read_value(context))
    };
    let placeholders = PLACEHOLDERS.with(|p| std::mem::replace(&mut *p.borrow_mut(), outer));
    let value = value?;
    if placeholders.is_empty() {
        return Some(value);
    }
    let Some((_, revive)) = hooks(scope) else {
        bind::throw_error(scope, "DataCloneError: no platform objects in this realm");
        return None;
    };
    let pairs: Vec<v8::Local<v8::Value>> = placeholders
        .iter()
        .map(|(object, payload)| {
            let pair = [v8::Local::new(scope, object).into(), v8::Local::new(scope, payload)];
            v8::Array::new_with_elements(scope, &pair).into()
        })
        .collect();
    let pairs = v8::Array::new_with_elements(scope, &pairs);
    let undefined = v8::undefined(scope).into();
    revive.call(scope, undefined, &[value, pairs.into()])
}

pub fn serialize_value(scope: &mut v8::PinScope, value: v8::Local<v8::Value>) -> Option<Vec<u8>> {
    serialize_with(scope, value, &[])
}

pub fn serialize_with(scope: &mut v8::PinScope, value: v8::Local<v8::Value>, transfer: &[v8::Local<v8::ArrayBuffer>]) -> Option<Vec<u8>> {
    let serializer = v8::ValueSerializer::new(scope, Box::new(Clone));
    for (i, buffer) in transfer.iter().enumerate() {
        serializer.transfer_array_buffer(i as u32, *buffer);
    }
    serializer.write_header();
    let context = scope.get_current_context();
    match serializer.write_value(context, value) {
        Some(true) => Some(serializer.release()),
        _ => None,
    }
}

fn random_bytes(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let Ok(view) = v8::Local::<v8::ArrayBufferView>::try_from(args.get(0)) else {
        return bind::throw_type_error(scope, "randomBytes: not a typed array");
    };
    let mut bytes = vec![0u8; view.byte_length()];
    if getrandom::fill(&mut bytes).is_err() {
        return bind::throw_error(scope, "randomBytes: no entropy");
    }
    let Some(buffer) = view.buffer(scope) else { return };
    if let Some(data) = buffer.data() {
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), (data.as_ptr() as *mut u8).add(view.byte_offset()), bytes.len());
        }
    }
}

fn random_uuid(scope: &mut v8::PinScope, _: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    rv.set(bind::string(scope, &uuid_v4()).into());
}

pub(crate) fn uuid_v4() -> String {
    let mut b = [0u8; 16];
    _ = getrandom::fill(&mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

fn queue_microtask(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let Ok(callback) = v8::Local::<v8::Function>::try_from(args.get(0)) else {
        return bind::throw_type_error(scope, "queueMicrotask: callback is not a function");
    };
    scope.enqueue_microtask(callback);
}

fn on_task_end(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let Ok(callback) = v8::Local::<v8::Function>::try_from(args.get(0)) else {
        return bind::throw_type_error(scope, "onTaskEnd: not a function");
    };
    let callback = v8::Global::new(scope, callback);
    rt::current().set_after_task(move |scope| {
        bind::call(scope, &callback, &[]);
    });
}

fn set_reporter(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue) {
    let reporter = v8::Local::<v8::Function>::try_from(args.get(0)).ok().map(|f| v8::Global::new(scope, f));
    rt::current().set_reporter(reporter);
}

fn inspected(_: &mut v8::PinScope, _: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    rv.set_bool(crate::host::inspector::inspected());
}

fn live_edit(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let url = bind::arg_string(scope, &args, 0);
    let source = bind::arg_string(scope, &args, 1);
    crate::host::modules::produce_owed(scope);
    if let Err(e) = crate::host::inspector::live_edit(&url, &source) {
        rv.set(bind::string(scope, &e).into());
    }
}
