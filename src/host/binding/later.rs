use std::sync::{Arc, Mutex};

use super::{Error, Value};

pub(crate) type Finish = Box<dyn FnOnce() -> Result<Value, Error> + Send>;

pub(crate) enum Done {
    Value(Result<Value, Error>),
    Then(Finish),
}

impl Done {
    pub(crate) fn finish(self) -> Result<Value, Error> {
        match self {
            Self::Value(result) => result,
            Self::Then(finish) => finish(),
        }
    }
}

pub(crate) type Work = Box<dyn FnOnce() -> Done + Send>;

pub(crate) type Job = Box<dyn FnOnce() + Send>;

pub(crate) trait Executor: Send + Sync {
    fn submit(&self, job: Job) -> bool;
}

pub(crate) enum Runner {
    Thread(&'static str),
    On(Arc<dyn Executor>),
    Deferred(Arc<Mutex<Slot>>),
}

pub(crate) type Deliver = Box<dyn FnOnce(Done) + Send>;

pub(crate) enum Slot {
    Waiting(Option<Done>),
    Bound(Deliver),
    Settled,
}

impl Slot {
    pub(crate) fn bind(slot: &Mutex<Slot>, deliver: Deliver) {
        let Ok(mut slot) = slot.lock() else { return };
        match std::mem::replace(&mut *slot, Slot::Settled) {
            Slot::Waiting(Some(done)) => {
                drop(slot);
                deliver(done);
            }
            Slot::Waiting(None) => *slot = Slot::Bound(deliver),
            Slot::Bound(_) | Slot::Settled => {}
        }
    }
}

pub(crate) struct Settle(Option<Arc<Mutex<Slot>>>);

#[allow(dead_code)]
impl Settle {
    pub(crate) fn done(mut self, done: Done) {
        let Some(slot) = self.0.take() else { return };
        let Ok(mut slot) = slot.lock() else { return };
        match std::mem::replace(&mut *slot, Slot::Settled) {
            Slot::Bound(deliver) => {
                drop(slot);
                deliver(done);
            }
            Slot::Waiting(_) => *slot = Slot::Waiting(Some(done)),
            Slot::Settled => {}
        }
    }

    pub(crate) fn ok(self, value: Value) {
        self.done(Done::Value(Ok(value)));
    }

    pub(crate) fn fail(self, error: Error) {
        self.done(Done::Value(Err(error)));
    }

    pub(crate) fn then(self, finish: impl FnOnce() -> Result<Value, Error> + Send + 'static) {
        self.done(Done::Then(Box::new(finish)));
    }
}

impl Drop for Settle {
    fn drop(&mut self) {
        if self.0.is_some() {
            let dropped = Settle(self.0.take());
            dropped.fail(Error::new(super::ErrorKind::Error, "the pending work was dropped without a result"));
        }
    }
}

pub(crate) struct Later {
    pub runner: Runner,
    pub work: Work,
}

impl Later {
    pub(crate) fn new(thread: &'static str, work: impl FnOnce() -> Result<Value, Error> + Send + 'static) -> Self {
        Self { runner: Runner::Thread(thread), work: Box::new(move || Done::Value(work())) }
    }

    pub(crate) fn on(executor: Arc<dyn Executor>, work: impl FnOnce() -> Result<Value, Error> + Send + 'static) -> Self {
        Self { runner: Runner::On(executor), work: Box::new(move || Done::Value(work())) }
    }

    #[allow(dead_code)]
    pub(crate) fn then<T: Send + 'static>(
        runner: Runner,
        work: impl FnOnce() -> Result<T, Error> + Send + 'static,
        finish: impl FnOnce(T) -> Result<Value, Error> + Send + 'static,
    ) -> Self {
        let work = move || match work() {
            Ok(made) => Done::Then(Box::new(move || finish(made))),
            Err(error) => Done::Value(Err(error)),
        };
        Self { runner, work: Box::new(work) }
    }

    #[allow(dead_code)]
    pub(crate) fn deferred() -> (Self, Settle) {
        let slot = Arc::new(Mutex::new(Slot::Waiting(None)));
        let later = Self { runner: Runner::Deferred(slot.clone()), work: Box::new(|| Done::Value(Ok(Value::Undefined))) };
        (later, Settle(Some(slot)))
    }

    pub(crate) fn name(&self) -> &'static str {
        match self.runner {
            Runner::Thread(thread) => thread,
            Runner::On(_) => "an executor",
            Runner::Deferred(_) => "a deferred result",
        }
    }
}

pub(crate) type Make = Box<dyn FnOnce() -> Option<Vec<Value>> + Send>;

pub(crate) type After = Box<dyn FnOnce() + Send>;

pub(crate) struct Delivery {
    pub make: Make,
    pub after: Option<After>,
}

impl Delivery {
    pub(crate) fn run(self, call: impl FnOnce(Vec<Value>)) {
        if let Some(args) = (self.make)() {
            call(args);
        }
        if let Some(after) = self.after {
            after();
        }
    }
}

struct Shared {
    send: Box<dyn Fn(Delivery) -> bool + Send + Sync>,
    alive: Box<dyn Fn() -> bool + Send + Sync>,
    release: std::sync::Mutex<Option<Delivery>>,
}

impl Drop for Shared {
    fn drop(&mut self) {
        let release = self.release.get_mut().ok().and_then(Option::take);
        if let Some(release) = release {
            (self.send)(release);
        }
    }
}

#[derive(Clone)]
pub(crate) struct Post(Arc<dyn Fn(Job) -> bool + Send + Sync>);

impl Post {
    pub(crate) fn new(send: impl Fn(Job) -> bool + Send + Sync + 'static) -> Self {
        Self(Arc::new(send))
    }

    #[allow(dead_code)]
    pub(crate) fn post(&self, job: impl FnOnce() + Send + 'static) -> bool {
        (self.0)(Box::new(job))
    }
}

pub(crate) struct Hold(Option<Box<dyn FnOnce() + Send>>);

impl Hold {
    pub(crate) fn new(release: impl FnOnce() + Send + 'static) -> Self {
        Self(Some(Box::new(release)))
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        if let Some(release) = self.0.take() {
            release();
        }
    }
}

#[derive(Clone)]
pub(crate) struct Callback(Arc<Shared>);

impl Callback {
    pub(crate) fn new(
        send: impl Fn(Delivery) -> bool + Send + Sync + 'static,
        alive: impl Fn() -> bool + Send + Sync + 'static,
        release: impl FnOnce() + Send + 'static,
    ) -> Self {
        let release = Delivery {
            make: Box::new(move || {
                release();
                None
            }),
            after: None,
        };
        Self(Arc::new(Shared { send: Box::new(send), alive: Box::new(alive), release: std::sync::Mutex::new(Some(release)) }))
    }

    pub(crate) fn call(&self, args: Vec<Value>) -> bool {
        (self.0.send)(Delivery { make: Box::new(move || Some(args)), after: None })
    }

    #[allow(dead_code)]
    pub(crate) fn call_then(&self, args: Vec<Value>, after: impl FnOnce() + Send + 'static) -> bool {
        (self.0.send)(Delivery { make: Box::new(move || Some(args)), after: Some(Box::new(after)) })
    }

    pub(crate) fn call_with(&self, make: impl FnOnce() -> Option<Vec<Value>> + Send + 'static, after: impl FnOnce() + Send + 'static) -> bool {
        (self.0.send)(Delivery { make: Box::new(make), after: Some(Box::new(after)) })
    }

    pub(crate) fn alive(&self) -> bool {
        (self.0.alive)()
    }
}
