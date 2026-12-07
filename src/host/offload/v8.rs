use std::cell::RefCell;

use super::{Job, Pool};
use crate::host::bind;
use crate::host::binding::Slab;
use crate::host::rt::{self, Msg};

crate::host::realm::realm_local! {
    static CALLBACKS: RefCell<Slab<v8::Global<v8::Function>>> = RefCell::default();
}

pub type Settle<T> = fn(&mut v8::PinScope, v8::Local<v8::PromiseResolver>, T);

fn settled<T: Send + 'static>(
    scope: &mut v8::PinScope,
    rv: &mut v8::ReturnValue,
    work: impl FnOnce() -> T + Send + 'static,
    settle: Settle<T>,
) -> Option<(u32, Job)> {
    let (token, promise) = bind::promise(scope)?;
    let lp = rt::current();
    let (tx, realm) = (lp.sender(), crate::host::realm::current());
    lp.keep_alive(true);
    rv.set(promise.into());
    Some((
        token,
        Box::new(move || {
            let value = work();
            _ = tx.send(Msg::Task(Box::new(move |scope| {
                rt::current().keep_alive(false);
                crate::host::realm::v8::run_in(scope, realm, |scope| {
                    if let Some(resolver) = bind::resolver(scope, token) {
                        settle(scope, resolver, value);
                    }
                });
            })));
        }),
    ))
}

fn unsettle(rv: &mut v8::ReturnValue, token: u32) {
    rt::current().keep_alive(false);
    bind::forget_promise(token);
    rv.set_undefined();
}

pub fn run<T: Send + 'static>(scope: &mut v8::PinScope, rv: &mut v8::ReturnValue, thread: &str, work: impl FnOnce() -> T + Send + 'static, settle: Settle<T>) {
    let Some((token, job)) = settled(scope, rv, work, settle) else { return };
    if let Err(e) = std::thread::Builder::new().name(thread.into()).spawn(job) {
        unsettle(rv, token);
        bind::throw_error(scope, &format!("{thread}: {e}"));
    }
}

pub(crate) fn run_on<T: Send + 'static>(
    scope: &mut v8::PinScope,
    rv: &mut v8::ReturnValue,
    executor: &dyn crate::host::binding::Executor,
    work: impl FnOnce() -> T + Send + 'static,
    settle: Settle<T>,
) {
    let Some((token, job)) = settled(scope, rv, work, settle) else { return };
    if !executor.submit(job) {
        unsettle(rv, token);
        bind::throw_error(scope, "the executor's threads are gone");
    }
}

impl Pool {
    pub fn run<T: Send + 'static>(&self, scope: &mut v8::PinScope, rv: &mut v8::ReturnValue, work: impl FnOnce() -> T + Send + 'static, settle: Settle<T>) {
        let Some((token, job)) = settled(scope, rv, work, settle) else { return };
        let sent = self.tx.lock().map_err(|_| ()).and_then(|tx| tx.send(job).map_err(|_| ()));
        if sent.is_err() {
            unsettle(rv, token);
            bind::throw_error(scope, "the pool's threads are gone");
        }
    }
}

pub fn clear() {
    let callbacks = CALLBACKS.with(|c| std::mem::take(&mut *c.borrow_mut()));
    drop(callbacks);
}

pub fn json<'s>(scope: &mut v8::PinScope<'s, '_>, value: &serde_json::Value) -> v8::Local<'s, v8::Value> {
    let text = bind::string(scope, &value.to_string());
    v8::json::parse(scope, text).unwrap_or_else(|| v8::null(scope).into())
}

pub fn failure<'s>(scope: &mut v8::PinScope<'s, '_>, message: &str, status: Option<i32>, code: &str) -> v8::Local<'s, v8::Value> {
    crate::host::binding::v8::error_value(scope, &crate::host::binding::Error::failure(message, status, code))
}
