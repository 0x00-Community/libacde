use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

pub(crate) fn stopping() -> Option<Arc<std::sync::atomic::AtomicBool>> {
    None
}

pub(crate) const FRAME_HEAP: usize = 24 << 20;
pub(crate) const WORKER_HEAP: usize = 16 << 20;
const SMALLEST_HEAP: usize = 8 << 20;
const ROOM_STEP: usize = 4 << 20;
const RECLAIM_WAIT: Duration = Duration::from_secs(1);

pub(crate) fn ran_out_of(reason: &str) -> String {
    format!("the worker ran out of {reason}")
}

pub(crate) type Answer = Box<dyn FnOnce() + Send>;
pub(crate) type Ask = Arc<dyn Fn(Answer) + Send + Sync>;
pub(crate) type Stopping = Arc<dyn Fn() -> bool + Send + Sync>;
pub(crate) type Wake = Arc<dyn Fn() + Send + Sync>;
pub(crate) type WaitFor = Arc<dyn Fn(Wake, &mut dyn FnMut()) + Send + Sync>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Member {
    id: u64,
    ask: Ask,
    asked: bool,
    waiting: bool,
    stuck: bool,
    ending: bool,
}

#[derive(Default)]
struct Realms {
    next: u64,
    members: Vec<Member>,
    round: u64,
    unanswered: usize,
    ended: u64,
}

impl Realms {
    fn member(&mut self, id: u64) -> Option<&mut Member> {
        self.members.iter_mut().find(|m| m.id == id)
    }

    fn release(&mut self, id: u64) {
        if let Some(member) = self.member(id)
            && std::mem::take(&mut member.asked)
        {
            self.unanswered -= 1;
        }
    }

    fn abandon(&mut self) {
        self.round += 1;
        self.unanswered = 0;
        for member in &mut self.members {
            member.stuck |= std::mem::take(&mut member.asked) || member.ending;
        }
    }

    fn ask_round(&mut self, pool: &Arc<Pool>, mine: Option<u64>) -> Vec<(Ask, Answered)> {
        self.round += 1;
        let round = self.round;
        let mut asks = Vec::new();
        for member in self.members.iter_mut().filter(|m| Some(m.id) != mine && !m.waiting && !m.stuck && !m.ending) {
            member.asked = true;
            asks.push((member.ask.clone(), Answered { pool: Arc::downgrade(pool), id: member.id, round }));
        }
        self.unanswered = asks.len();
        asks
    }

    fn outstanding(&self, mine: Option<u64>) -> bool {
        self.unanswered > 0 || self.members.iter().any(|m| m.ending && !m.stuck && Some(m.id) != mine)
    }

    fn newest_waiting(&self) -> Option<u64> {
        self.members.iter().filter(|m| m.waiting).map(|m| m.id).max()
    }
}

pub(crate) struct Pool {
    total: usize,
    left: AtomicUsize,
    realms: Mutex<Realms>,
    back: Condvar,
}

struct Answered {
    pool: Weak<Pool>,
    id: u64,
    round: u64,
}

impl Drop for Answered {
    fn drop(&mut self) {
        let Some(pool) = self.pool.upgrade() else { return };
        let mut realms = lock(&pool.realms);
        if realms.round == self.round {
            realms.release(self.id);
        }
        if let Some(member) = realms.member(self.id) {
            member.stuck = false;
        }
        drop(realms);
        pool.back.notify_all();
    }
}

impl Pool {
    fn new(bytes: usize) -> Arc<Pool> {
        Arc::new(Pool { total: bytes, left: AtomicUsize::new(bytes), realms: Mutex::default(), back: Condvar::new() })
    }

    pub(crate) fn left(&self) -> usize {
        self.left.load(Ordering::Acquire)
    }

    fn take(&self, want: usize, least: usize) -> Option<usize> {
        let mut got = 0;
        self.left
            .try_update(Ordering::AcqRel, Ordering::Acquire, |left| {
                got = want.min(left);
                (got >= least).then(|| left - got)
            })
            .ok()?;
        Some(got)
    }

    fn give(&self, bytes: usize) {
        if bytes == 0 {
            return;
        }
        self.left.fetch_add(bytes, Ordering::AcqRel);
        drop(lock(&self.realms));
        self.back.notify_all();
    }

    fn wake(&self) {
        drop(lock(&self.realms));
        self.back.notify_all();
    }

    fn join(&self, ask: Ask) -> u64 {
        let mut realms = lock(&self.realms);
        let id = realms.next;
        realms.next += 1;
        realms.members.push(Member { id, ask, asked: false, waiting: false, stuck: false, ending: false });
        id
    }

    fn leave(&self, id: u64, given: usize) {
        let mut realms = lock(&self.realms);
        realms.release(id);
        if realms.member(id).is_some_and(|m| m.ending) {
            realms.ended += 1;
        }
        realms.members.retain(|m| m.id != id);
        self.left.fetch_add(given, Ordering::AcqRel);
        drop(realms);
        self.back.notify_all();
    }

    fn take_or_reclaim(self: &Arc<Self>, me: Option<&Joined>, want: usize, least: usize, fatal: bool) -> Option<usize> {
        if let Some(got) = self.take(want, least) {
            return Some(got);
        }
        if least > self.total {
            return None;
        }
        let mine = me.map(|m| m.id);
        let mut got = None;
        let mut wait = || {
            let mut realms = lock(&self.realms);
            if let Some(id) = mine {
                realms.release(id);
                if let Some(member) = realms.member(id) {
                    member.waiting = true;
                }
                self.back.notify_all();
            }
            let mut asked = false;
            let mut ended = realms.ended;
            let mut deadline = Instant::now() + RECLAIM_WAIT;
            loop {
                got = self.take(want, least);
                if got.is_some() || me.is_some_and(|me| (me.stopping)()) {
                    break;
                }
                if !asked && realms.unanswered == 0 {
                    asked = true;
                    let asks = realms.ask_round(self, mine);
                    if !asks.is_empty() {
                        drop(realms);
                        for (ask, answered) in asks {
                            ask(Box::new(move || drop(answered)));
                        }
                        realms = lock(&self.realms);
                        continue;
                    }
                }
                asked = true;
                if !realms.outstanding(mine) && (mine.is_none() || realms.newest_waiting() == mine) {
                    if fatal && let Some(member) = mine.and_then(|id| realms.member(id)) {
                        member.ending = true;
                    }
                    break;
                }
                if realms.ended != ended {
                    ended = realms.ended;
                    deadline = Instant::now() + RECLAIM_WAIT;
                }
                let now = Instant::now();
                if now >= deadline {
                    realms.abandon();
                    break;
                }
                realms = self.back.wait_timeout(realms, deadline - now).unwrap_or_else(PoisonError::into_inner).0;
            }
            if let Some(member) = mine.and_then(|id| realms.member(id)) {
                member.waiting = false;
            }
        };
        match me {
            Some(me) => {
                let pool = Arc::downgrade(self);
                (me.wait_for)(
                    Arc::new(move || {
                        if let Some(pool) = pool.upgrade() {
                            pool.wake()
                        }
                    }),
                    &mut wait,
                );
            }
            None => wait(),
        }
        self.back.notify_all();
        got
    }
}

struct Joined {
    id: u64,
    stopping: Stopping,
    wait_for: WaitFor,
}

pub(crate) struct HeapShare {
    budget: Arc<Pool>,
    granted: AtomicUsize,
    taken: AtomicUsize,
    most: usize,
    joined: OnceLock<Joined>,
}

impl HeapShare {
    pub(crate) fn budget(mb: usize) -> Arc<Pool> {
        Pool::new(mb << 20)
    }

    pub(crate) fn seated(budget: &Arc<Pool>, floor: usize, mb: Option<usize>) -> HeapShare {
        let most = mb.map_or(usize::MAX, |mb| mb.saturating_mul(1 << 20));
        HeapShare { budget: budget.clone(), granted: AtomicUsize::new(floor.min(most)), taken: AtomicUsize::new(0), most, joined: OnceLock::new() }
    }

    pub(crate) fn join(&self, ask: Ask, stopping: Stopping, wait_for: WaitFor) {
        let id = self.budget.join(ask);
        if let Err(joined) = self.joined.set(Joined { id, stopping, wait_for }) {
            self.budget.leave(joined.id, 0);
        }
    }

    pub(crate) fn bytes(&self) -> usize {
        self.granted.load(Ordering::Acquire)
    }

    pub(crate) fn short_of(&self, current: usize) -> String {
        if current >= self.most {
            return format!("its {} MB heap", self.most >> 20);
        }
        format!("the app's shared heap ({} MB heap, {} of {} MB shared left)", current >> 20, self.budget.left() >> 20, self.budget.total >> 20)
    }

    pub(crate) fn grow(&self, current: usize) -> Option<usize> {
        let room = self.most.checked_sub(current).filter(|room| *room > 0)?;
        let want = (current / 2).max(SMALLEST_HEAP).min(room);
        let more = self.budget.take_or_reclaim(self.joined.get(), want, SMALLEST_HEAP.min(current / 4).max(1).min(want), true)?;
        self.taken.fetch_add(more, Ordering::AcqRel);
        self.granted.fetch_add(more, Ordering::AcqRel);
        Some(current + more)
    }

    pub(crate) fn room(&self, held: usize, want: usize) -> usize {
        if want <= held {
            let back = (held - want).min(self.taken.load(Ordering::Acquire));
            self.taken.fetch_sub(back, Ordering::AcqRel);
            self.budget.give(back);
            return held - back;
        }
        let more = want - held;
        match self.budget.take_or_reclaim(self.joined.get(), more.next_multiple_of(ROOM_STEP), more, false) {
            Some(got) => {
                self.taken.fetch_add(got, Ordering::AcqRel);
                held + got
            }
            None => held,
        }
    }
}

impl Drop for HeapShare {
    fn drop(&mut self) {
        let taken = self.taken.load(Ordering::Acquire);
        match self.joined.get() {
            Some(joined) => self.budget.leave(joined.id, taken),
            None => self.budget.give(taken),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seat_brings_its_first_heap_and_only_growth_comes_from_the_budget() {
        let budget = HeapShare::budget(25);
        let a = HeapShare::seated(&budget, WORKER_HEAP, None);
        let b = HeapShare::seated(&budget, FRAME_HEAP, Some(20));
        assert_eq!(a.bytes(), 16 << 20);
        assert_eq!(b.bytes(), 20 << 20, "never more than the realm's own ceiling");
        assert_eq!(budget.left(), 25 << 20, "starting takes nothing from the budget");
        assert_eq!(a.grow(16 << 20), Some(24 << 20));
        assert_eq!(budget.left(), 17 << 20);
        drop(a);
        assert_eq!(budget.left(), 25 << 20, "what a realm grew by comes back when it ends");
    }

    #[test]
    fn buffer_room_comes_from_the_budget_and_goes_back_to_it() {
        let budget = HeapShare::budget(64);
        let share = HeapShare::seated(&budget, WORKER_HEAP, Some(16));
        assert_eq!(share.room(0, 1), 4 << 20, "room is taken in steps of 4 MB");
        assert_eq!(share.room(4 << 20, 50 << 20), 52 << 20);
        assert_eq!(budget.left(), 12 << 20);
        assert_eq!(share.room(52 << 20, 70 << 20), 52 << 20, "no more room than the budget holds");
        assert_eq!(share.bytes(), 16 << 20, "room is not the realm's own heap");
        assert_eq!(share.room(52 << 20, 10 << 20), 10 << 20);
        assert_eq!(budget.left(), 54 << 20, "room given back is the budget's again");
        drop(share);
        assert_eq!(budget.left(), 64 << 20, "what is held when the realm ends goes back");
    }

    #[test]
    fn a_growing_worker_takes_more_until_the_budget_is_gone() {
        let budget = HeapShare::budget(20);
        let share = HeapShare::seated(&budget, WORKER_HEAP, None);
        assert_eq!(share.grow(16 << 20), Some(24 << 20), "half of the heap, at least 8 MB");
        assert_eq!(share.grow(24 << 20), Some(36 << 20));
        assert_eq!(share.grow(36 << 20), None, "nothing is left");
        assert_eq!(share.bytes(), 36 << 20);
        drop(share);
        assert_eq!(budget.left(), 20 << 20);
    }

    fn never_stopping() -> Stopping {
        Arc::new(|| false)
    }

    fn plain_wait() -> WaitFor {
        Arc::new(|_wake, wait: &mut dyn FnMut()| wait())
    }

    fn joined(budget: &Arc<Pool>, ask: Ask) -> Arc<HeapShare> {
        let share = Arc::new(HeapShare::seated(budget, WORKER_HEAP, None));
        share.join(ask, never_stopping(), plain_wait());
        share
    }

    fn holder(budget: &Arc<Pool>, asked: Arc<AtomicUsize>) -> Arc<HeapShare> {
        let held: Arc<OnceLock<Weak<HeapShare>>> = Arc::default();
        let from = held.clone();
        let share = joined(
            budget,
            Arc::new(move |answer: Answer| {
                asked.fetch_add(1, Ordering::SeqCst);
                let from = from.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(50));
                    if let Some(share) = from.get().and_then(Weak::upgrade) {
                        share.room(56 << 20, 0);
                    }
                    answer();
                });
            }),
        );
        _ = held.set(Arc::downgrade(&share));
        share
    }

    #[test]
    fn a_short_pool_asks_the_other_realms_to_collect_and_grants_what_comes_back() {
        let budget = HeapShare::budget(64);
        let asked = Arc::new(AtomicUsize::new(0));
        let idle = holder(&budget, asked.clone());
        assert_eq!(idle.room(0, 56 << 20), 56 << 20);
        let short = joined(&budget, Arc::new(|_answer: Answer| panic!("the asking realm is not asked")));
        let started = Instant::now();
        assert_eq!(short.room(0, 32 << 20), 32 << 20, "the room the idle realm gave back after collecting");
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        assert!(started.elapsed() < RECLAIM_WAIT, "granted once the answer came: {:?}", started.elapsed());
        assert_eq!(short.grow(16 << 20), Some(24 << 20), "growth is granted from the pool as well");
    }

    #[test]
    fn a_realm_at_its_own_ceiling_asks_no_one() {
        let budget = HeapShare::budget(64);
        let asked = Arc::new(AtomicUsize::new(0));
        let idle = holder(&budget, asked.clone());
        assert_eq!(idle.room(0, 56 << 20), 56 << 20);
        let page = HeapShare::seated(&budget, 32 << 20, Some(32));
        page.join(Arc::new(|_answer: Answer| {}), never_stopping(), plain_wait());
        assert_eq!(page.grow(32 << 20), None);
        assert_eq!(asked.load(Ordering::SeqCst), 0, "the page's own ceiling is not the pool's to lift");
        let huge = joined(&budget, Arc::new(|_answer: Answer| {}));
        assert_eq!(huge.room(0, 128 << 20), 0, "more than the whole pool");
        assert_eq!(asked.load(Ordering::SeqCst), 0, "nothing given back could ever make it fit");
    }

    #[test]
    fn a_realm_that_does_not_answer_holds_the_asker_only_a_bounded_time() {
        let budget = HeapShare::budget(64);
        let stuck = joined(&budget, Arc::new(|answer: Answer| std::mem::forget(answer)));
        assert_eq!(stuck.room(0, 60 << 20), 60 << 20);
        let short = joined(&budget, Arc::new(|_answer: Answer| {}));
        let started = Instant::now();
        assert_eq!(short.room(0, 32 << 20), 0);
        let waited = started.elapsed();
        assert!(waited >= RECLAIM_WAIT && waited < RECLAIM_WAIT * 2, "{waited:?}");
    }

    #[test]
    fn two_short_realms_do_not_wait_on_each_other() {
        let budget = HeapShare::budget(64);
        let shares: Vec<Arc<HeapShare>> = (0..2).map(|_| joined(&budget, Arc::new(|answer: Answer| std::mem::forget(answer)))).collect();
        assert_eq!(shares[0].room(0, 32 << 20), 32 << 20);
        assert_eq!(shares[1].room(0, 32 << 20), 32 << 20);
        let started = Instant::now();
        std::thread::scope(|threads| {
            for share in &shares {
                threads.spawn(move || assert_eq!(share.room(32 << 20, 64 << 20), 32 << 20));
            }
        });
        assert!(started.elapsed() < RECLAIM_WAIT * 3 / 2, "a realm that waits itself is not waited for: {:?}", started.elapsed());
    }

    #[test]
    fn stopping_the_asking_realm_ends_its_wait() {
        let budget = HeapShare::budget(64);
        let stuck = joined(&budget, Arc::new(|answer: Answer| std::mem::forget(answer)));
        assert_eq!(stuck.room(0, 60 << 20), 60 << 20);
        let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let wake: Arc<Mutex<Option<Wake>>> = Arc::default();
        let share = HeapShare::seated(&budget, WORKER_HEAP, None);
        let (seen, kept) = (stopped.clone(), wake.clone());
        share.join(
            Arc::new(|_answer: Answer| {}),
            Arc::new(move || seen.load(Ordering::SeqCst)),
            Arc::new(move |w, wait: &mut dyn FnMut()| {
                *lock(&kept) = Some(w);
                wait();
            }),
        );
        let started = Instant::now();
        std::thread::scope(|threads| {
            threads.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                stopped.store(true, Ordering::SeqCst);
                if let Some(wake) = lock(&wake).clone() {
                    wake();
                }
            });
            assert_eq!(share.room(0, 32 << 20), 0);
        });
        assert!(started.elapsed() < RECLAIM_WAIT / 2, "{:?}", started.elapsed());
    }

    fn answering_late(asked: Arc<AtomicUsize>) -> Ask {
        Arc::new(move |answer: Answer| {
            asked.fetch_add(1, Ordering::SeqCst);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                answer();
            });
        })
    }

    fn answering(asked: Arc<AtomicUsize>) -> Ask {
        Arc::new(move |answer: Answer| {
            asked.fetch_add(1, Ordering::SeqCst);
            answer();
        })
    }

    #[test]
    fn realms_short_at_once_end_one_at_a_time_and_the_rest_get_what_comes_back() {
        let budget = HeapShare::budget(64);
        let asked = Arc::new(AtomicUsize::new(0));
        let shares: Vec<Arc<HeapShare>> = (0..3).map(|_| joined(&budget, answering(asked.clone()))).collect();
        for (share, room) in shares.iter().zip([20, 20, 24]) {
            assert_eq!(share.room(0, room << 20), room << 20);
        }
        assert_eq!(budget.left(), 0);
        let started = Instant::now();
        let grown: Vec<Option<usize>> = std::thread::scope(|threads| {
            let runs: Vec<_> = shares
                .into_iter()
                .map(|share| {
                    threads.spawn(move || {
                        let grown = share.grow(16 << 20);
                        if grown.is_none() {
                            std::thread::sleep(Duration::from_millis(100));
                        }
                        drop(share);
                        grown
                    })
                })
                .collect();
            runs.into_iter().map(|run| run.join().expect("a realm")).collect()
        });
        assert_eq!(grown.iter().filter(|g| g.is_none()).count(), 1, "one realm ended and what it gave back when it was gone let the others grow: {grown:?}");
        assert!(grown.iter().flatten().all(|&g| g == 24 << 20), "{grown:?}");
        assert!(asked.load(Ordering::SeqCst) >= 2, "the others were asked to collect first");
        assert!(started.elapsed() < RECLAIM_WAIT, "no one waited out the bound: {:?}", started.elapsed());
        assert_eq!(budget.left(), 64 << 20);
    }

    #[test]
    fn of_realms_short_together_the_newest_ends() {
        let budget = HeapShare::budget(64);
        let asked = Arc::new(AtomicUsize::new(0));
        let shares: Vec<Arc<HeapShare>> = (0..3).map(|_| joined(&budget, answering_late(asked.clone()))).collect();
        for (share, room) in shares.iter().zip([20, 20, 24]) {
            assert_eq!(share.room(0, room << 20), room << 20);
        }
        let grown: Vec<Option<usize>> = std::thread::scope(|threads| {
            let runs: Vec<_> = shares
                .into_iter()
                .map(|share| {
                    threads.spawn(move || {
                        let grown = share.grow(16 << 20);
                        if grown.is_none() {
                            std::thread::sleep(Duration::from_millis(100));
                        }
                        drop(share);
                        grown
                    })
                })
                .collect();
            runs.into_iter().map(|run| run.join().expect("a realm")).collect()
        });
        assert_eq!(grown, [Some(24 << 20), Some(24 << 20), None], "all waited on one round of answers; then the newest ended");
    }

    #[test]
    fn a_refused_buffer_does_not_end_its_realm_so_no_one_waits_for_it() {
        let budget = HeapShare::budget(64);
        let asked = Arc::new(AtomicUsize::new(0));
        let older = joined(&budget, answering_late(asked.clone()));
        let newer = joined(&budget, answering_late(asked));
        assert_eq!(older.room(0, 32 << 20), 32 << 20);
        assert_eq!(newer.room(0, 32 << 20), 32 << 20);
        let started = Instant::now();
        std::thread::scope(|threads| {
            threads.spawn(|| assert_eq!(newer.room(32 << 20, 64 << 20), 32 << 20, "the buffer is refused"));
            threads.spawn(|| assert_eq!(older.grow(16 << 20), None, "nothing will come back, so the older realm ends"));
        });
        assert!(started.elapsed() < RECLAIM_WAIT, "{:?}", started.elapsed());
    }

    #[test]
    fn a_realm_that_missed_a_round_is_not_asked_again_until_it_answers() {
        let budget = HeapShare::budget(64);
        let late: Arc<Mutex<Vec<Answer>>> = Arc::default();
        let kept = late.clone();
        let asked = Arc::new(AtomicUsize::new(0));
        let counted = asked.clone();
        let stuck = joined(
            &budget,
            Arc::new(move |answer: Answer| {
                counted.fetch_add(1, Ordering::SeqCst);
                lock(&kept).push(answer);
            }),
        );
        assert_eq!(stuck.room(0, 60 << 20), 60 << 20);
        let short = joined(&budget, Arc::new(|_answer: Answer| {}));
        let started = Instant::now();
        assert_eq!(short.room(0, 32 << 20), 0);
        assert!(started.elapsed() >= RECLAIM_WAIT, "the first refusal waits for the answer: {:?}", started.elapsed());
        let started = Instant::now();
        assert_eq!(short.room(0, 32 << 20), 0);
        assert!(started.elapsed() < RECLAIM_WAIT / 10, "the next does not wait again: {:?}", started.elapsed());
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        for answer in lock(&late).drain(..) {
            answer();
        }
        let started = Instant::now();
        assert_eq!(short.room(0, 32 << 20), 0);
        assert_eq!(asked.load(Ordering::SeqCst), 2, "once it answered it is asked again");
        assert!(started.elapsed() >= RECLAIM_WAIT);
    }

    #[test]
    fn a_realm_that_does_not_end_after_giving_way_holds_the_others_only_once() {
        let budget = HeapShare::budget(64);
        let ending = joined(&budget, answering(Arc::new(AtomicUsize::new(0))));
        assert_eq!(ending.room(0, 64 << 20), 64 << 20);
        assert_eq!(ending.grow(16 << 20), None, "it gives way, and stays");
        let short = joined(&budget, answering(Arc::new(AtomicUsize::new(0))));
        let started = Instant::now();
        assert_eq!(short.room(0, 32 << 20), 0);
        assert!(started.elapsed() >= RECLAIM_WAIT, "the first refusal waits for it to end: {:?}", started.elapsed());
        let started = Instant::now();
        assert_eq!(short.room(0, 32 << 20), 0);
        assert!(started.elapsed() < RECLAIM_WAIT / 10, "the next does not wait again: {:?}", started.elapsed());
        drop(ending);
        assert_eq!(short.room(0, 32 << 20), 32 << 20, "once it ended its share is there");
    }
}
