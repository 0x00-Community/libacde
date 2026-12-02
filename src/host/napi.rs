use crate::host::rt;

const CREATE_BUFFER: &str = "(buffer, offset, length) => new Uint8Array(buffer, offset, length)";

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

#[cfg(test)]
mod tests {
    use crate::napi::js_native_api::napi_create_string_utf16;
    use crate::napi::{Embedder, Env, ExternalOpsTracker, V8CrossThreadTaskSpawner, V8TaskSpawner, napi_env, napi_ok, napi_value};

    #[test]
    fn creates_a_string_from_exact_utf16_code_units() {
        const UNITS: [u16; 5] = [0x4e2d, 0, 0xd83d, 0xde00, 0xd800];

        unsafe extern "C" fn register(env: napi_env, _: napi_value) -> napi_value<'static> {
            let mut result = napi_value::from(None::<v8::Local<v8::Value>>);
            let status = unsafe { napi_create_string_utf16(env as *mut Env, UNITS.as_ptr(), UNITS.len(), &mut result) };
            if status != napi_ok {
                return napi_value::from(None::<v8::Local<v8::Value>>);
            }
            result
        }

        crate::host::engine::init();
        let mut isolate = v8::Isolate::new(Default::default());
        v8::scope!(let scope, &mut isolate);
        let context = v8::Context::new(scope, Default::default());
        let scope = &mut v8::ContextScope::new(scope, context);
        let noop = v8::Function::new(scope, |_: &mut v8::PinScope, _: v8::FunctionCallbackArguments, _: v8::ReturnValue| {}).unwrap();
        let noop = v8::Global::new(scope, noop);
        let embedder = Embedder {
            cross_thread: V8CrossThreadTaskSpawner::new(|_| {}),
            local: V8TaskSpawner::new(|_| {}),
            ops: ExternalOpsTracker::new(|_| {}),
            create_buffer: noop.clone(),
            report_error: noop,
        };
        let value = crate::napi::open(scope, embedder, register);
        let string = v8::Local::<v8::String>::try_from(value).unwrap();
        assert_eq!(string.length(), UNITS.len());
        let mut units = [0; UNITS.len()];
        string.write_v2(scope, 0, &mut units, v8::WriteFlags::empty());
        assert_eq!(units, UNITS);
    }
}
