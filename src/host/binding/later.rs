use std::sync::Arc;

use super::{Error, Value};

pub(crate) type Work = Box<dyn FnOnce() -> Result<Value, Error> + Send>;

pub(crate) type Job = Box<dyn FnOnce() + Send>;

pub(crate) trait Executor: Send + Sync {
    fn submit(&self, job: Job) -> bool;
}

pub(crate) enum Runner {
    Thread(&'static str),
    #[allow(dead_code)]
    On(Arc<dyn Executor>),
}

pub(crate) struct Later {
    pub runner: Runner,
    pub work: Work,
}

impl Later {
    pub(crate) fn new(thread: &'static str, work: impl FnOnce() -> Result<Value, Error> + Send + 'static) -> Self {
        Self { runner: Runner::Thread(thread), work: Box::new(work) }
    }

    #[allow(dead_code)]
    pub(crate) fn on(executor: Arc<dyn Executor>, work: impl FnOnce() -> Result<Value, Error> + Send + 'static) -> Self {
        Self { runner: Runner::On(executor), work: Box::new(work) }
    }

    pub(crate) fn name(&self) -> &'static str {
        match self.runner {
            Runner::Thread(thread) => thread,
            Runner::On(_) => "an executor",
        }
    }
}

#[derive(Clone)]
pub(crate) struct Callback {
    call: Arc<dyn Fn(Vec<Value>) -> bool + Send + Sync>,
    alive: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl Callback {
    pub(crate) fn new(call: impl Fn(Vec<Value>) -> bool + Send + Sync + 'static, alive: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        Self { call: Arc::new(call), alive: Arc::new(alive) }
    }

    pub(crate) fn call(&self, args: Vec<Value>) -> bool {
        (self.call)(args)
    }

    pub(crate) fn alive(&self) -> bool {
        (self.alive)()
    }
}
