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

struct Line {
    group: std::sync::Arc<str>,
    queue: std::collections::VecDeque<Job>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

struct Group {
    name: std::sync::Arc<str>,
    running: usize,
    lines: std::collections::VecDeque<LaneId>,
}

impl Group {
    fn take(&mut self, lines: &mut std::collections::HashMap<LaneId, Line>) -> Option<Job> {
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

    fn pick(&mut self, width: usize) -> Option<(std::sync::Arc<str>, Job)> {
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
        self.groups.retain(|group| group.running > 0 || !group.lines.is_empty());
    }
}

pub struct Lanes {
    thread: &'static str,
    threads: usize,
    width: usize,
    linger: std::time::Duration,
    board: std::sync::Mutex<Board>,
    wake: std::sync::Condvar,
}

impl Lanes {
    pub fn new(thread: &'static str, threads: usize, width: usize, linger: std::time::Duration) -> Lanes {
        Lanes { thread, threads: threads.max(1), width: width.max(1), linger, board: std::sync::Mutex::default(), wake: std::sync::Condvar::new() }
    }

    pub fn open(self: &std::sync::Arc<Self>, group: std::sync::Arc<str>) -> Lane {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut board = self.lock();
        let id = board.next;
        board.next += 1;
        board.lines.insert(id, Line { group: group.clone(), queue: Default::default(), stop: stop.clone() });
        match board.group(&group) {
            Some(known) => known.lines.push_back(id),
            None => board.groups.push_back(Group { name: group, running: 0, lines: [id].into() }),
        }
        Lane { lanes: self.clone(), id, stop: Stop(stop) }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Board> {
        self.board.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn submit(self: &std::sync::Arc<Self>, id: LaneId, job: Job) -> bool {
        let mut board = self.lock();
        let Some(line) = board.lines.get_mut(&id) else { return false };
        line.queue.push_back(job);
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
            if let Some((group, job)) = board.pick(self.width) {
                drop(board);
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_err() {
                    log::error!("{}: a job panicked", self.thread);
                }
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

#[derive(Clone)]
pub struct Stop(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Stop {
    #[cfg(test)]
    pub fn never() -> Stop {
        Stop(std::sync::Arc::default())
    }

    #[cfg(test)]
    pub fn stopped_already() -> Stop {
        Stop(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)))
    }

    pub fn stopped(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}

pub struct Lane {
    lanes: std::sync::Arc<Lanes>,
    id: LaneId,
    stop: Stop,
}

impl Lane {
    pub fn executor(&self) -> std::sync::Arc<dyn crate::host::binding::Executor> {
        std::sync::Arc::new(LaneOf { lanes: self.lanes.clone(), id: self.id })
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

struct LaneOf {
    lanes: std::sync::Arc<Lanes>,
    id: LaneId,
}

impl crate::host::binding::Executor for LaneOf {
    fn submit(&self, job: Job) -> bool {
        self.lanes.submit(self.id, job)
    }
}

#[cfg(test)]
impl Lanes {
    fn census(&self) -> [usize; 4] {
        let board = self.lock();
        [board.lines.len(), board.groups.len(), board.threads, board.lines.values().map(|line| line.queue.len()).sum()]
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex, mpsc};
    use std::time::{Duration, Instant};

    use super::{Lanes, Stop};

    fn lanes(threads: usize) -> Arc<Lanes> {
        Arc::new(Lanes::new("acde-lanes-test", threads, 2, Duration::from_millis(50)))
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
        let (a, b) = (lanes.open("app-a".into()), lanes.open("app-b".into()));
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
            assert!(if mine { a.executor().submit(job) } else { b.executor().submit(job) });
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
        let lane = lanes.open("app-a".into());
        let count = Arc::new(Count::default());
        for _ in 0..10 {
            assert!(lane.executor().submit(until_stopped(lane.stop(), count.clone())));
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while count.started.load(Ordering::SeqCst) < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        let executor = lane.executor();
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
            let lane = lanes.open(format!("app-{realm}").into());
            for _ in 0..5 {
                assert!(lane.executor().submit(until_stopped(lane.stop(), count.clone())));
            }
            most_threads = most_threads.max(lanes.census()[2]);
            drop(lane);
        }
        let fresh = lanes.open("app-fresh".into());
        let (tx, rx) = mpsc::channel();
        assert!(fresh.executor().submit(Box::new(move || _ = tx.send(()))));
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
        let held: Vec<_> = (0..10).map(|_| lanes.open("app-greedy".into())).collect();
        for lane in &held {
            for _ in 0..3 {
                let (gate, greedy) = (gate.clone(), greedy.clone());
                assert!(lane.executor().submit(Box::new(move || {
                    greedy.enter();
                    gate.wait();
                    greedy.leave();
                })));
            }
        }
        let other = lanes.open("app-other".into());
        let (tx, rx) = mpsc::channel();
        assert!(other.executor().submit(Box::new(move || _ = tx.send(()))));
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
    fn a_panicking_job_leaves_its_lane_running() {
        let lanes = lanes(2);
        let lane = lanes.open("app-a".into());
        let (tx, rx) = mpsc::channel();
        for _ in 0..3 {
            assert!(lane.executor().submit(Box::new(|| panic!("a lane job panicked on purpose"))));
        }
        assert!(lane.executor().submit(Box::new(move || _ = tx.send(()))));
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
        drop(lane);
        assert!(settles(&lanes, [0, 0, 0, 0]), "{:?}", lanes.census());
    }
}
