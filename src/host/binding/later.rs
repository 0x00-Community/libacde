use std::sync::Arc;

use super::{Error, Value};

pub(crate) type Work = Box<dyn FnOnce() -> Result<Value, Error> + Send>;

pub(crate) struct Later {
    pub thread: &'static str,
    pub work: Work,
}

impl Later {
    pub(crate) fn new(thread: &'static str, work: impl FnOnce() -> Result<Value, Error> + Send + 'static) -> Self {
        Self { thread, work: Box::new(work) }
    }
}

#[derive(Clone)]
pub(crate) struct Callback(Arc<dyn Fn(Vec<Value>) -> bool + Send + Sync>);

impl Callback {
    pub(crate) fn new(call: impl Fn(Vec<Value>) -> bool + Send + Sync + 'static) -> Self {
        Self(Arc::new(call))
    }

    pub(crate) fn call(&self, args: Vec<Value>) -> bool {
        (self.0)(args)
    }
}
