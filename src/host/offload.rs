type Job = Box<dyn FnOnce() + Send>;

impl crate::host::binding::Executor for Pool {
    fn submit(&self, job: Job) -> bool {
        self.tx.lock().map_err(|_| ()).and_then(|tx| tx.send(job).map_err(|_| ())).is_ok()
    }
}

impl crate::host::binding::Executor for Queue {
    fn submit(&self, job: Job) -> bool {
        self.tx.send(job).is_ok()
    }
}

pub struct Pool {
    tx: std::sync::Mutex<std::sync::mpsc::Sender<Job>>,
}

impl Pool {
    pub fn new(thread: &str, size: usize) -> Pool {
        let (tx, rx) = std::sync::mpsc::channel::<Job>();
        let rx = std::sync::Arc::new(std::sync::Mutex::new(rx));
        for n in 0..size {
            let rx = rx.clone();
            let spawned = std::thread::Builder::new().name(format!("{thread}-{n}")).spawn(move || {
                loop {
                    let job = match rx.lock() {
                        Ok(rx) => rx.recv(),
                        Err(_) => return,
                    };
                    match job {
                        Ok(job) => job(),
                        Err(_) => return,
                    }
                }
            });
            if let Err(e) = spawned {
                log::error!("{thread}: {e}");
            }
        }
        Pool { tx: std::sync::Mutex::new(tx) }
    }
}

pub struct Queue {
    tx: std::sync::mpsc::Sender<Job>,
}

impl Queue {
    pub fn new(thread: &str) -> std::io::Result<Queue> {
        let (tx, rx) = std::sync::mpsc::channel::<Job>();
        std::thread::Builder::new().name(thread.into()).spawn(move || {
            for job in rx {
                job();
            }
        })?;
        Ok(Queue { tx })
    }
}

type LaneId = u64;

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub jobs: usize,
    pub lane_bytes: usize,
    pub group_bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Full {
    Jobs,
    LaneBytes,
    GroupBytes,
    Closed,
}

struct Ticket {
    lanes: std::sync::Arc<Lanes>,
    id: LaneId,
    group: std::sync::Arc<str>,
    bytes: usize,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.lanes.lock().release(self.id, &self.group, self.bytes);
    }
}

struct Queued {
    job: Job,
    ticket: Ticket,
}

struct Line {
    group: std::sync::Arc<str>,
    queue: std::collections::VecDeque<Queued>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    jobs: usize,
    bytes: usize,
}

struct Group {
    name: std::sync::Arc<str>,
    running: usize,
    lines: std::collections::VecDeque<LaneId>,
    bytes: usize,
}

impl Group {
    fn take(&mut self, lines: &mut std::collections::HashMap<LaneId, Line>) -> Option<Queued> {
        for _ in 0..self.lines.len() {
            let id = self.lines.pop_front()?;
            self.lines.push_back(id);
            if let Some(job) = lines.get_mut(&id).and_then(|line| line.queue.pop_front()) {
                return Some(job);
            }
        }
        None
    }

    fn waiting(&self, lines: &std::collections::HashMap<LaneId, Line>) -> bool {
        self.lines.iter().any(|id| lines.get(id).is_some_and(|line| !line.queue.is_empty()))
    }
}

#[derive(Default)]
struct Board {
    next: LaneId,
    lines: std::collections::HashMap<LaneId, Line>,
    groups: std::collections::VecDeque<Group>,
    threads: usize,
    idle: usize,
    woken: usize,
}

impl Board {
    fn group(&mut self, name: &str) -> Option<&mut Group> {
        self.groups.iter_mut().find(|group| *group.name == *name)
    }

    fn runnable(&self, width: usize) -> bool {
        self.groups.iter().any(|group| group.running < width && group.waiting(&self.lines))
    }

    fn pick(&mut self, width: usize) -> Option<(std::sync::Arc<str>, Queued)> {
        for _ in 0..self.groups.len() {
            let mut group = self.groups.pop_front()?;
            let job = if group.running < width { group.take(&mut self.lines) } else { None };
            if job.is_some() {
                group.running += 1;
            }
            let name = group.name.clone();
            self.groups.push_back(group);
            if let Some(job) = job {
                return Some((name, job));
            }
        }
        None
    }

    fn finished(&mut self, name: &str) {
        if let Some(group) = self.group(name) {
            group.running -= 1;
        }
        self.forget_empty();
    }

    fn forget_empty(&mut self) {
        self.groups.retain(|group| group.running > 0 || !group.lines.is_empty() || group.bytes > 0);
    }

    fn reserve(&mut self, id: LaneId, bytes: usize, limits: &Limits) -> Result<std::sync::Arc<str>, Full> {
        let line = self.lines.get(&id).ok_or(Full::Closed)?;
        let name = line.group.clone();
        if line.jobs >= limits.jobs {
            return Err(Full::Jobs);
        }
        if line.bytes.saturating_add(bytes) > limits.lane_bytes {
            return Err(Full::LaneBytes);
        }
        let group = self.group(&name).ok_or(Full::Closed)?;
        if group.bytes.saturating_add(bytes) > limits.group_bytes {
            return Err(Full::GroupBytes);
        }
        group.bytes += bytes;
        let line = self.lines.get_mut(&id).ok_or(Full::Closed)?;
        line.jobs += 1;
        line.bytes += bytes;
        Ok(name)
    }

    fn release(&mut self, id: LaneId, name: &str, bytes: usize) {
        if let Some(line) = self.lines.get_mut(&id) {
            line.jobs -= 1;
            line.bytes -= bytes;
        }
        if let Some(group) = self.group(name) {
            group.bytes -= bytes;
        }
        self.forget_empty();
    }
}

pub struct Lanes {
    thread: &'static str,
    threads: usize,
    width: usize,
    limits: Limits,
    linger: std::time::Duration,
    board: std::sync::Mutex<Board>,
    wake: std::sync::Condvar,
}

impl Lanes {
    pub fn new(thread: &'static str, threads: usize, width: usize, limits: Limits, linger: std::time::Duration) -> Lanes {
        let (threads, width) = (threads.max(1), width.max(1));
        Lanes { thread, threads, width, limits, linger, board: std::sync::Mutex::default(), wake: std::sync::Condvar::new() }
    }

    pub fn open(self: &std::sync::Arc<Self>, group: std::sync::Arc<str>, ended: Option<Ended>) -> Lane {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut board = self.lock();
        let id = board.next;
        board.next += 1;
        board.lines.insert(id, Line { group: group.clone(), queue: Default::default(), stop: stop.clone(), jobs: 0, bytes: 0 });
        match board.group(&group) {
            Some(known) => known.lines.push_back(id),
            None => board.groups.push_back(Group { name: group, running: 0, lines: [id].into(), bytes: 0 }),
        }
        Lane { lanes: self.clone(), id, stop: Stop { closed: stop, ended } }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Board> {
        self.board.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn submit(self: &std::sync::Arc<Self>, id: LaneId, queued: Queued) -> bool {
        let mut board = self.lock();
        let Some(line) = board.lines.get_mut(&id) else {
            drop(board);
            drop(queued);
            return false;
        };
        line.queue.push_back(queued);
        if board.idle > board.woken {
            board.woken += 1;
            self.wake.notify_one();
            return true;
        }
        if board.threads >= self.threads || !board.runnable(self.width) {
            return true;
        }
        board.threads += 1;
        drop(board);
        let lanes = self.clone();
        let spawned = std::thread::Builder::new().name(self.thread.into()).spawn(move || lanes.serve());
        let Err(e) = spawned else { return true };
        log::error!("{}: {e}", self.thread);
        let mut board = self.lock();
        board.threads -= 1;
        if board.threads > 0 {
            return true;
        }
        let unrun = board.lines.get_mut(&id).and_then(|line| line.queue.pop_back());
        drop(board);
        drop(unrun);
        false
    }

    fn close(&self, id: LaneId) {
        let mut board = self.lock();
        let Some(line) = board.lines.remove(&id) else { return };
        line.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(group) = board.group(&line.group) {
            group.lines.retain(|known| *known != id);
        }
        board.forget_empty();
        drop(board);
        drop(line);
    }

    fn serve(&self) {
        let mut board = self.lock();
        loop {
            if let Some((group, Queued { job, ticket })) = board.pick(self.width) {
                drop(board);
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_err() {
                    log::error!("{}: a job panicked", self.thread);
                }
                drop(ticket);
                board = self.lock();
                board.finished(&group);
                continue;
            }
            board.idle += 1;
            let (woken, waited) = self.wake.wait_timeout(board, self.linger).unwrap_or_else(std::sync::PoisonError::into_inner);
            board = woken;
            board.idle -= 1;
            board.woken = board.woken.saturating_sub(1);
            if waited.timed_out() && !board.runnable(self.width) {
                board.threads -= 1;
                return;
            }
        }
    }
}

pub type Ended = std::sync::Arc<dyn Fn() -> bool + Send + Sync>;

#[derive(Clone)]
pub struct Stop {
    closed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ended: Option<Ended>,
}

impl Stop {
    #[cfg(test)]
    pub fn never() -> Stop {
        Stop { closed: std::sync::Arc::default(), ended: None }
    }

    #[cfg(test)]
    pub fn stopped_already() -> Stop {
        Stop { closed: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)), ended: None }
    }

    pub fn stopped(&self) -> bool {
        self.closed.load(std::sync::atomic::Ordering::Relaxed) || self.ended.as_ref().is_some_and(|ended| ended())
    }
}

pub struct Lane {
    lanes: std::sync::Arc<Lanes>,
    id: LaneId,
    stop: Stop,
}

impl Lane {
    pub fn reserve(&self, bytes: usize) -> Result<std::sync::Arc<dyn crate::host::binding::Executor>, Full> {
        let group = self.lanes.lock().reserve(self.id, bytes, &self.lanes.limits)?;
        let ticket = Ticket { lanes: self.lanes.clone(), id: self.id, group, bytes };
        Ok(std::sync::Arc::new(Reserved { id: self.id, ticket: std::sync::Mutex::new(Some(ticket)) }))
    }

    pub fn stop(&self) -> Stop {
        self.stop.clone()
    }
}

impl Drop for Lane {
    fn drop(&mut self) {
        self.lanes.close(self.id);
    }
}

struct Reserved {
    id: LaneId,
    ticket: std::sync::Mutex<Option<Ticket>>,
}

impl crate::host::binding::Executor for Reserved {
    fn submit(&self, job: Job) -> bool {
        let ticket = self.ticket.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
        let Some(ticket) = ticket else { return false };
        let lanes = ticket.lanes.clone();
        lanes.submit(self.id, Queued { job, ticket })
    }
}

#[cfg(test)]
impl Lanes {
    fn census(&self) -> [usize; 4] {
        let board = self.lock();
        [board.lines.len(), board.groups.len(), board.threads, board.lines.values().map(|line| line.queue.len()).sum()]
    }

    fn held(&self) -> [usize; 2] {
        let board = self.lock();
        [board.lines.values().map(|line| line.jobs).sum(), board.groups.iter().map(|group| group.bytes).sum()]
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex, mpsc};
    use std::time::{Duration, Instant};

    use super::{Full, Lanes, Limits, Stop};

    fn lanes(threads: usize) -> Arc<Lanes> {
        let limits = Limits { jobs: 64, lane_bytes: 1000, group_bytes: 1500 };
        Arc::new(Lanes::new("acde-lanes-test", threads, 2, limits, Duration::from_millis(50)))
    }

    fn settles(lanes: &Lanes, wanted: [usize; 4]) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while lanes.census() != wanted && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        lanes.census() == wanted
    }

    #[derive(Default)]
    struct Count {
        now: AtomicUsize,
        most: AtomicUsize,
        started: AtomicUsize,
    }

    impl Count {
        fn enter(&self) {
            self.started.fetch_add(1, Ordering::SeqCst);
            self.most.fetch_max(self.now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
        }

        fn leave(&self) {
            self.now.fetch_sub(1, Ordering::SeqCst);
        }
    }

    fn until_stopped(stop: Stop, count: Arc<Count>) -> super::Job {
        Box::new(move || {
            count.enter();
            while !stop.stopped() {
                std::thread::sleep(Duration::from_millis(1));
            }
            count.leave();
        })
    }

    #[derive(Default)]
    struct Gate(Mutex<bool>, Condvar);

    impl Gate {
        fn wait(&self) {
            let mut open = self.0.lock().unwrap();
            while !*open {
                open = self.1.wait(open).unwrap();
            }
        }

        fn open(&self) {
            *self.0.lock().unwrap() = true;
            self.1.notify_all();
        }
    }

    #[test]
    fn an_app_runs_at_most_its_width_all_apps_at_most_the_thread_cap_and_idle_threads_leave() {
        let lanes = lanes(3);
        let (a, b) = (lanes.open("app-a".into(), None), lanes.open("app-b".into(), None));
        let (all, of_a) = (Arc::new(Count::default()), Arc::new(Count::default()));
        let (tx, rx) = mpsc::channel();
        for n in 0..12 {
            let (all, of_a, tx) = (all.clone(), of_a.clone(), tx.clone());
            let mine = n % 2 == 0;
            let job = Box::new(move || {
                all.enter();
                if mine {
                    of_a.enter();
                }
                std::thread::sleep(Duration::from_millis(20));
                if mine {
                    of_a.leave();
                }
                all.leave();
                _ = tx.send(());
            });
            assert!(if mine { a.reserve(0).unwrap().submit(job) } else { b.reserve(0).unwrap().submit(job) });
        }
        for _ in 0..12 {
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        assert_eq!(all.most.load(Ordering::SeqCst), 3);
        assert_eq!(of_a.most.load(Ordering::SeqCst), 2);
        assert!(settles(&lanes, [2, 2, 0, 0]), "{:?}", lanes.census());
        drop((a, b));
        assert_eq!(lanes.census(), [0, 0, 0, 0]);
    }

    #[test]
    fn closing_a_lane_drops_its_queue_stops_its_running_jobs_and_leaves_nothing_behind() {
        let lanes = lanes(4);
        let lane = lanes.open("app-a".into(), None);
        let count = Arc::new(Count::default());
        for _ in 0..10 {
            assert!(lane.reserve(0).unwrap().submit(until_stopped(lane.stop(), count.clone())));
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while count.started.load(Ordering::SeqCst) < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        let executor = lane.reserve(0).unwrap();
        drop(lane);
        assert!(!executor.submit(Box::new(|| ())), "a closed lane took a job");
        assert!(settles(&lanes, [0, 0, 0, 0]), "{:?}", lanes.census());
        assert_eq!(count.started.load(Ordering::SeqCst), 2, "queued jobs of a closed lane ran");
        assert_eq!(count.now.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn realms_that_come_and_go_stay_under_the_thread_cap_and_hold_no_one_up() {
        let lanes = lanes(4);
        let count = Arc::new(Count::default());
        let mut most_threads = 0;
        for realm in 0..50 {
            let lane = lanes.open(format!("app-{realm}").into(), None);
            for _ in 0..5 {
                assert!(lane.reserve(0).unwrap().submit(until_stopped(lane.stop(), count.clone())));
            }
            most_threads = most_threads.max(lanes.census()[2]);
            drop(lane);
        }
        let fresh = lanes.open("app-fresh".into(), None);
        let (tx, rx) = mpsc::channel();
        assert!(fresh.reserve(0).unwrap().submit(Box::new(move || _ = tx.send(()))));
        assert!(rx.recv_timeout(Duration::from_secs(2)).is_ok(), "a new realm's job waited behind closed realms");
        assert!(count.most.load(Ordering::SeqCst) <= 4 && most_threads <= 4, "{} jobs, {most_threads} threads", count.most.load(Ordering::SeqCst));
        drop(fresh);
        assert!(settles(&lanes, [0, 0, 0, 0]), "{:?}", lanes.census());
        assert_eq!(count.now.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn an_app_with_many_lanes_cannot_starve_another_app() {
        let lanes = lanes(4);
        let gate = Arc::new(Gate::default());
        let greedy = Arc::new(Count::default());
        let held: Vec<_> = (0..10).map(|_| lanes.open("app-greedy".into(), None)).collect();
        for lane in &held {
            for _ in 0..3 {
                let (gate, greedy) = (gate.clone(), greedy.clone());
                assert!(lane.reserve(0).unwrap().submit(Box::new(move || {
                    greedy.enter();
                    gate.wait();
                    greedy.leave();
                })));
            }
        }
        let other = lanes.open("app-other".into(), None);
        let (tx, rx) = mpsc::channel();
        assert!(other.reserve(0).unwrap().submit(Box::new(move || _ = tx.send(()))));
        let served = rx.recv_timeout(Duration::from_secs(5)).is_ok();
        gate.open();
        assert!(served, "the other app's job waited for the greedy app's 30 jobs");
        assert_eq!(greedy.most.load(Ordering::SeqCst), 2);
        let deadline = Instant::now() + Duration::from_secs(5);
        while greedy.started.load(Ordering::SeqCst) < 30 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(greedy.started.load(Ordering::SeqCst), 30, "an open lane's jobs were lost");
        drop((held, other));
        assert!(settles(&lanes, [0, 0, 0, 0]), "{:?}", lanes.census());
    }

    #[test]
    fn pending_jobs_and_bytes_are_capped_per_lane_and_per_group_and_given_back() {
        let lanes = lanes(2);
        let refused = |result: Result<Arc<dyn crate::host::binding::Executor>, Full>| result.err();
        let (a1, a2, b, c, d) = (
            lanes.open("app-a".into(), None),
            lanes.open("app-a".into(), None),
            lanes.open("app-b".into(), None),
            lanes.open("app-c".into(), None),
            lanes.open("app-d".into(), None),
        );
        let mut kept = vec![a1.reserve(600).unwrap()];
        assert_eq!(refused(a1.reserve(600)), Some(Full::LaneBytes));
        kept.push(a1.reserve(400).unwrap());
        assert_eq!(refused(a2.reserve(600)), Some(Full::GroupBytes));
        kept.push(a2.reserve(500).unwrap());
        kept.push(b.reserve(1000).unwrap());
        assert_eq!(refused(c.reserve(1001)), Some(Full::LaneBytes), "a lone job past the lane's budget on an empty lane");
        let wide = Arc::new(Lanes::new("acde-lanes-test", 2, 2, Limits { jobs: 64, lane_bytes: 4000, group_bytes: 1500 }, Duration::from_millis(50)));
        assert_eq!(refused(wide.open("app-e".into(), None).reserve(1501)), Some(Full::GroupBytes), "a lone job past the app's budget on an empty app");
        kept.push(c.reserve(1000).unwrap());
        assert_eq!(refused(c.reserve(1)), Some(Full::LaneBytes));
        kept.extend((0..64).map(|_| d.reserve(0).unwrap()));
        assert_eq!(refused(d.reserve(0)), Some(Full::Jobs));
        assert_eq!(lanes.held(), [69, 3500]);
        drop(kept);
        assert_eq!(lanes.held(), [0, 0], "unsubmitted reservations kept their share");
        let gate = Arc::new(Gate::default());
        let (tx, rx) = mpsc::channel();
        for _ in 0..4 {
            let (gate, tx) = (gate.clone(), tx.clone());
            assert!(a1.reserve(250).unwrap().submit(Box::new(move || {
                gate.wait();
                _ = tx.send(());
            })));
        }
        assert_eq!(lanes.held(), [4, 1000]);
        assert_eq!(refused(a2.reserve(501)), Some(Full::GroupBytes));
        gate.open();
        for _ in 0..4 {
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        assert!(settles(&lanes, [5, 4, 0, 0]));
        assert_eq!(lanes.held(), [0, 0], "finished jobs kept their share");
        let gate = Arc::new(Gate::default());
        for _ in 0..4 {
            let gate = gate.clone();
            assert!(a2.reserve(100).unwrap().submit(Box::new(move || gate.wait())));
        }
        let left = b.reserve(300).unwrap();
        drop((a1, a2, c, d));
        gate.open();
        assert!(settles(&lanes, [1, 1, 0, 0]), "{:?}", lanes.census());
        assert_eq!(lanes.held(), [1, 300]);
        drop(b);
        assert_eq!(lanes.held(), [0, 300], "a reservation outlived its lane");
        drop(left);
        assert_eq!(lanes.census(), [0, 0, 0, 0]);
        assert_eq!(lanes.held(), [0, 0]);
    }

    #[test]
    fn a_panicking_job_leaves_its_lane_running() {
        let lanes = lanes(2);
        let lane = lanes.open("app-a".into(), None);
        let (tx, rx) = mpsc::channel();
        for _ in 0..3 {
            assert!(lane.reserve(0).unwrap().submit(Box::new(|| panic!("a lane job panicked on purpose"))));
        }
        assert!(lane.reserve(0).unwrap().submit(Box::new(move || _ = tx.send(()))));
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
        drop(lane);
        assert!(settles(&lanes, [0, 0, 0, 0]), "{:?}", lanes.census());
    }
}
