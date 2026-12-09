use std::cell::RefCell;
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use j8::Glue;
use j8::frame::{AsyncJob, Error as JsError, JsObject, Scope, ScopeGlobal, Settle, Value as JsValue, ValueBrand};

use crate::host::binding::{After, Callback, Delivery, Hold, Post, Slab};

#[derive(Default)]
struct Queue {
    timers: VecDeque<u32>,
    calls: VecDeque<(u32, Delivery)>,
    owed: bool,
    rejected: bool,
    waker: Option<Waker>,
    closed: bool,
    exit: Option<i32>,
}

impl Queue {
    fn wake(&mut self) {
        if let Some(waker) = self.waker.take() {
            waker.wake();
        }
    }
}

struct Shared {
    queue: Mutex<Queue>,
    busy: AtomicU64,
    closing: async_channel::Sender<()>,
    closed: async_channel::Receiver<()>,
}

impl Default for Shared {
    fn default() -> Self {
        let (closing, closed) = async_channel::bounded(1);
        Self { queue: Mutex::default(), busy: AtomicU64::default(), closing, closed }
    }
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn close(&self, exit: Option<i32>) {
        let mut queue = self.lock();
        if let Some(code) = exit {
            queue.exit.get_or_insert(code);
        }
        queue.closed = true;
        queue.wake();
        drop(queue);
        self.closing.close();
    }
}

thread_local! {
    static SHARED: RefCell<Option<Arc<Shared>>> = const { RefCell::new(None) };
    static FUNCTIONS: RefCell<Slab<ScopeGlobal<'static, ValueBrand>>> = RefCell::default();
    static AFTER: RefCell<Vec<After>> = RefCell::default();
    static REJECTED: RefCell<Vec<[ScopeGlobal<'static, ValueBrand>; 2]>> = RefCell::default();
}

fn shared() -> Arc<Shared> {
    SHARED.with(|s| s.borrow_mut().get_or_insert_with(Arc::default).clone())
}

pub(crate) fn clear() {
    if let Some(shared) = SHARED.with(|s| s.borrow_mut().take()) {
        shared.close(None);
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

pub(crate) fn hold(a: &mut Scope<'_, '_>) -> Hold {
    let (release, released) = futures_channel::oneshot::channel::<()>();
    let closed = shared().closed.clone();
    let held = futures_lite::future::or(async move { _ = released.await }, async move { _ = closed.recv().await });
    if Glue::spawn(a, async move {
        held.await;
        Glue::settle(())
    })
    .is_err()
    {
        _ = a.take_exception();
    }
    Hold::new(move || drop(release))
}

fn spawn<'s>(a: &mut Scope<'s, '_>, refed: bool, future: impl Future<Output = Settle> + Send + 'static) -> Result<JsValue<'s>, JsError> {
    if refed {
        return Glue::spawn(a, future);
    }
    let promise = a.new_promise();
    let (resolve, reject) = a.promise_resolvers(promise);
    let job = AsyncJob::new(a.global(resolve.into()), a.global(reject.into()), Box::pin(future)).unref();
    match a.spawn(job) {
        Ok(()) => Ok(promise.into()),
        Err(_) => Err(a.throw(j8::frame::ErrorKind::Type, "tasks: no event loop")),
    }
}

pub(super) fn exit(code: i32) {
    shared().close(Some(code));
}

pub(crate) fn exit_code() -> Option<i32> {
    SHARED.with(|s| s.borrow().as_ref().and_then(|shared| shared.lock().exit))
}

pub(crate) fn closer() -> impl Fn() + Send + 'static {
    let shared = shared();
    move || shared.close(None)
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
        if let Some(id) = queue.timers.pop_front() {
            queue.owed = true;
            return Poll::Ready(Next::Timer(id));
        }
        if let Some((token, args)) = queue.calls.pop_front() {
            queue.owed = true;
            return Poll::Ready(Next::Call(token, args));
        }
        queue.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

pub(crate) struct TaskNatives;

#[j8::object("tasks")]
impl TaskNatives {
    fn after<'scope>(a: &mut Scope<'scope, '_>, ms: f64, refed: bool) -> Result<JsValue<'scope>, JsError> {
        let wait = Duration::from_secs_f64(if ms.is_finite() { ms.max(0.0) } else { 0.0 } / 1000.0);
        let (promise, id) = a.after(wait, refed)?;
        Ok(a.array(vec![promise.into(), JsValue::Number(id as f64)]).into())
    }

    fn cancel(a: &mut Scope<'_, '_>, id: f64) {
        if id.is_finite() && id >= 0.0 {
            a.cancel_after(id as u64);
        }
    }

    fn fired(id: f64) {
        if id.is_finite() && id >= 0.0 {
            let shared = shared();
            let mut queue = shared.lock();
            queue.timers.push_back(id as u32);
            queue.wake();
        }
    }

    fn ran() {
        shared().lock().owed = true;
    }

    fn close() {
        shared().close(None);
    }

    fn end(a: &mut Scope<'_, '_>) {
        a.stop.request();
        exit(0);
    }

    fn next<'scope>(a: &mut Scope<'scope, '_>, refed: bool) -> Result<JsValue<'scope>, JsError> {
        delivered();
        let waiting = Waiting::default();
        spawn(a, refed, async move { Glue::settle(waiting.await) })
    }

    fn run_microtasks<'scope>(a: &mut Scope<'scope, '_>) -> Result<(), JsError> {
        a.run_jobs()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(shared: &Shared) {
        assert!(enqueue(shared, u32::MAX, Delivery { make: Box::new(|| None), after: None }));
    }

    #[test]
    fn every_task_ends_before_the_next_one_starts() {
        clear();
        TaskNatives::fired(7.0);
        TaskNatives::fired(8.0);
        call(&shared());
        let waker = std::task::Waker::noop();
        let mut page = Context::from_waker(waker);
        let mut next = || Pin::new(&mut Waiting::default()).poll(&mut page);
        assert!(matches!(next(), Poll::Ready(Next::Timer(7))), "the first fired timer");
        assert!(matches!(next(), Poll::Ready(Next::Idle)), "its task ends before the second timer runs");
        assert!(matches!(next(), Poll::Ready(Next::Timer(8))), "then the second fired timer");
        assert!(matches!(next(), Poll::Ready(Next::Idle)), "and its task ends too");
        assert!(matches!(next(), Poll::Ready(Next::Call(..))), "then the call");
        assert!(matches!(next(), Poll::Ready(Next::Idle)), "which ends too");
        assert!(next().is_pending(), "then the page waits");
        clear();
    }

    #[test]
    fn closing_ends_the_wait_for_holds() {
        clear();
        let closed = shared().closed.clone();
        assert!(closed.try_recv().is_err() && !closed.is_closed(), "open while the page runs");
        shared().close(None);
        assert!(closed.is_closed(), "a hold waits on this, so closing the page releases every hold");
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
}
