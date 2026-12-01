use std::cell::RefCell;
use std::sync::{Arc, Mutex, PoisonError};

use crate::host::binding::{Args, Callback, Value};
use crate::host::realm::realm_local;

pub(super) struct Link {
    frame: u32,
    depth: u32,
    parent: Option<Callback>,
    child: Mutex<Mailbox>,
}

#[derive(Default)]
struct Mailbox {
    listener: Option<Callback>,
    queued: Vec<Vec<Value>>,
}

realm_local! {
    static LISTENER: RefCell<Option<Callback>> = const { RefCell::new(None) };
    static UP: RefCell<Option<Arc<Link>>> = const { RefCell::new(None) };
}

impl Link {
    pub(super) fn new(frame: u32, depth: u32) -> Arc<Self> {
        let parent = LISTENER.with(|l| l.borrow().clone());
        Arc::new(Self { frame, depth, parent, child: Mutex::default() })
    }

    pub(super) fn to_child(&self, letter: Vec<Value>) {
        let mut mailbox = self.child.lock().unwrap_or_else(PoisonError::into_inner);
        match &mailbox.listener {
            Some(listener) => _ = listener.call(letter),
            None => mailbox.queued.push(letter),
        }
    }

    fn to_parent(&self, letter: Vec<Value>) {
        if let Some(parent) = &self.parent {
            parent.call(std::iter::once(self.frame.into()).chain(letter).collect());
        }
    }

    fn listen(&self, listener: Callback) {
        let mut mailbox = self.child.lock().unwrap_or_else(PoisonError::into_inner);
        for letter in std::mem::take(&mut mailbox.queued) {
            listener.call(letter);
        }
        mailbox.listener = Some(listener);
    }
}

pub(super) fn letter(args: &mut dyn Args, from: usize) -> Vec<Value> {
    vec![args.string(from).into(), args.string(from + 1).into(), args.bytes(from + 2).into()]
}

pub(super) fn enter(link: Arc<Link>) {
    UP.with(|u| *u.borrow_mut() = Some(link));
}

pub(super) fn depth() -> u32 {
    UP.with(|u| u.borrow().as_ref().map_or(0, |link| link.depth))
}

pub(super) fn listen_frames(listener: Option<Callback>) {
    LISTENER.with(|l| *l.borrow_mut() = listener);
}

pub(super) fn listen_parent(listener: Callback) {
    if let Some(link) = UP.with(|u| u.borrow().clone()) {
        link.listen(listener);
    }
}

pub(super) fn to_parent(letter: Vec<Value>) {
    if let Some(link) = UP.with(|u| u.borrow().clone()) {
        link.to_parent(letter);
    }
}

pub(super) fn clear() {
    LISTENER.with(|l| l.borrow_mut().take());
    UP.with(|u| u.borrow_mut().take());
}
