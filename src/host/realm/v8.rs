use std::cell::RefCell;
use std::rc::Rc;

use super::{RealmId, enter, realm_local};

struct Tag(RealmId);

realm_local! {
    static CONTEXT: RefCell<Option<v8::Global<v8::Context>>> = const { RefCell::new(None) };
}

#[allow(dead_code)]
pub(crate) fn adopt(scope: &mut v8::PinScope, context: v8::Local<v8::Context>, id: RealmId) {
    if !id.is_main() {
        context.set_slot(Rc::new(Tag(id)));
    }
    let context = v8::Global::new(scope, context);
    enter(id, || CONTEXT.set(Some(context)));
}

pub(crate) fn of(context: v8::Local<v8::Context>) -> RealmId {
    context.get_slot::<Tag>().map_or(RealmId::MAIN, |tag| tag.0)
}

pub(crate) fn here(scope: &mut v8::PinScope) -> RealmId {
    if super::only_main() {
        return RealmId::MAIN;
    }
    of(scope.get_current_context())
}

pub(crate) fn context<'s>(scope: &mut v8::PinScope<'s, '_>, id: RealmId) -> Option<v8::Local<'s, v8::Context>> {
    let context = enter(id, || CONTEXT.with_borrow(Clone::clone))?;
    Some(v8::Local::new(scope, context))
}

pub(crate) fn run_in<R>(scope: &mut v8::PinScope, id: RealmId, f: impl FnOnce(&mut v8::PinScope) -> R) -> R {
    enter(id, || {
        if here(scope) == id {
            return f(scope);
        }
        match context(scope, id) {
            Some(context) => {
                let scope = &mut v8::ContextScope::new(scope, context);
                f(scope)
            }
            None => f(scope),
        }
    })
}

pub(crate) fn entering(callback: impl crate::host::bind::PlainCallback) -> impl crate::host::bind::PlainCallback {
    move |scope: &mut v8::PinScope, args: v8::FunctionCallbackArguments, rv: v8::ReturnValue| {
        if super::only_main() {
            return callback(scope, args, rv);
        }
        enter(of(scope.get_current_context()), || callback(scope, args, rv))
    }
}

pub(crate) fn task(id: RealmId, task: impl FnOnce(&mut v8::PinScope) + Send + 'static) -> crate::napi::ScopeTask {
    Box::new(move |scope| {
        if super::is_open(id) {
            run_in(scope, id, task);
        }
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use crate::host::binding::{Later, Runner, Value};
    use crate::host::realm::{self, RealmId, realm_local};
    use crate::host::rt::Runtime;

    realm_local! {
        static NAME: RefCell<String> = RefCell::new(String::new());
    }

    thread_local! {
        static POSTED: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    }

    fn here() -> Value {
        f64::from(realm::current().get()).into()
    }

    crate::host::binding::natives! { TEST:
        "realm" => fn realm_now(args) {
            Ok(here())
        }
        "remember" => fn remember(args) {
            NAME.set(args.string(0));
            Ok(Value::Undefined)
        }
        "name" => fn name(args) {
            Ok(NAME.with_borrow(Clone::clone).into())
        }
        "later" => fn later(args) {
            Ok(Value::Later(Later::then(Runner::Thread("realm-test"), || Ok(()), |()| Ok(here()))))
        }
        "callback" => fn callback(args) {
            let callback = args.callback(0).expect("a function");
            callback.call_with(|| Some(vec![here()]), || {});
            Ok(Value::Undefined)
        }
        "post" => fn post(args) {
            args.post().post(|| POSTED.with(|p| p.borrow_mut().push(realm::current().get())));
            Ok(Value::Undefined)
        }
    }

    fn eval(scope: &mut v8::PinScope, code: &str) -> String {
        v8::tc_scope!(let tc, scope);
        let source = v8::String::new(tc, code).expect("source");
        match v8::Script::compile(tc, source, None).and_then(|s| s.run(tc)) {
            Some(value) => value.to_rust_string_lossy(tc),
            None => {
                let thrown = tc.exception().map(|e| e.to_rust_string_lossy(tc)).unwrap_or_default();
                panic!("{code}: {thrown}")
            }
        }
    }

    fn plain(_: &mut v8::PinScope, _: v8::FunctionCallbackArguments, mut rv: v8::ReturnValue) {
        rv.set_uint32(realm::current().get());
    }

    fn natives(scope: &mut v8::PinScope, context: v8::Local<v8::Context>) {
        let natives = v8::Object::new(scope);
        crate::host::binding::v8::install(scope, natives, TEST);
        crate::host::bind::method(scope, natives, "plain", plain);
        let key = crate::host::bind::key(scope, "natives");
        context.global(scope).set(scope, key.into(), natives.into());
    }

    fn two_realms(rt: &mut Runtime) -> RealmId {
        let child = realm::open();
        rt.task(|scope| {
            let main = scope.get_current_context();
            super::adopt(scope, main, RealmId::MAIN);
            natives(scope, main);
            let other = v8::Context::new(scope, Default::default());
            other.set_security_token(main.get_security_token(scope));
            super::adopt(scope, other, child);
            super::run_in(scope, child, |scope| natives(scope, other));
            let (key, parent) = (crate::host::bind::key(scope, "child"), crate::host::bind::key(scope, "parent"));
            main.global(scope).set(scope, key.into(), other.global(scope).into());
            other.global(scope).set(scope, parent.into(), main.global(scope).into());
        });
        child
    }

    #[test]
    fn two_contexts_in_one_isolate_route_natives_and_deliveries_to_their_own_realm() {
        let mut rt = Runtime::new(None, "realms", std::sync::Arc::new(crate::host::platform::Headless));
        let child = two_realms(&mut rt);
        let id = child.get().to_string();
        rt.task(|scope| {
            assert_eq!(super::here(scope), RealmId::MAIN);
            assert_eq!(eval(scope, "natives.realm()"), "0");
            assert_eq!(eval(scope, "child.natives.realm()"), id, "the child's native runs in the child's realm, called from the main realm");
            assert_eq!(eval(scope, "child.natives.plain() + '|' + natives.plain()"), format!("{id}|0"), "a plain V8 callback runs in the realm of its context");
            eval(scope, "natives.remember('main'); child.natives.remember('child')");
            assert_eq!(eval(scope, "natives.name() + '|' + child.natives.name()"), "main|child");
            eval(scope, "child.eval(\"globalThis.fromParent = parent.natives.realm()\")");
            assert_eq!(eval(scope, "String(child.fromParent)"), "0", "the main realm's native runs in the main realm, called from the child");
            eval(scope, "child.natives.later().then(v => globalThis.later = v); natives.later().then(v => globalThis.mainLater = v)");
            eval(scope, "child.eval('natives.callback(v => { globalThis.called = [v, typeof parent] })')");
            eval(scope, "child.natives.post(); natives.post()");
        });
        assert_eq!(rt.run_until(|| false), 0);
        rt.task(|scope| {
            assert_eq!(eval(scope, "String(later) + '|' + String(mainLater)"), format!("{id}|0"), "a Later finishes in the realm that started it");
            assert_eq!(eval(scope, "String(child.called[0]) + '|' + child.called[1]"), format!("{id}|object"), "a callback is made and called in its realm");
        });
        assert_eq!(POSTED.with(|p| p.borrow().clone()), vec![child.get(), 0], "a posted job runs in the realm that posted it");
        rt.task(|scope| eval(scope, "child.eval('natives.callback(() => { globalThis.late = true })')"));
        realm::close(child);
        assert_eq!(rt.run_until(|| false), 0);
        rt.task(|scope| assert_eq!(eval(scope, "String(child.late)"), "undefined", "nothing is delivered to a closed realm"));
    }

    #[test]
    fn timers_end_of_task_hooks_and_error_reports_belong_to_their_realm() {
        let mut rt = Runtime::new(None, "realm-loop", std::sync::Arc::new(crate::host::platform::Headless));
        let child = two_realms(&mut rt);
        let log = std::rc::Rc::new(RefCell::new(Vec::<String>::new()));
        rt.task(|scope| {
            for id in [RealmId::MAIN, child] {
                super::run_in(scope, id, |scope| {
                    eval(scope, "globalThis.reports = []");
                    let reporter = v8::String::new(scope, "(e) => { globalThis.reports.push(String(e.message)) }").expect("source");
                    let reporter = v8::Script::compile(scope, reporter, None).and_then(|s| s.run(scope)).expect("reporter");
                    let reporter = v8::Local::<v8::Function>::try_from(reporter).expect("function");
                    crate::host::rt::current().set_reporter(Some(v8::Global::new(scope, reporter)));
                    let (hooks, timers) = (log.clone(), log.clone());
                    crate::host::rt::current().set_after_task(move |_| {
                        let entry = format!("hook {}", realm::current().get());
                        if hooks.borrow().last() != Some(&entry) {
                            hooks.borrow_mut().push(entry);
                        }
                    });
                    crate::host::rt::current().delay(std::time::Duration::ZERO, move |_| timers.borrow_mut().push(format!("timer {}", realm::current().get())));
                });
            }
        });
        rt.task(|scope| {
            eval(scope, "Promise.reject(new Error('main')); child.eval(\"Promise.reject(new Error('child'))\")");
        });
        assert_eq!(rt.run_until(|| false), 0);
        rt.task(|scope| {
            assert_eq!(
                eval(scope, "reports.join() + '|' + child.reports.join()"),
                "main|child",
                "each realm's reporter gets the rejections of its own promises"
            );
        });
        let log = log.borrow().clone();
        let id = child.get();
        for entry in ["timer 0".to_owned(), format!("timer {id}"), "hook 0".to_owned(), format!("hook {id}")] {
            assert!(log.contains(&entry), "{entry} in {log:?}");
        }
    }
}
