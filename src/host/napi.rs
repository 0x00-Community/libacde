#[cfg(not(feature = "napi-j8"))]
use crate::host::rt;

#[cfg(not(feature = "napi-j8"))]
const CREATE_BUFFER: &str = "(buffer, offset, length) => new Uint8Array(buffer, offset, length)";

#[cfg(not(feature = "napi-j8"))]
pub fn exports<'s>(scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Value> {
    let lp = rt::current();
    let local = lp.clone();
    let create_buffer = crate::host::bind::run_script(scope, CREATE_BUFFER, "acde:napi").expect("libacde: create_buffer");
    let create_buffer = v8::Local::<v8::Function>::try_from(create_buffer).expect("libacde: create_buffer");
    let report_error = v8::Function::new(scope, |scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, _: v8::ReturnValue| {
        rt::report(scope, args.get(0));
    })
    .expect("libacde: report_error");
    let embedder = crate::napi::Embedder {
        cross_thread: lp.spawner(),
        local: crate::napi::V8TaskSpawner::new(move |task| local.spawn_local(task)),
        ops: lp.ops(),
        create_buffer: v8::Global::new(scope, create_buffer),
        report_error: v8::Global::new(scope, report_error),
    };
    let register: crate::napi::napi_addon_register_func = unsafe { std::mem::transmute(crate::napi::REGISTER) };
    crate::napi::open(scope, embedder, register)
}

#[cfg(feature = "napi-j8")]
pub fn exports<'s>(scope: &mut v8::PinScope<'s, '_>) -> v8::Local<'s, v8::Value> {
    v8::Object::new(scope).into()
}
