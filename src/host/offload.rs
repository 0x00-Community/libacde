#[cfg(feature = "engine-v8")]
mod v8;
#[cfg(feature = "engine-v8")]
pub use self::v8::*;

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
