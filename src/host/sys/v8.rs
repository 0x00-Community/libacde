use super::{Entry, FileLoader, adopt, launcher_tables, tables, values};
use crate::host::{bind, binding, rt};

fn launcher<'s>(scope: &mut v8::PinScope<'s, '_>, argv: &[String]) -> v8::Local<'s, v8::Object> {
    let obj = object(scope, argv);
    for table in launcher_tables() {
        binding::v8::install(scope, obj, table);
    }
    obj
}

pub fn object<'s>(scope: &mut v8::PinScope<'s, '_>, argv: &[String]) -> v8::Local<'s, v8::Object> {
    adopt(rt::current().platform());
    let obj = v8::Object::new(scope);
    for table in tables() {
        binding::v8::install(scope, obj, table);
    }
    bind::method(scope, obj, "spawnWeb", crate::host::web::spawn_web);
    binding::v8::set_values(scope, obj, values(argv));
    obj
}

pub fn start(entry: Entry, args: &[String], platform: crate::host::platform::Shared) -> i32 {
    let (url, globals) = match entry {
        Entry::Script(file) => match std::fs::canonicalize(&file) {
            Ok(path) => (url::Url::from_file_path(path).map(String::from).unwrap_or_default(), true),
            Err(e) => {
                log::error!("{file}: {e}");
                return 1;
            }
        },
        Entry::Broker => (crate::host::bundle::LAUNCHER_URL.to_owned(), false),
    };
    let mut runtime = rt::Runtime::new(None, "broker", platform);
    crate::host::modules::set_loader(std::rc::Rc::new(FileLoader));
    runtime.task(|scope| {
        let mut fields: Vec<(&str, v8::Local<v8::Value>)> = vec![("host", crate::host::host::object(scope).into()), ("sys", launcher(scope, args).into())];
        let native = crate::host::napi::exports(scope);
        if let Ok(object) = v8::Local::<v8::Object>::try_from(native) {
            binding::v8::set_values(scope, object, crate::host::rt::current().platform().exports());
        }
        fields.push(("native", native));
        if !globals {
            let natives = bind::object(scope, &fields);
            return boot_module(scope, &url, natives.into());
        }
        let global = scope.get_current_context().global(scope);
        for (name, value) in fields {
            bind::set(scope, global, &format!("acde_{name}"), value);
        }
        crate::host::modules::import(scope, &url);
    });
    runtime.run_until(|| false)
}

pub fn boot_module(scope: &mut v8::PinScope, url: &str, natives: v8::Local<v8::Value>) {
    let Some(promise) = crate::host::modules::import(scope, url) else { return };
    let boot = v8::Function::builder(boot_entry).data(natives).build(scope);
    if let Some(boot) = boot {
        promise.then(scope, boot);
    }
}

fn boot_entry<'s>(scope: &mut v8::PinScope<'s, '_>, args: v8::FunctionCallbackArguments<'s>, mut rv: v8::ReturnValue) {
    let Ok(namespace) = v8::Local::<v8::Object>::try_from(args.get(0)) else { return };
    let entry = bind::get(scope, namespace, "default");
    let Some(Ok(entry)) = entry.map(v8::Local::<v8::Function>::try_from) else {
        return bind::throw_type_error(scope, "libacde: the bundle has no default export function");
    };
    if let Some(result) = bind::call(scope, entry, &[args.data()]) {
        rv.set(result);
    }
}
