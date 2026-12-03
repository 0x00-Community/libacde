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
        let enter = v8::Function::builder(enter_main).data(main.global(scope).into()).build(scope)?;
        bind::set(scope, natives, "enter", enter.into());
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

fn enter_main(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let Ok(run) = v8::Local::<v8::Function>::try_from(args.get(0)) else {
        return bind::throw_type_error(scope, "world.enter: not a function");
    };
    let Ok(main) = v8::Local::<v8::Object>::try_from(args.data()) else { return };
    let Some(context) = main.get_creation_context(scope) else { return };
    let receiver = v8::undefined(scope).into();
    let result = {
        let scope = &mut v8::ContextScope::new(scope, context);
        run.call(scope, receiver, &[])
    };
    if let Some(result) = result {
        rv.set(result);
    }
}

fn bridged(scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
    let Ok(target) = v8::Local::<v8::Function>::try_from(args.data()) else { return };
    let Some(world) = target.get_creation_context(scope) else { return };
    let given: Vec<v8::Local<v8::Value>> = (0..args.length()).map(|i| args.get(i)).collect();
    let receiver = args.this().into();
    let outcome = {
        let scope = &mut v8::ContextScope::new(scope, world);
        v8::tc_scope!(let tc, scope);
        match target.call(tc, receiver, &given) {
            Some(result) => Ok(v8::Global::new(tc, result)),
            None if tc.has_terminated() => return,
            None => Err(tc.exception().map(|e| v8::Global::new(tc, e))),
        }
    };
    match outcome {
        Ok(result) => rv.set(v8::Local::new(scope, result)),
        Err(thrown) => {
            let thrown = thrown.map(|e| v8::Local::new(scope, e));
            let safe = match thrown {
                Some(thrown) if belongs_here(scope, thrown) => thrown,
                _ => {
                    let message = bind::string(scope, "an error from the isolated world could not cross");
                    v8::Exception::error(scope, message)
                }
            };
            scope.throw_exception(safe);
        }
    }
}

fn belongs_here(scope: &mut v8::PinScope, value: v8::Local<v8::Value>) -> bool {
    let Ok(object) = v8::Local::<v8::Object>::try_from(value) else { return true };
    let here = scope.get_current_context().global(scope);
    object.get_creation_context(scope).is_some_and(|context| context.global(scope).strict_equals(here.into()))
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
            assert_eq!(
                eval(scope, "(() => { try { return String(rawMain.secret) } catch (e) { return 'blocked' } })()"),
                "blocked",
                "the main global proxy itself is guarded by its token"
            );
            eval(scope, "globalThis.hidden = 'world'; globalThis.made = bridge(function (a) { return [typeof this, a * 2, typeof hidden].join() })");
            eval(
                scope,
                "globalThis.throws = bridge(function () { throw { world: globalThis } }); globalThis.throwsPlain = bridge(function () { throw 'text' })",
            );
            eval(scope, "helper('set', 'throws', throws); helper('set', 'throwsPlain', throwsPlain)");
            assert_eq!(eval(scope, "helper('set', 'made', made) && 'set'"), "set");
        });
        rt.task(|scope| {
            assert_eq!(eval(scope, "made(21)"), "object,42,string", "a bridged function runs the world function");
            assert_eq!(eval(scope, "made.constructor === Function"), "true", "a bridged function is the main world's");
            assert_eq!(
                eval(scope, "(() => { try { throws() } catch (e) { return [e instanceof Error, 'world' in e, e.message].join() } })()"),
                "true,false,an error from the isolated world could not cross",
                "a world object thrown across the bridge is replaced by a main error"
            );
            assert_eq!(eval(scope, "(() => { try { throwsPlain() } catch (e) { return e } })()"), "text", "a thrown primitive crosses as it is");
            assert_eq!(
                eval(scope, "(() => { try { return String(worldGlobal.hidden) } catch (e) { return 'blocked' } })()"),
                "blocked",
                "the main world cannot read the world's global"
            );
        });
    }

    const PRELOAD: &str = r#"
import { world } from 'acde:world'
const listeners = []
world.exposeInMainWorld('ipc', {
  invoke: async (channel, ...args) => ({ channel, args }),
  compiled: () => Function('return 6')(),
  on: (channel, cb) => void listeners.push((event, ...args) => cb(undefined, ...args)),
  deliver: (channel) => void setTimeout(() => {
    for (const listener of listeners) listener({ sender: {} }, { path: '/notes/second.md', size: 9 }, [1, 2])
  }, 0),
})
"#;

    const PAGE: &str = r#"
globalThis.outcome = 'pending'
const step = (name, run) => {
  try {
    return run()
  } catch (error) {
    return `${name} threw: ${error.message}`
  }
}
globalThis.control.importModule(globalThis.preload).then(() => {
  ipc.on('changed', (event, file, list) => {
    const made = step('Function', () => Function('return 7')())
    const reply = step('invoke', () => ipc.invoke('children', file.path))
    if (!(reply instanceof Promise)) return void (outcome = [reply, made].join())
    reply.then(
      (value) => { outcome = [String(event), file.path, file.size, list.join('+'), value.channel, value.args[0], made, step('compiled', () => ipc.compiled())].join() },
      (error) => { outcome = 'rejected: ' + error.message },
    )
  })
  ipc.deliver('changed')
}, (error) => { outcome = 'preload failed: ' + error })
"#;

    #[test]
    fn a_page_callback_called_from_a_world_task_gets_the_ipc_data_and_each_side_runs_in_its_own_context() {
        let dir = std::env::temp_dir().join(format!("acde-world-ipc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let preload = dir.join("preload.mjs");
        std::fs::write(&preload, PRELOAD).expect("preload");
        let url = url::Url::from_file_path(&preload).expect("file url").to_string();
        let mut rt = Runtime::new(None, "world-ipc", std::sync::Arc::new(Headless));
        rt.task(|scope| {
            let natives = v8::Object::new(scope);
            super::install(scope, natives);
            let global = scope.get_current_context().global(scope);
            crate::host::bind::set(scope, global, "natives", natives.into());
            let key = crate::host::bind::string(scope, &url);
            crate::host::bind::set(scope, global, "preload", key.into());
            eval(
                scope,
                "globalThis.control = null; natives.world.create({ origin: 'http://acde.local', backendPort: null, mode: 'isolated', importInMain: (url) => import(url) }).then((made) => { globalThis.control = made }); 'started'",
            );
        });
        assert_eq!(rt.run_until(|| false), 0);
        rt.task(|scope| {
            assert_eq!(eval(scope, "typeof control.importModule"), "function", "the world started");
            eval(scope, PAGE);
        });
        assert_eq!(rt.run_until(|| false), 0);
        let outcome = rt.task(|scope| eval(scope, "outcome"));
        _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            outcome, "undefined,/notes/second.md,9,1+2,children,/notes/second.md,7,6",
            "a world timer calls the page's callback with copies of the IPC data; the exposed async function gives the page a promise, \
             and Function works on both sides (V8 checks the entered context for both)"
        );
    }
}
