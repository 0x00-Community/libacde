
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

type LaneKey = std::thread::ThreadId;

struct Lane {
    queue: std::collections::VecDeque<Job>,
    threads: usize,
    idle: usize,
    wake: std::sync::Arc<std::sync::Condvar>,
}

pub struct Lanes {
    thread: &'static str,
    width: usize,
    linger: std::time::Duration,
    lanes: std::sync::Mutex<std::collections::HashMap<LaneKey, Lane>>,
}

impl Lanes {
    pub fn new(thread: &'static str, width: usize, linger: std::time::Duration) -> Lanes {
        Lanes { thread, width: width.max(1), linger, lanes: std::sync::Mutex::default() }
    }

    pub fn here(self: &std::sync::Arc<Self>) -> std::sync::Arc<dyn crate::host::binding::Executor> {
        std::sync::Arc::new(LaneOf { lanes: self.clone(), key: std::thread::current().id() })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, std::collections::HashMap<LaneKey, Lane>> {
        self.lanes.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn submit(self: &std::sync::Arc<Self>, key: LaneKey, job: Job) -> bool {
        let mut lanes = self.lock();
        let lane = lanes.entry(key).or_insert_with(|| Lane { queue: Default::default(), threads: 0, idle: 0, wake: Default::default() });
        lane.queue.push_back(job);
        if lane.idle > 0 {
            lane.wake.notify_one();
        }
        if lane.queue.len() <= lane.idle || lane.threads >= self.width {
            return true;
        }
        lane.threads += 1;
        let wake = lane.wake.clone();
        drop(lanes);
        let lanes = self.clone();
        let spawned = std::thread::Builder::new().name(self.thread.into()).spawn(move || lanes.serve(key, &wake));
        let Err(e) = spawned else { return true };
        log::error!("{}: {e}", self.thread);
        let mut lanes = self.lock();
        let Some(lane) = lanes.get_mut(&key) else { return false };
        lane.threads -= 1;
        if lane.threads > 0 {
            return true;
        }
        lanes.remove(&key);
        false
    }

    fn serve(&self, key: LaneKey, wake: &std::sync::Condvar) {
        let mut lanes = self.lock();
        loop {
            let Some(lane) = lanes.get_mut(&key) else { return };
            if let Some(job) = lane.queue.pop_front() {
                drop(lanes);
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).is_err() {
                    log::error!("{}: a job panicked", self.thread);
                }
                lanes = self.lock();
                continue;
            }
            lane.idle += 1;
            let (woken, waited) = wake.wait_timeout(lanes, self.linger).unwrap_or_else(std::sync::PoisonError::into_inner);
            lanes = woken;
            let Some(lane) = lanes.get_mut(&key) else { return };
            lane.idle -= 1;
            if waited.timed_out() && lane.queue.is_empty() {
                lane.threads -= 1;
                if lane.threads == 0 {
                    lanes.remove(&key);
                }
                return;
            }
        }
    }
}

struct LaneOf {
    lanes: std::sync::Arc<Lanes>,
    key: LaneKey,
}

impl crate::host::binding::Executor for LaneOf {
    fn submit(&self, job: Job) -> bool {
        self.lanes.submit(self.key, job)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    use super::Lanes;

    #[test]
    fn a_lane_runs_at_most_its_width_at_once_and_its_threads_leave_when_idle() {
        let lanes = Arc::new(Lanes::new("acde-lanes-test", 2, Duration::from_millis(50)));
        let here = lanes.here();
        let (running, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (tx, rx) = mpsc::channel();
        for _ in 0..6 {
            let (running, most, tx) = (running.clone(), most.clone(), tx.clone());
            assert!(here.submit(Box::new(move || {
                let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(20));
                running.fetch_sub(1, Ordering::SeqCst);
                _ = tx.send(());
            })));
        }
        for _ in 0..6 {
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        assert_eq!(most.load(Ordering::SeqCst), 2);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !lanes.lock().is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(lanes.lock().is_empty(), "the idle lane and its threads were not dropped");
    }
}
