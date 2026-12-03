use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::host::binding::{Callback, Error, Later, Settle, Value};

use super::{SCHEME, error, inside, lock, relative, under};

type WriteJob = (Vec<u8>, Settle);

struct Worker {
    input: Option<SyncSender<WriteJob>>,
    process: Arc<Process>,
}

thread_local! {
    static WORKERS: RefCell<HashMap<u32, Worker>> = RefCell::default();
}

#[cfg(unix)]
struct Process {
    pid: u32,
    child: Mutex<std::process::Child>,
}

#[cfg(unix)]
impl Process {
    fn wait(&self) -> (Option<i32>, Option<i32>) {
        use std::os::unix::process::ExitStatusExt;
        loop {
            match lock(&self.child).try_wait() {
                Ok(Some(status)) => return (status.code(), status.signal()),
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(_) => return (None, None),
            }
        }
    }

    fn terminate(&self) {
        if let Some(pid) = rustix::process::Pid::from_raw(self.pid as i32) {
            _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
        }
    }
}

#[cfg(windows)]
type Process = super::windows::Process;

type PipeRead = Box<dyn Read + Send>;
type Pipes = (Arc<Process>, Box<dyn Write + Send>, PipeRead, PipeRead);

#[cfg(unix)]
fn start(program: &Path, args: &[String], data: &Path) -> io::Result<Pipes> {
    use crate::host::child;
    use std::process::{Command, Stdio};
    let mut command = Command::new(program);
    command.args(args).current_dir(data).env_clear().stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    child::detach(&mut command);
    let mut child = child::fork(command)?;
    child::adopt(&child);
    let input = child.stdin.take().expect("piped stdin");
    let output = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let process = Arc::new(Process { pid: child.id(), child: Mutex::new(child) });
    Ok((process, Box::new(input), Box::new(output), Box::new(stderr)))
}

#[cfg(windows)]
fn start(program: &Path, args: &[String], data: &Path) -> io::Result<Pipes> {
    use super::windows as process;
    let env = ["SystemRoot", "SystemDrive", "windir", "TEMP", "TMP"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok().map(|value| (name.to_string(), value)))
        .collect::<Vec<_>>();
    let started = process::start(&process::Spec { program: program.to_str().ok_or(io::ErrorKind::InvalidInput)?, args, cwd: data.to_str(), env: &env })?;
    Ok((Arc::new(started.process), Box::new(started.to_backend), Box::new(started.from_backend), Box::new(started.log)))
}

fn packaged(url: &str, prefix: &str, dirs: &[PathBuf]) -> Result<PathBuf, Error> {
    let url = url::Url::parse(url).map_err(error)?;
    if url.scheme() != SCHEME || url.has_authority() || url.query().is_some() || url.fragment().is_some() {
        return Err(error("spawnWorker requires a URL relative to the backend module"));
    }
    let path =
        url.path().strip_prefix(prefix).and_then(|path| path.strip_prefix("workers/")).ok_or_else(|| error("worker is outside the backend workers folder"))?;
    let path = percent_encoding::percent_decode_str(path).decode_utf8().map_err(error)?;
    let path = Path::new(&*path);
    if !relative(path) || path.to_string_lossy().contains('\\') {
        return Err(error("invalid worker path"));
    }
    for dir in dirs {
        let file = dir.join("workers").join(path);
        if !file.is_file() {
            continue;
        }
        let file = under(dir, &file).map_err(error)?;
        let mut first = [0; 4];
        std::fs::File::open(&file).and_then(|mut file| file.read_exact(&mut first)).map_err(error)?;
        let native = if cfg!(windows) {
            file.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("exe")) && first.starts_with(b"MZ")
        } else if cfg!(target_os = "macos") {
            matches!(u32::from_be_bytes(first), 0xfeedfacf | 0xcffaedfe | 0xcafebabe | 0xcafebabf | 0xbebafeca | 0xbfbafeca)
        } else {
            first == *b"\x7fELF"
        };
        if !native {
            return Err(error("a packaged worker must be a native executable"));
        }
        return Ok(file);
    }
    Err(error("worker executable is missing from the package"))
}

fn read(stream: &'static str, mut pipe: PipeRead, events: Callback) -> io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new().name(format!("acde-worker-{stream}")).spawn(move || {
        let mut chunk = vec![0; 64 * 1024];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) => return,
                Ok(n) => {
                    let (done, wait) = sync_channel(1);
                    if !events.call_then(vec![stream.into(), chunk[..n].to_vec().into()], move || _ = done.try_send(())) {
                        return;
                    }
                    while wait.recv_timeout(Duration::from_millis(100)) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                        if !events.alive() {
                            return;
                        }
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) => {
                    events.call(vec!["error".into(), err.to_string().into()]);
                    return;
                }
            }
        }
    })
}

fn spawn(program: &Path, args: &[String], data: &Path, events: Callback) -> Result<u32, Error> {
    let (process, mut stdin, stdout, stderr) = start(program, args, data).map_err(error)?;
    let pid = process.pid;
    let started = (|| {
        let stdout = read("stdout", stdout, events.clone())?;
        let stderr = read("stderr", stderr, events.clone())?;
        let (input, queued) = sync_channel::<WriteJob>(2);
        std::thread::Builder::new().name("acde-worker-stdin".into()).spawn(move || {
            for (bytes, settle) in queued {
                match stdin.write_all(&bytes) {
                    Ok(()) => settle.ok(Value::Undefined),
                    Err(err) => settle.fail(error(err)),
                }
            }
        })?;
        let waiting = process.clone();
        std::thread::Builder::new().name("acde-worker-wait".into()).spawn(move || {
            #[cfg(unix)]
            let (code, signal) = waiting.wait();
            #[cfg(windows)]
            let (code, signal) = (waiting.wait(None), None::<i32>);
            waiting.terminate();
            #[cfg(unix)]
            crate::host::child::forget(pid);
            _ = stdout.join();
            _ = stderr.join();
            events.call_with(
                move || {
                    WORKERS.with(|workers| workers.borrow_mut().remove(&pid));
                    Some(vec!["exit".into(), code.into(), signal.into()])
                },
                || {},
            );
        })?;
        Ok::<_, io::Error>(input)
    })();
    let input = match started {
        Ok(input) => input,
        Err(err) => {
            process.terminate();
            return Err(error(err));
        }
    };
    WORKERS.with(|workers| workers.borrow_mut().insert(pid, Worker { input: Some(input), process }));
    Ok(pid)
}

crate::host::binding::natives! { pub(super) WORKER:
    "spawnWorker" => fn start_worker(args) {
        let url = args.string(0);
        let argv = args.strings(1).ok_or_else(|| error("worker arguments must be strings"))?;
        let events = args.callback(2).ok_or_else(|| error("missing worker listener"))?;
        inside(|_, details| {
            if WORKERS.with(|workers| workers.borrow().len()) >= 8 { return Err(error("too many workers")); }
            let program = packaged(&url, &details.prefix, &details.dirs)?;
            Ok(spawn(&program, &argv, &details.data, events)?.into())
        })
    }
    "writeWorker" => fn write(args) {
        let pid = args.u32(0);
        let bytes = args.bytes(1).ok_or_else(|| error("worker input must be bytes"))?;
        if bytes.len() > 1024 * 1024 { return Err(error("worker input chunks are limited to 1 MiB")); }
        let (later, settle) = Later::deferred();
        WORKERS.with(|workers| {
            let workers = workers.borrow();
            let input = workers.get(&pid).and_then(|worker| worker.input.as_ref()).ok_or_else(|| error("worker stdin is closed"))?;
            input.try_send((bytes, settle)).map_err(|_| error("worker stdin is full; await pending writes"))
        })?;
        Ok(Value::Later(later))
    }
    "closeWorkerInput" => fn close(args) {
        WORKERS.with(|workers| {
            if let Some(worker) = workers.borrow_mut().get_mut(&args.u32(0)) { worker.input.take(); }
        });
        Ok(Value::Undefined)
    }
    "terminateWorker" => fn terminate(args) {
        WORKERS.with(|workers| {
            if let Some(worker) = workers.borrow().get(&args.u32(0)) { worker.process.terminate(); }
        });
        Ok(Value::Undefined)
    }
}

pub(super) fn stop_all() {
    WORKERS.with(|workers| {
        for (_, worker) in workers.borrow_mut().drain() {
            worker.process.terminate();
        }
    });
}
