use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use j8::Glue;
use j8::frame::{Error as JsError, JsObject, Scope, ScopeGlobal, Value as JsValue, ValueBrand};

use crate::host::binding::{After, Callback, Delivery, Hold, Post};

#[derive(Default)]
struct Queue {
    timers: BinaryHeap<Reverse<(Instant, u32)>>,
    live: HashSet<u32>,
    next_id: u32,
    calls: VecDeque<(u32, Delivery)>,
    owed: bool,
    rejected: bool,
    waker: Option<Waker>,
    ticking: bool,
    closed: bool,
    unref: HashSet<u32>,
    holds: usize,
    ends_idle: bool,
    exit: Option<i32>,
}

impl Queue {
    fn idle(&self) -> bool {
        self.ends_idle && self.holds == 0 && self.calls.is_empty() && self.live.iter().all(|id| self.unref.contains(id))
    }

    fn earliest(&mut self) -> Option<Instant> {
        while let Some(&Reverse((at, id))) = self.timers.peek() {
            if self.live.contains(&id) {
                return Some(at);
            }
            self.timers.pop();
        }
        None
    }

    fn wake(&mut self) {
        if let Some(waker) = self.waker.take() {
            waker.wake();
        }
    }

    fn plan(&mut self, now: Instant) -> Plan {
        match self.earliest() {
            Some(at) if at > now => Plan::Sleep(at - now),
            Some(_) if self.waker.is_some() => Plan::Wake,
            _ => Plan::Idle,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Plan {
    Wake,
    Sleep(Duration),
    Idle,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    changed: Condvar,
    busy: AtomicU64,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn tick(self: Arc<Self>) {
        self.tick_with(Instant::now);
    }

    fn tick_with(self: Arc<Self>, clock: impl Fn() -> Instant) {
        let mut queue = self.lock();
        while !queue.closed {
            let plan = queue.plan(clock());
            if plan == Plan::Wake {
                queue.wake();
            }
            queue = match plan {
                Plan::Sleep(wait) => self.changed.wait_timeout(queue, wait).map_or_else(|e| e.into_inner().0, |(q, _)| q),
                Plan::Wake | Plan::Idle => self.changed.wait(queue).unwrap_or_else(std::sync::PoisonError::into_inner),
            };
        }
    }
}

thread_local! {
    static SHARED: RefCell<Option<Arc<Shared>>> = const { RefCell::new(None) };
    static FUNCTIONS: RefCell<crate::host::bind::Slab<ScopeGlobal<'static, ValueBrand>>> = RefCell::default();
    static AFTER: RefCell<Vec<After>> = RefCell::default();
    static REJECTED: RefCell<Vec<[ScopeGlobal<'static, ValueBrand>; 2]>> = RefCell::default();
}

fn shared() -> Arc<Shared> {
    SHARED.with(|s| s.borrow_mut().get_or_insert_with(Arc::default).clone())
}

pub(crate) fn clear() {
    if let Some(shared) = SHARED.with(|s| s.borrow_mut().take()) {
        shared.lock().closed = true;
        shared.changed.notify_all();
    }
    let functions = FUNCTIONS.with(|f| std::mem::take(&mut *f.borrow_mut()));
    drop(functions);
    let after = AFTER.with(|a| std::mem::take(&mut *a.borrow_mut()));
    drop(after);
    let rejected = REJECTED.with(|r| std::mem::take(&mut *r.borrow_mut()));
    drop(rejected);
}

fn delivered() {
    for after in AFTER.with(|a| std::mem::take(&mut *a.borrow_mut())) {
        after();
    }
}

fn enqueue(shared: &Shared, token: u32, delivery: Delivery) -> bool {
    let mut queue = shared.lock();
    if queue.closed {
        return false;
    }
    queue.calls.push_back((token, delivery));
    queue.wake();
    true
}

pub(super) fn owe() {
    let Some(shared) = SHARED.with(|s| s.borrow().clone()) else { return };
    let mut queue = shared.lock();
    queue.owed = true;
    queue.wake();
}

pub(crate) fn rejected<'s>(a: &mut Scope<'s, '_>, promise: JsObject<'s>, reason: JsValue<'s>) {
    let Some(shared) = SHARED.with(|s| s.borrow().clone()) else { return };
    REJECTED.with(|r| r.borrow_mut().push([a.global(reason), a.global(promise.into())]));
    let mut queue = shared.lock();
    queue.rejected = true;
    queue.wake();
}

pub(crate) struct Busy(Arc<Shared>);

impl Busy {
    pub(super) fn ms(&self) -> u64 {
        let since = self.0.busy.load(Ordering::Relaxed);
        if since == 0 { 0 } else { crate::host::rt::busy_stamp().saturating_sub(since).max(1) }
    }
}

pub(super) fn busy() -> Busy {
    Busy(shared())
}

pub(crate) fn end_when_idle() {
    shared().lock().ends_idle = true;
}

pub(crate) fn hold() -> Hold {
    let shared = shared();
    shared.lock().holds += 1;
    Hold::new(move || {
        let mut queue = shared.lock();
        queue.holds -= 1;
        queue.wake();
        drop(queue);
        shared.changed.notify_all();
    })
}

pub(super) fn exit(code: i32) {
    let shared = shared();
    let mut queue = shared.lock();
    queue.exit.get_or_insert(code);
    queue.closed = true;
    queue.wake();
    drop(queue);
    shared.changed.notify_all();
}

pub(crate) fn exit_code() -> Option<i32> {
    SHARED.with(|s| s.borrow().as_ref().and_then(|shared| shared.lock().exit))
}

pub(super) fn closer() -> impl Fn() + Send + 'static {
    let shared = shared();
    move || {
        let mut queue = shared.lock();
        queue.closed = true;
        queue.wake();
        drop(queue);
        shared.changed.notify_all();
    }
}

pub(super) fn post() -> Post {
    let shared = shared();
    Post::new(move |job| {
        enqueue(
            &shared,
            u32::MAX,
            Delivery {
                make: Box::new(move || {
                    job();
                    None
                }),
                after: None,
            },
        )
    })
}

pub(super) fn frame_waker() -> Box<dyn Fn() + Send> {
    let post = post();
    Box::new(move || _ = post.post(crate::host::webnative::request_frame_now))
}

pub(super) fn callback<'s>(a: &mut Scope<'s, '_>, function: JsValue<'s>) -> Callback {
    let token = FUNCTIONS.with(|f| f.borrow_mut().add(a.global(function)));
    let (shared, alive) = (shared(), shared());
    let call = move |delivery| enqueue(&shared, token, delivery);
    let release = move || {
        let entry = FUNCTIONS.with(|f| f.borrow_mut().remove(&token));
        drop(entry);
    };
    Callback::new(call, move || !alive.lock().closed, release)
}

pub(super) enum Next {
    Timer(u32),
    Call(u32, Delivery),
    Rejected,
    Idle,
    Closed,
}

impl<'s> j8::IntoJs<'s> for Next {
    fn into_js(self, a: &mut Scope<'s, '_>) -> Result<JsValue<'s>, JsError> {
        let items = match self {
            Next::Timer(id) => vec![JsValue::Number(0.0), JsValue::Number(f64::from(id))],
            Next::Idle => vec![JsValue::Number(2.0)],
            Next::Rejected => {
                let rejected = REJECTED.with(|r| std::mem::take(&mut *r.borrow_mut()));
                let mut items = vec![JsValue::Number(4.0)];
                items.extend(rejected.iter().flatten().map(|g| a.local(g)));
                items
            }
            Next::Closed => vec![JsValue::Number(3.0)],
            Next::Call(token, Delivery { make, after }) => {
                let args = make();
                if let Some(after) = after {
                    AFTER.with(|q| q.borrow_mut().push(after));
                }
                let function = args.as_ref().and_then(|_| FUNCTIONS.with(|f| f.borrow().get(&token).map(|g| a.local(g))));
                let mut items = vec![JsValue::Number(1.0), function.unwrap_or(JsValue::Undefined)];
                for arg in args.unwrap_or_default() {
                    items.push(super::dom::to_j8(a, arg)?);
                }
                items
            }
        };
        Ok(a.array(items).into())
    }
}

pub(super) struct Waiting(Arc<Shared>);

impl Default for Waiting {
    fn default() -> Self {
        Self(shared())
    }
}

impl Future for Waiting {
    type Output = Next;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Next> {
        let next = self.0.next(cx);
        let since = if next.is_ready() { crate::host::rt::busy_stamp() } else { 0 };
        self.0.busy.store(since, Ordering::Relaxed);
        next
    }
}

impl Shared {
    fn next(&self, cx: &mut Context<'_>) -> Poll<Next> {
        let mut queue = self.lock();
        if queue.closed {
            return Poll::Ready(Next::Closed);
        }
        if queue.rejected {
            queue.rejected = false;
            queue.owed = true;
            return Poll::Ready(Next::Rejected);
        }
        if queue.owed {
            queue.owed = false;
            return Poll::Ready(Next::Idle);
        }
        if queue.earliest().is_some_and(|at| at <= Instant::now())
            && let Some(Reverse((_, id))) = queue.timers.pop()
        {
            queue.live.remove(&id);
            queue.unref.remove(&id);
            queue.owed = true;
            return Poll::Ready(Next::Timer(id));
        }
        if let Some((token, args)) = queue.calls.pop_front() {
            queue.owed = true;
            return Poll::Ready(Next::Call(token, args));
        }
        if queue.idle() {
            queue.closed = true;
            return Poll::Ready(Next::Closed);
        }
        queue.waker = Some(cx.waker().clone());
        drop(queue);
        self.changed.notify_all();
        Poll::Pending
    }
}

pub(crate) struct TaskNatives;

#[j8::object("tasks")]
impl TaskNatives {
    fn set_timer(ms: f64) -> u32 {
        let shared = shared();
        let mut queue = shared.lock();
        queue.next_id = queue.next_id.wrapping_add(1).max(1);
        let id = queue.next_id;
        let wait = Duration::from_secs_f64(if ms.is_finite() { ms.max(0.0) } else { 0.0 } / 1000.0);
        queue.timers.push(Reverse((Instant::now() + wait, id)));
        queue.live.insert(id);
        if !queue.ticking {
            queue.ticking = true;
            let ticker = Arc::clone(&shared);
            if let Err(e) = std::thread::Builder::new().name("acde-j8-timers".into()).spawn(move || ticker.tick()) {
                log::error!("j8: the timer thread did not start: {e}");
            }
        }
        drop(queue);
        shared.changed.notify_all();
        id
    }

    fn clear_timer(id: f64) {
        if id.is_finite() && id >= 0.0 {
            let shared = shared();
            let mut queue = shared.lock();
            queue.live.remove(&(id as u32));
            queue.unref.remove(&(id as u32));
        }
    }

    fn ref_timer(id: f64, refed: bool) {
        if !id.is_finite() || id < 0.0 {
            return;
        }
        let shared = shared();
        let mut queue = shared.lock();
        let id = id as u32;
        if !queue.live.contains(&id) {
            return;
        }
        if refed {
            queue.unref.remove(&id);
        } else {
            queue.unref.insert(id);
        }
        queue.wake();
        drop(queue);
        shared.changed.notify_all();
    }

    fn ran() {
        shared().lock().owed = true;
    }

    fn close() {
        let shared = shared();
        let mut queue = shared.lock();
        queue.closed = true;
        queue.wake();
        drop(queue);
        shared.changed.notify_all();
    }

    fn next<'scope>(a: &mut Scope<'scope, '_>) -> Result<JsValue<'scope>, JsError> {
        delivered();
        let waiting = Waiting::default();
        Glue::spawn(a, async move { Glue::settle(waiting.await) })
    }

    fn run_microtasks<'scope>(a: &mut Scope<'scope, '_>) -> Result<(), JsError> {
        a.run_jobs()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc::{Sender, channel};
    use std::task::Wake;

    use super::*;

    struct Ping(Mutex<Sender<()>>);

    impl Wake for Ping {
        fn wake(self: Arc<Self>) {
            let _ = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).send(());
        }
    }

    #[test]
    fn every_task_ends_before_the_next_one_starts() {
        clear();
        let waker = std::task::Waker::noop();
        let mut page = Context::from_waker(waker);
        let first = TaskNatives::set_timer(0.0);
        let second = TaskNatives::set_timer(0.0);
        let mut next = || Pin::new(&mut Waiting::default()).poll(&mut page);
        assert!(matches!(next(), Poll::Ready(Next::Timer(id)) if id == first), "the first due timer");
        assert!(matches!(next(), Poll::Ready(Next::Idle)), "its task ends before the second timer runs");
        assert!(matches!(next(), Poll::Ready(Next::Timer(id)) if id == second), "then the second due timer");
        assert!(matches!(next(), Poll::Ready(Next::Idle)), "and its task ends too");
        clear();
    }

    #[test]
    fn a_queue_that_ends_when_idle_waits_for_holds_and_refed_timers() {
        clear();
        end_when_idle();
        let waker = std::task::Waker::noop();
        let mut cx = Context::from_waker(waker);
        let mut next = || Pin::new(&mut Waiting::default()).poll(&mut cx);
        let held = hold();
        assert!(next().is_pending(), "a hold keeps the queue open");
        let timer = TaskNatives::set_timer(60_000.0);
        drop(held);
        assert!(next().is_pending(), "so does a refed timer");
        TaskNatives::ref_timer(f64::from(timer), false);
        assert!(matches!(next(), Poll::Ready(Next::Closed)), "an unrefed timer does not");
        clear();
    }

    #[test]
    fn the_first_exit_code_is_kept() {
        clear();
        exit(3);
        exit(5);
        assert_eq!(exit_code(), Some(3));
        clear();
    }

    #[test]
    fn owing_after_the_page_cleared_leaves_no_queue_behind() {
        clear();
        owe();
        assert!(SHARED.with(|s| s.borrow().is_none()));
    }

    #[test]
    fn a_timer_that_falls_due_between_two_clock_reads_still_wakes_the_page() {
        let start = Instant::now() + Duration::from_secs(1);
        let due = start + Duration::from_nanos(1);
        let shared = Arc::new(Shared::default());
        let (tx, rx) = channel();
        {
            let mut queue = shared.lock();
            queue.waker = Some(Waker::from(Arc::new(Ping(Mutex::new(tx)))));
            queue.timers.push(Reverse((due, 1)));
            queue.live.insert(1);
        }
        let reads = AtomicU32::new(0);
        let clock = move || start + Duration::from_nanos(u64::from(reads.fetch_add(1, Ordering::SeqCst)));
        let ticker = Arc::clone(&shared);
        let thread = std::thread::spawn(move || ticker.tick_with(clock));
        let woke = rx.recv_timeout(Duration::from_secs(1)).is_ok();
        shared.lock().closed = true;
        shared.changed.notify_all();
        thread.join().expect("the ticker ends");
        assert!(woke, "the timer fell due between two reads of the clock and the page was never woken");
    }
}
