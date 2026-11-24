use crate::host::bind;
use crate::host::rt::{self, Msg};

const KILLED: i32 = 137;
const FAILED: i32 = 1;

fn app_window(scope: &mut v8::PinScope, init: v8::Local<v8::Object>) -> bool {
    let kind = bind::get(scope, init, "kind").map(|kind| kind.to_rust_string_lossy(scope));
    kind.as_deref() == Some("window") && bind::get(scope, init, "app").is_some_and(|app| app.is_object())
}

fn token(scope: &mut v8::PinScope, init: v8::Local<v8::Object>) -> Option<u64> {
    let token = v8::Local::<v8::BigInt>::try_from(bind::get(scope, init, "token")?).ok()?;
    let (token, lossless) = token.u64_value();
    lossless.then_some(token)
}

fn init_json(scope: &mut v8::PinScope, init: v8::Local<v8::Object>) -> Option<String> {
    let key = bind::string(scope, "token");
    let token = init.get(scope, key.into())?;
    let undefined = v8::undefined(scope);
    init.set(scope, key.into(), undefined.into());
    let json = v8::json::stringify(scope, init.into()).map(|json| json.to_rust_string_lossy(scope));
    init.set(scope, key.into(), token);
    json
}

fn granted_app(scope: &mut v8::PinScope, grants: v8::Local<v8::Value>) -> Option<String> {
    let grants = v8::Local::<v8::Object>::try_from(grants).ok()?;
    bind::get(scope, grants, "app").filter(|app| app.is_string()).map(|app| app.to_rust_string_lossy(scope))
}

fn idle(_: &mut v8::PinScope, _: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    rv.set_double(0.0);
}

fn ignored(_: &mut v8::PinScope, _: v8::FunctionCallbackArguments, _: v8::ReturnValue) {}

fn ended(on_exit: bind::SendFunction, code: i32, reason: Option<String>) -> Msg {
    Msg::Task(Box::new(move |scope| {
        let code = v8::Integer::new(scope, code).into();
        let reason: v8::Local<v8::Value> = match &reason {
            Some(reason) => bind::string(scope, reason).into(),
            None => v8::null(scope).into(),
        };
        bind::call(scope, &on_exit.0, &[code, reason]);
        rt::current().keep_alive(false);
    }))
}

pub(crate) fn spawn_web(scope: &mut v8::PinScope, args: &v8::FunctionCallbackArguments, rv: &mut v8::ReturnValue) -> bool {
    let Ok(init) = v8::Local::<v8::Object>::try_from(args.get(1)) else { return false };
    if !app_window(scope, init) {
        return false;
    }
    let (Some(token), Some(json), Ok(on_exit)) = (token(scope, init), init_json(scope, init), v8::Local::<v8::Function>::try_from(args.get(5))) else {
        return false;
    };
    let on_exit = bind::SendFunction(v8::Global::new(scope, on_exit));
    let name = bind::arg_string(scope, args, 0);
    let app = granted_app(scope, args.get(6));
    let broker = rt::current();
    let start = super::Start { name: name.clone(), init: json, token, app, platform: broker.platform() };
    let tx = broker.sender();
    let spawned = std::thread::Builder::new().name("acde-j8".into()).spawn(move || {
        log::info!("[{name}] the page runs on j8");
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| super::run(start)));
        let (code, reason) = match outcome {
            Ok(Ok(())) => (0, None),
            Ok(Err(reason)) => (FAILED, Some(reason)),
            Err(_) => (KILLED, Some("panic on the j8 thread".to_owned())),
        };
        if let Some(reason) = &reason {
            log::error!("[{name}] {reason}");
        }
        _ = tx.send(ended(on_exit, code, reason));
    });
    if let Err(e) = spawned {
        bind::throw_error(scope, &format!("spawnWeb: {e}"));
        return true;
    }
    broker.keep_alive(true);
    let handle = v8::Object::new(scope);
    crate::methods!(scope, handle,
        "post" => ignored,
        "terminate" => ignored,
        "busyMs" => idle,
        "cpuMs" => idle,
    );
    rv.set(handle.into());
    true
}
