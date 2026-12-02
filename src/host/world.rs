use std::rc::Rc;

use crate::host::bind;
use crate::host::modules::{self, Loader};
use crate::host::realm::{self, RealmId};

const MAIN_HELPER: &str = r#"(() => {
  const g = globalThis
  const { get, set, has, ownKeys, getOwnPropertyDescriptor, defineProperty, deleteProperty, getPrototypeOf } = Reflect
  return (op, key, value) => {
    switch (op) {
      case 'get': return get(g, key)
      case 'set': return set(g, key, value)
      case 'has': return has(g, key)
      case 'keys': return ownKeys(g)
      case 'descriptor': return getOwnPropertyDescriptor(g, key)
      case 'define': return defineProperty(g, key, value)
      case 'delete': return deleteProperty(g, key)
      case 'global': return g
      case 'proto': return getPrototypeOf(g)
    }
  }
})()"#;

struct WorldLoader;

impl Loader for WorldLoader {
    fn resolve(&self, specifier: &str, referrer: &str) -> Result<String, String> {
        realm::enter(RealmId::MAIN, || crate::host::dom::WebLoader.resolve(specifier, referrer))
    }

    fn load(&self, url: &str) -> Result<String, String> {
        realm::enter(RealmId::MAIN, || crate::host::dom::WebLoader.load(url))
    }
}

pub(crate) fn install(scope: &mut v8::PinScope, natives: v8::Local<v8::Object>) {
    let world = v8::Object::new(scope);
    crate::methods!(scope, world, plain; "create" => create);
    bind::set(scope, natives, "world", world.into());
}

fn compile<'s>(scope: &mut v8::PinScope<'s, '_>, source: &str) -> Option<v8::Local<'s, v8::Value>> {
    let source = v8::String::new(scope, source)?;
    v8::Script::compile(scope, source, None)?.run(scope)
}

fn create(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let main = scope.get_current_context();
    if realm::v8::here(scope) != RealmId::MAIN {
        return bind::throw_type_error(scope, "world.create: only the page's main world opens an isolated world");
    }
    realm::v8::adopt(scope, main, RealmId::MAIN);
    let Some(helper) = compile(scope, MAIN_HELPER) else {
        return bind::throw_type_error(scope, "world.create: the main world's helper did not compile");
    };
    let options = args.get(0);
    let resources = crate::host::dom::resources();
    let id = realm::open();
    let context = v8::Context::new(scope, Default::default());
    let token = v8::Object::new(scope);
    context.set_security_token(token.into());
    realm::v8::adopt(scope, context, id);
    let scope = &mut v8::ContextScope::new(scope, context);
    let promise = realm::enter(id, || {
        modules::set_loader(Rc::new(WorldLoader));
        crate::host::dom::adopt_resources(resources);
        let natives = v8::Object::new(scope);
        let host = crate::host::host::object(scope);
        bind::set(scope, natives, "host", host.into());
        let backend = v8::Object::new(scope);
        crate::host::binding::v8::install(scope, backend, crate::host::backend::BACKEND);
        bind::set(scope, natives, "backend", backend.into());
        bind::set(scope, natives, "main", helper);
        bind::set(scope, natives, "options", options);
        let bridge = v8::Function::builder(bridge).data(main.global(scope).into()).build(scope)?;
        bind::set(scope, natives, "bridge", bridge.into());
        let function = v8::Function::builder(main_function).data(main.global(scope).into()).build(scope)?;
        bind::set(scope, natives, "mainFunction", function.into());
        let imported = modules::import(scope, crate::host::bundle::WORLD_URL)?;
        let boot = v8::Function::builder(boot).data(natives.into()).build(scope)?;
        imported.then(scope, boot)
    });
    match promise {
        Some(promise) => rv.set(promise.into()),
        None => bind::throw_type_error(scope, "world.create: the isolated world did not start"),
    }
}

fn boot<'s>(scope: &mut v8::PinScope<'s, '_>, args: v8::FunctionCallbackArguments<'s>, mut rv: v8::ReturnValue) {
    let Ok(namespace) = v8::Local::<v8::Object>::try_from(args.get(0)) else { return };
    let Some(Ok(entry)) = bind::get(scope, namespace, "default").map(v8::Local::<v8::Function>::try_from) else {
        return bind::throw_type_error(scope, "libacde: the world bundle has no default export function");
    };
    if let Some(result) = bind::call(scope, entry, &[args.data()]) {
        rv.set(result);
    }
}

fn bridge(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let Ok(target) = v8::Local::<v8::Function>::try_from(args.get(0)) else {
        return bind::throw_type_error(scope, "world.bridge: not a function");
    };
    let Ok(main) = v8::Local::<v8::Object>::try_from(args.data()) else { return };
    let Some(context) = main.get_creation_context(scope) else { return };
    let made = {
        let scope = &mut v8::ContextScope::new(scope, context);
        v8::Function::builder(bridged).data(target.into()).build(scope)
    };
    if let Some(made) = made {
        rv.set(made.into());
    }
}

fn main_function(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let source = bind::arg_string(scope, &args, 0);
    let Ok(main) = v8::Local::<v8::Object>::try_from(args.data()) else { return };
    let Some(context) = main.get_creation_context(scope) else { return };
    let made = {
        let scope = &mut v8::ContextScope::new(scope, context);
        compile(scope, &format!("({source})"))
    };
    match made {
        Some(made) if made.is_function() => rv.set(made),
        _ => bind::throw_type_error(scope, "world.mainFunction: not the source of a function"),
    }
}

fn bridged(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let Ok(target) = v8::Local::<v8::Function>::try_from(args.data()) else { return };
    let given: Vec<v8::Local<v8::Value>> = (0..args.length()).map(|i| args.get(i)).collect();
    let receiver = args.this().into();
    if let Some(result) = target.call(scope, receiver, &given) {
        rv.set(result);
    }
}

#[cfg(test)]
mod tests {
    use super::{MAIN_HELPER, compile};
    use crate::host::platform::Headless;
    use crate::host::rt::Runtime;

    fn eval(scope: &mut v8::PinScope, source: &str) -> String {
        let value = compile(scope, source).expect(source);
        value.to_rust_string_lossy(scope)
    }

    #[test]
    fn a_world_with_its_own_token_reaches_the_main_global_only_through_the_helper_and_bridged_functions() {
        let mut rt = Runtime::new(None, "world", std::sync::Arc::new(Headless));
        rt.task(|scope| {
            let main = scope.get_current_context();
            let helper = compile(scope, MAIN_HELPER).expect("helper");
            let other = v8::Context::new(scope, Default::default());
            let token = v8::Object::new(scope);
            other.set_security_token(token.into());
            let main_global = main.global(scope);
            let world_global = {
                let scope = &mut v8::ContextScope::new(scope, other);
                let global = other.global(scope);
                let (key, raw) = (crate::host::bind::key(scope, "helper"), crate::host::bind::key(scope, "rawMain"));
                global.set(scope, key.into(), helper);
                global.set(scope, raw.into(), main_global.into());
                let bridge = v8::Function::builder(super::bridge).data(main_global.into()).build(scope).expect("bridge");
                let key = crate::host::bind::key(scope, "bridge");
                global.set(scope, key.into(), bridge.into());
                global
            };
            let key = crate::host::bind::key(scope, "worldGlobal");
            main_global.set(scope, key.into(), world_global.into());
            eval(scope, "globalThis.secret = 'main'; globalThis.mainObject = { n: 1 }");
            let scope = &mut v8::ContextScope::new(scope, other);
            assert_eq!(eval(scope, "String(helper('get', 'secret'))"), "main", "the helper reads the main global");
            assert_eq!(eval(scope, "helper('get', 'mainObject').n"), "1", "main objects are ordinary objects to the world");
            assert_eq!(eval(scope, "(() => { try { return String(rawMain.secret) } catch (e) { return 'blocked' } })()"), "blocked", "the main global proxy itself is guarded by its token");
            eval(scope, "globalThis.hidden = 'world'; globalThis.made = bridge(function (a) { return [typeof this, a * 2, typeof hidden].join() })");
            assert_eq!(eval(scope, "helper('set', 'made', made) && 'set'"), "set");
        });
        rt.task(|scope| {
            assert_eq!(eval(scope, "made(21)"), "object,42,string", "a bridged function runs the world function");
            assert_eq!(eval(scope, "made.constructor === Function"), "true", "a bridged function is the main world's");
            assert_eq!(eval(scope, "(() => { try { return String(worldGlobal.hidden) } catch (e) { return 'blocked' } })()"), "blocked", "the main world cannot read the world's global");
        });
    }
}
