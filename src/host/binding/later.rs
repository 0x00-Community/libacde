use std::sync::Arc;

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

    pub(crate) fn name(&self) -> &'static str {
        match self.runner {
            Runner::Thread(thread) => thread,
            Runner::On(_) => "an executor",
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
