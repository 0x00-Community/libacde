use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::LocalKey;

pub(crate) mod v8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RealmId(u32);

impl RealmId {
    pub const MAIN: RealmId = RealmId(0);

    pub const fn get(self) -> u32 {
        self.0
    }

    pub const fn from_u32(id: u32) -> Self {
        Self(id)
    }

    pub const fn is_main(self) -> bool {
        self.0 == 0
    }
}

struct Open {
    id: RealmId,
    alive: Arc<AtomicBool>,
}

thread_local! {
    static NOW: Cell<Now> = const { Cell::new(Now { current: RealmId::MAIN, others: 0 }) };
    static NEXT: Cell<u32> = const { Cell::new(1) };
    static OPEN: RefCell<Vec<Open>> = const { RefCell::new(Vec::new()) };
    static LOCALS: RefCell<Vec<&'static dyn Forget>> = const { RefCell::new(Vec::new()) };
    static CLOSERS: RefCell<Vec<fn(RealmId)>> = const { RefCell::new(Vec::new()) };
}

#[derive(Clone, Copy)]
struct Now {
    current: RealmId,
    others: u32,
}

#[inline]
pub fn current() -> RealmId {
    NOW.with(Cell::get).current
}

#[inline]
fn set_current(id: RealmId) {
    NOW.with(|n| n.set(Now { current: id, ..n.get() }));
}

struct Restore(RealmId);

impl Drop for Restore {
    #[inline]
    fn drop(&mut self) {
        set_current(self.0);
    }
}

#[inline]
pub fn enter<R>(id: RealmId, f: impl FnOnce() -> R) -> R {
    let was = current();
    if was == id {
        return f();
    }
    set_current(id);
    let _restore = Restore(was);
    f()
}

#[inline]
pub fn only_main() -> bool {
    let now = NOW.with(Cell::get);
    now.others == 0 && now.current.is_main()
}

#[allow(dead_code)]
pub fn open() -> RealmId {
    let id = RealmId(NEXT.with(|n| {
        let id = n.get();
        n.set(id.checked_add(1).expect("libacde: realm ids ran out"));
        id
    }));
    OPEN.with(|o| o.borrow_mut().push(Open { id, alive: Arc::new(AtomicBool::new(true)) }));
    NOW.with(|n| n.set(Now { others: n.get().others + 1, ..n.get() }));
    id
}

pub fn is_open(id: RealmId) -> bool {
    id.is_main() || OPEN.with(|o| o.borrow().iter().any(|open| open.id == id))
}

pub fn liveness(id: RealmId) -> Liveness {
    if id.is_main() {
        return Liveness(None);
    }
    let alive = OPEN.with(|o| o.borrow().iter().find(|open| open.id == id).map(|open| open.alive.clone()));
    Liveness(Some(alive.unwrap_or_else(|| Arc::new(AtomicBool::new(false)))))
}

#[derive(Clone)]
pub struct Liveness(Option<Arc<AtomicBool>>);

impl Liveness {
    pub fn alive(&self) -> bool {
        self.0.as_ref().is_none_or(|alive| alive.load(Ordering::SeqCst))
    }
}

pub fn on_close(closer: fn(RealmId)) {
    CLOSERS.with(|c| {
        let mut closers = c.borrow_mut();
        if !closers.iter().any(|known| std::ptr::fn_addr_eq(*known, closer)) {
            closers.push(closer);
        }
    });
}

#[allow(dead_code)]
pub fn close(id: RealmId) {
    let Some(alive) = OPEN.with(|o| o.borrow().iter().find(|open| open.id == id).map(|open| open.alive.clone())) else { return };
    alive.store(false, Ordering::SeqCst);
    let closers = CLOSERS.with(|c| c.borrow().clone());
    enter(id, || {
        for closer in closers {
            closer(id);
        }
    });
    OPEN.with(|o| o.borrow_mut().retain(|open| open.id != id));
    NOW.with(|n| n.set(Now { others: n.get().others - 1, ..n.get() }));
    let locals = LOCALS.with(|l| l.borrow().clone());
    let forgotten: Vec<Box<dyn Any>> = locals.iter().filter_map(|local| local.forget(id)).collect();
    drop(forgotten);
}

trait Forget: Sync {
    fn forget(&'static self, id: RealmId) -> Option<Box<dyn Any>>;
}

pub struct RealmLocal<T: 'static> {
    main: T,
    others: RefCell<Vec<(RealmId, Rc<T>)>>,
    listed: Cell<bool>,
}

impl<T: 'static> RealmLocal<T> {
    pub const fn new(main: T) -> Self {
        Self { main, others: RefCell::new(Vec::new()), listed: Cell::new(false) }
    }

    fn other(&self, id: RealmId) -> Option<Rc<T>> {
        self.others.borrow().iter().find(|(known, _)| *known == id).map(|(_, value)| value.clone())
    }
}

pub struct RealmKey<T: 'static> {
    local: &'static LocalKey<RealmLocal<T>>,
    init: fn() -> T,
}

impl<T: 'static> RealmKey<T> {
    #[doc(hidden)]
    pub const fn new(local: &'static LocalKey<RealmLocal<T>>, init: fn() -> T) -> Self {
        Self { local, init }
    }

    #[inline]
    pub fn with<R>(&'static self, f: impl FnOnce(&T) -> R) -> R {
        let id = current();
        if id.is_main() {
            let mut f = Some(f);
            if let Ok(r) = self.local.try_with(|l| (f.take().expect("called once"))(&l.main)) {
                return r;
            }
            return (f.take().expect("not called"))(&(self.init)());
        }
        f(&self.other_value(id))
    }

    #[inline(never)]
    fn other_value(&'static self, id: RealmId) -> Rc<T> {
        if let Some(value) = self.local.with(|l| l.other(id)) {
            return value;
        }
        let value = Rc::new((self.init)());
        if !is_open(id) {
            return value;
        }
        self.local.with(|l| {
            l.others.borrow_mut().push((id, value.clone()));
            if !l.listed.replace(true) {
                LOCALS.with(|locals| locals.borrow_mut().push(self));
            }
        });
        value
    }
}

impl<T: 'static> Forget for RealmKey<T> {
    fn forget(&'static self, id: RealmId) -> Option<Box<dyn Any>> {
        let taken = self.local.try_with(|l| {
            let mut others = l.others.borrow_mut();
            let at = others.iter().position(|(known, _)| *known == id)?;
            Some(others.swap_remove(at).1)
        });
        taken.ok().flatten().map(|value| Box::new(value) as Box<dyn Any>)
    }
}

impl<T: 'static> RealmKey<RefCell<T>> {
    #[inline]
    pub fn with_borrow<R>(&'static self, f: impl FnOnce(&T) -> R) -> R {
        self.with(|cell| f(&cell.borrow()))
    }

    pub fn set(&'static self, value: T) {
        let old = self.with(|cell| cell.replace(value));
        drop(old);
    }
}

macro_rules! realm_local {
    () => {};
    ($(#[$attr:meta])* $vis:vis static $name:ident: $t:ty = const { $init:expr }; $($rest:tt)*) => {
        $(#[$attr])* $vis static $name: $crate::host::realm::RealmKey<$t> = {
            fn init() -> $t {
                $init
            }
            ::std::thread_local! {
                static LOCAL: $crate::host::realm::RealmLocal<$t> = const { $crate::host::realm::RealmLocal::new($init) };
            }
            $crate::host::realm::RealmKey::new(&LOCAL, init)
        };
        $crate::host::realm::realm_local!($($rest)*);
    };
    ($(#[$attr:meta])* $vis:vis static $name:ident: $t:ty = $init:expr; $($rest:tt)*) => {
        $(#[$attr])* $vis static $name: $crate::host::realm::RealmKey<$t> = {
            fn init() -> $t {
                $init
            }
            ::std::thread_local! {
                static LOCAL: $crate::host::realm::RealmLocal<$t> = $crate::host::realm::RealmLocal::new(init());
            }
            $crate::host::realm::RealmKey::new(&LOCAL, init)
        };
        $crate::host::realm::realm_local!($($rest)*);
    };
}

pub(crate) use realm_local;

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::{RealmId, close, current, enter, is_open, liveness, on_close, open};

    realm_local! {
        static NAME: RefCell<Option<String>> = const { RefCell::new(None) };
        static COUNT: RefCell<u32> = RefCell::new(0);
        static NOISY: RefCell<Option<Noisy>> = RefCell::new(None);
    }

    thread_local! {
        static DROPPED: Cell<u32> = const { Cell::new(0) };
        static CLOSED: RefCell<Vec<(RealmId, RealmId)>> = const { RefCell::new(Vec::new()) };
    }

    struct Noisy;

    impl Drop for Noisy {
        fn drop(&mut self) {
            DROPPED.with(|d| d.set(d.get() + 1));
        }
    }

    fn name() -> Option<String> {
        NAME.with_borrow(Clone::clone)
    }

    #[test]
    fn each_realm_keeps_its_own_values() {
        NAME.set(Some("main".into()));
        let child = open();
        enter(child, || {
            assert_eq!(current(), child);
            assert_eq!(name(), None, "a new realm starts from the initial value");
            NAME.set(Some("child".into()));
            COUNT.set(5);
        });
        assert_eq!(current(), RealmId::MAIN);
        assert_eq!(name().as_deref(), Some("main"));
        assert_eq!(COUNT.with_borrow(|c| *c), 0);
        enter(child, || assert_eq!((name().as_deref(), COUNT.with_borrow(|c| *c)), (Some("child"), 5)));
    }

    #[test]
    fn closing_a_realm_drops_its_values_and_runs_the_closers() {
        fn closer(id: RealmId) {
            CLOSED.with(|c| c.borrow_mut().push((id, current())));
        }
        on_close(closer);
        on_close(closer);
        let child = open();
        let alive = liveness(child);
        enter(child, || NOISY.set(Some(Noisy)));
        assert!(alive.alive() && is_open(child));
        close(child);
        assert!(!alive.alive() && !is_open(child));
        assert_eq!(DROPPED.with(Cell::get), 1);
        assert_eq!(CLOSED.with(|c| c.borrow().clone()), vec![(child, child)], "a closer runs once, inside the realm it closes");
        enter(child, || {
            NAME.set(Some("late".into()));
            assert_eq!(name(), None, "a closed realm keeps nothing");
        });
        assert!(liveness(RealmId::MAIN).alive());
    }

    #[test]
    fn enter_restores_the_realm_after_a_panic() {
        let child = open();
        let unwound = std::panic::catch_unwind(|| enter(child, || panic!("inside")));
        assert!(unwound.is_err());
        assert_eq!(current(), RealmId::MAIN);
    }
}
