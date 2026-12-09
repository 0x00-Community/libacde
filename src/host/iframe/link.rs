use std::cell::RefCell;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use crate::host::binding::{Args, Callback, Value};
use crate::host::origin::{self, Authority, Held, Origin};
use crate::host::realm::realm_local;

pub(super) struct Link {
    frame: u32,
    depth: u32,
    parent: Option<Callback>,
    parent_origin: Held,
    child_origin: Held,
    ancestors: Vec<Held>,
    load: Mutex<Option<(super::document::Load, super::document::Step)>>,
    navigation: Mutex<Option<Authority>>,
    ancestor: Mutex<Option<Authority>>,
    child: Mutex<Mailbox>,
    tree: Arc<Tree>,
}

#[derive(Default)]
pub(super) struct Tree(Mutex<Seats>);

#[derive(Default)]
struct Seats {
    held: usize,
    leaving: Vec<JoinHandle<()>>,
}

impl Tree {
    pub(super) fn seat(self: &Arc<Self>, most: usize) -> Option<Seat> {
        self.reap();
        let mut seats = lock(&self.0);
        if seats.held >= most {
            return None;
        }
        seats.held += 1;
        Some(Seat(Some(self.clone())))
    }

    fn reap(&self) {
        let gone: Vec<JoinHandle<()>> = {
            let mut seats = lock(&self.0);
            let (gone, leaving) = std::mem::take(&mut seats.leaving).into_iter().partition(JoinHandle::is_finished);
            seats.leaving = leaving;
            gone
        };
        if gone.is_empty() {
            return;
        }
        let joined = gone.len();
        for thread in gone {
            _ = thread.join();
        }
        lock(&self.0).held -= joined;
    }
}

pub(super) struct Seat(Option<Arc<Tree>>);

impl Seat {
    pub(super) fn leave_with(mut self, thread: JoinHandle<()>) {
        if let Some(tree) = self.0.take() {
            lock(&tree.0).leaving.push(thread);
        }
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        if let Some(tree) = self.0.take() {
            lock(&tree.0).held -= 1;
        }
    }
}

#[derive(Default)]
struct Mailbox {
    listener: Option<Callback>,
    queued: Vec<(Letter, Origin)>,
}

pub(super) struct Letter {
    pub(super) kind: String,
    pub(super) target: String,
    pub(super) data: Option<Vec<u8>>,
}

pub(super) const NAVIGATING: [&str; 4] = ["navigate", "parent", "top", "open"];

realm_local! {
    static LISTENER: RefCell<Option<Callback>> = const { RefCell::new(None) };
    static UP: RefCell<Option<Arc<Link>>> = const { RefCell::new(None) };
    static ROOT: RefCell<Option<Arc<Tree>>> = const { RefCell::new(None) };
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn addressed(letter: Letter, receiver: &Held) -> Option<Vec<Value>> {
    sent(letter, origin::current().origin(), receiver)
}

fn sent(letter: Letter, sender: &Origin, receiver: &Held) -> Option<Vec<Value>> {
    let receiver = origin::read(receiver);
    if !receiver.origin().matches_target(&letter.target, sender) {
        log::debug!(
            "{}: a '{}' letter for {} is not delivered to a frame of {}",
            crate::host::rt::web_name(),
            letter.kind,
            letter.target,
            receiver.origin().serialized()
        );
        return None;
    }
    Some(vec![letter.kind.into(), sender.serialized().into(), letter.data.into()])
}

impl Link {
    pub(super) fn new(frame: u32, depth: u32, child_origin: Held, load: super::document::Load, step: super::document::Step) -> Arc<Self> {
        let parent = LISTENER.with(|l| l.borrow().clone());
        let parent_origin = origin::held().unwrap_or_else(|| origin::Realm::unset().held());
        let ancestors = load.ancestors.clone();
        Arc::new(Self {
            frame,
            depth,
            parent,
            parent_origin,
            child_origin,
            ancestors,
            load: Mutex::new(Some((load, step))),
            navigation: Mutex::default(),
            ancestor: Mutex::default(),
            child: Mutex::default(),
            tree: tree(),
        })
    }

    pub(super) fn to_child(&self, letter: Letter) {
        let sender = origin::current().origin().clone();
        let mut mailbox = lock(&self.child);
        match &mailbox.listener {
            Some(listener) => {
                if let Some(letter) = sent(letter, &sender, &self.child_origin) {
                    listener.call(letter);
                }
            }
            None => mailbox.queued.push((letter, sender)),
        }
    }

    fn sandbox_lets(&self, kind: &str) -> bool {
        let realm = origin::current();
        let sandbox = realm.sandbox();
        let top = || {
            origin::allows(sandbox, "allow-top-navigation")
                || (origin::allows(sandbox, "allow-top-navigation-by-user-activation") && crate::host::activation::transient())
        };
        match kind {
            "top" => top(),
            "parent" => sandbox.is_none() || (self.depth == 1 && top()),
            "open" => origin::allows(sandbox, "allow-popups"),
            _ => true,
        }
    }

    fn to_parent(&self, letter: Letter, relayed: Option<&Authority>) {
        if NAVIGATING.contains(&letter.kind.as_str()) && !self.sandbox_lets(&letter.kind) {
            log::warn!("{}: a sandboxed frame's '{}' is refused: its sandbox does not allow it", crate::host::rt::web_name(), letter.kind);
            return;
        }
        if NAVIGATING.contains(&letter.kind.as_str()) {
            let authority = Authority::of(&origin::current()).meet(relayed);
            let url = letter.data.as_deref().map(String::from_utf8_lossy).unwrap_or_default();
            if !authority.may_go_to(&url) {
                log::warn!(
                    "{}: a frame's '{}' to {} is refused: neither it nor the frames it relays for may go there",
                    crate::host::rt::web_name(),
                    letter.kind,
                    url.chars().take(120).collect::<String>()
                );
                return;
            }
            match letter.kind.as_str() {
                "navigate" => *lock(&self.navigation) = Some(authority),
                "parent" | "top" => *lock(&self.ancestor) = Some(authority),
                _ => {}
            }
        }
        let Some(parent) = &self.parent else { return };
        let Some(letter) = addressed(letter, &self.parent_origin) else { return };
        parent.call(std::iter::once(self.frame.into()).chain(letter).collect());
    }

    fn listen(&self, listener: Callback) {
        let mut mailbox = lock(&self.child);
        for (letter, sender) in std::mem::take(&mut mailbox.queued) {
            if let Some(letter) = sent(letter, &sender, &self.child_origin) {
                listener.call(letter);
            }
        }
        mailbox.listener = Some(listener);
    }

    pub(super) fn take_navigation(&self) -> Option<Authority> {
        lock(&self.navigation).take()
    }

    pub(super) fn take_ancestor(&self) -> Option<Authority> {
        lock(&self.ancestor).take()
    }

    fn take_load(&self) -> Option<(super::document::Load, super::document::Step, Held)> {
        lock(&self.load).take().map(|(load, step)| (load, step, self.child_origin.clone()))
    }
}

pub(super) fn letter(args: &mut dyn Args, from: usize) -> Letter {
    Letter { kind: args.string(from), target: args.string(from + 1), data: args.bytes(from + 2) }
}

pub(super) fn enter(link: Arc<Link>) {
    UP.with(|u| *u.borrow_mut() = Some(link));
}

pub(super) fn ancestors() -> Vec<Held> {
    let own = origin::held().unwrap_or_else(|| origin::Realm::unset().held());
    let above = UP.with(|u| u.borrow().as_ref().map(|link| link.ancestors.clone())).unwrap_or_default();
    std::iter::once(own).chain(above).collect()
}

pub(super) fn tree() -> Arc<Tree> {
    UP.with(|u| u.borrow().as_ref().map(|link| link.tree.clone())).unwrap_or_else(|| ROOT.with(|r| r.borrow_mut().get_or_insert_with(Arc::default).clone()))
}

pub(super) fn depth() -> u32 {
    UP.with(|u| u.borrow().as_ref().map_or(0, |link| link.depth))
}

pub(super) fn load() -> Option<(super::document::Load, super::document::Step, Held)> {
    UP.with(|u| u.borrow().clone()).and_then(|link| link.take_load())
}

pub(super) fn listen_frames(listener: Option<Callback>) {
    LISTENER.with(|l| *l.borrow_mut() = listener);
}

pub(super) fn listen_parent(listener: Callback) {
    if let Some(link) = UP.with(|u| u.borrow().clone()) {
        link.listen(listener);
    }
}

pub(super) fn to_parent(letter: Letter, relayed: Option<&Authority>) {
    if let Some(link) = UP.with(|u| u.borrow().clone()) {
        link.to_parent(letter, relayed);
    }
}

pub(super) fn clear() {
    LISTENER.with(|l| l.borrow_mut().take());
    UP.with(|u| u.borrow_mut().take());
    ROOT.with(|r| r.borrow_mut().take());
}
