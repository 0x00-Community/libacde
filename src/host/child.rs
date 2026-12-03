use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{BufRead, Read, Write};
#[cfg(unix)]
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Sender, SyncSender, channel, sync_channel};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

#[cfg(target_os = "linux")]
use rustix::io::Errno;
#[cfg(unix)]
use rustix::process::{self, Signal};

use crate::host::binding::{Callback, Error, ErrorKind, Hold, Input, Value};

struct Spawned {
    input: Option<Sender<Vec<u8>>>,
    answers: Option<Answers>,
    _hold: Hold,
}

struct Answers {
    later: Sender<Vec<u8>>,
    now: Sender<Vec<u8>>,
}

thread_local! {
    static CHILDREN: RefCell<HashMap<u32, Spawned>> = RefCell::new(HashMap::new());
}

type Fork = (Command, SyncSender<std::io::Result<Child>>);

pub(crate) fn fork(command: Command) -> std::io::Result<Child> {
    static FORKER: OnceLock<Sender<Fork>> = OnceLock::new();
    let forker = FORKER.get_or_init(|| {
        let (tx, rx) = channel::<Fork>();
        let started = std::thread::Builder::new().name("acde-fork".into()).spawn(move || {
            for (mut command, reply) in rx {
                let spawned = command.spawn();
                drop(command);
                _ = reply.send(spawned);
            }
        });
        if let Err(e) = started {
            log::error!("cannot start the fork thread: {e}");
        }
        tx
    });
    let (reply, spawned) = sync_channel(1);
    forker.send((command, reply)).map_err(|_| std::io::Error::other("the fork thread is gone"))?;
    spawned.recv().map_err(|_| std::io::Error::other("the fork thread is gone"))?
}

pub(crate) struct Fields(Vec<(String, Input)>);

impl Fields {
    pub(crate) fn of(given: Input) -> Option<Self> {
        match given {
            Input::Object(fields) => Some(Self(fields)),
            Input::Array(_) | Input::Bytes(_) => Some(Self(Vec::new())),
            _ => None,
        }
    }

    fn get(&self, name: &str) -> Option<&Input> {
        self.0.iter().find(|(key, _)| key == name).map(|(_, value)| value)
    }

    pub(crate) fn string(&self, name: &str) -> Option<String> {
        match self.get(name) {
            Some(Input::String(value)) => Some(value.clone()),
            _ => None,
        }
    }

    pub(crate) fn is_true(&self, name: &str) -> bool {
        matches!(self.get(name), Some(Input::Bool(true)))
    }

    pub(crate) fn string_pairs(&self, name: &str) -> Vec<(String, String)> {
        let Some(Input::Object(fields)) = self.get(name) else { return Vec::new() };
        fields
            .iter()
            .filter_map(|(key, value)| match value {
                Input::String(value) => Some((key.clone(), value.clone())),
                _ => None,
            })
            .collect()
    }
}

struct Options {
    cwd: Option<String>,
    prefix: String,
    stdin: bool,
    calls: bool,
    env: Vec<(String, String)>,
}

impl Options {
    fn read(given: Input) -> Option<Self> {
        let fields = Fields::of(given)?;
        Some(Options {
            cwd: fields.string("cwd"),
            prefix: fields.string("prefix").unwrap_or_default(),
            stdin: fields.is_true("stdin"),
            calls: fields.is_true("calls"),
            env: fields.string_pairs("env"),
        })
    }
}

fn failed(program: &str, e: impl std::fmt::Display) -> Error {
    Error::new(ErrorKind::Error, format!("spawn {program}: {e}"))
}

fn feed(mut input: impl Write + Send + 'static) -> Sender<Vec<u8>> {
    let (feed, fed) = channel::<Vec<u8>>();
    _ = std::thread::Builder::new().name("acde-child-in".into()).spawn(move || {
        for bytes in fed {
            if input.write_all(&bytes).is_err() {
                break;
            }
        }
    });
    feed
}

fn exit_signal(status: Option<std::process::ExitStatus>) -> Option<i32> {
    status.and_then(|s| {
        cfg_select! {
            unix => s.signal(),
            _ => {
                _ = s;
                None
            }
        }
    })
}

#[cfg(unix)]
struct CallLink {
    later: std::os::unix::net::UnixStream,
    calls: std::os::unix::net::UnixStream,
    now: std::os::unix::net::UnixStream,
    theirs: [std::os::unix::net::UnixStream; 3],
}

#[cfg(unix)]
impl CallLink {
    const FIRST: i32 = 3;

    fn new() -> std::io::Result<Self> {
        use std::os::unix::net::UnixStream;
        let (later, later_theirs) = UnixStream::pair()?;
        let (calls, calls_theirs) = UnixStream::pair()?;
        let (now, now_theirs) = UnixStream::pair()?;
        later.shutdown(std::net::Shutdown::Read)?;
        calls.shutdown(std::net::Shutdown::Write)?;
        now.shutdown(std::net::Shutdown::Read)?;
        Ok(CallLink { later, calls, now, theirs: [later_theirs, calls_theirs, now_theirs] })
    }

    fn give(&self, command: &mut Command) {
        use std::os::fd::AsRawFd;
        let theirs = self.theirs.each_ref().map(|end| end.as_raw_fd());
        unsafe { command.pre_exec(move || Self::placed(theirs)) };
    }

    fn placed(theirs: [std::os::fd::RawFd; 3]) -> std::io::Result<()> {
        use std::os::fd::{BorrowedFd, FromRawFd, IntoRawFd, OwnedFd};
        let mut high = [0; 3];
        for (at, fd) in theirs.into_iter().enumerate() {
            high[at] = rustix::io::fcntl_dupfd_cloexec(unsafe { BorrowedFd::borrow_raw(fd) }, 10)?.into_raw_fd();
        }
        for (at, fd) in high.into_iter().enumerate() {
            let mut target = std::mem::ManuallyDrop::new(unsafe { OwnedFd::from_raw_fd(Self::FIRST + at as i32) });
            rustix::io::dup2(unsafe { BorrowedFd::borrow_raw(fd) }, &mut target)?;
        }
        Ok(())
    }
}

fn start(
    program: &str,
    rest: &[String],
    options: Options,
    on_exit: Callback,
    on_stdout: Option<Callback>,
    on_call: Option<Callback>,
    hold: Hold,
) -> Result<u32, Error> {
    let Options { cwd, prefix, stdin, calls, env } = options;
    let (reader, writer) = std::io::pipe().map_err(|e| failed(program, e))?;
    let mut command = Command::new(program);
    command.args(rest).env_clear().envs(env).stdin(if stdin { Stdio::piped() } else { Stdio::null() });
    let (lines, out) = match on_stdout {
        Some(_) => std::io::pipe().map(|(lines, out)| (Some(lines), out)),
        None => writer.try_clone().map(|out| (None, out)),
    }
    .map_err(|e| failed(program, e))?;
    command.stdout(out).stderr(writer);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    detach(&mut command);
    #[cfg(unix)]
    let link = match (calls, &on_call) {
        (true, Some(_)) => Some(CallLink::new().map_err(|e| failed(program, e))?),
        _ => None,
    };
    #[cfg(unix)]
    if let Some(link) = &link {
        link.give(&mut command);
    }
    #[cfg(not(unix))]
    let _ = (calls, &on_call);
    let mut child = fork(command).map_err(|e| failed(program, e))?;
    let pid = child.id();
    adopt(&child);
    #[cfg(unix)]
    let answers = link.and_then(|CallLink { later, calls, now, theirs }| {
        drop(theirs);
        let on_call = on_call?;
        _ = each_line(calls, move |line| {
            on_call.call_with(move || CHILDREN.with(|c| c.borrow().contains_key(&pid)).then(|| vec![line.into()]), || {});
        });
        Some(Answers { later: feed(later), now: feed(now) })
    });
    #[cfg(not(unix))]
    let answers = None;
    _ = each_line(reader, move |line| log::info!("{prefix}{line}"));
    let input = child.stdin.take().map(feed);
    let read = lines.zip(on_stdout).map(|(lines, on_stdout)| {
        let (done, read) = sync_channel::<()>(1);
        _ = each_line(lines, move |line| {
            let _done = &done;
            on_stdout.call_with(move || CHILDREN.with(|c| c.borrow().contains_key(&pid)).then(|| vec![line.into()]), || {});
        });
        read
    });
    let waiter = std::thread::Builder::new().name("acde-child-wait".into()).spawn(move || {
        let status = child.wait().ok();
        if let Some(read) = read {
            _ = read.recv_timeout(Duration::from_secs(2));
        }
        let (code, signal) = (status.and_then(|s| s.code()), exit_signal(status));
        forget(pid);
        on_exit.call_with(move || CHILDREN.with(|c| c.borrow_mut().remove(&pid)).map(|_| vec![code.into(), signal.into()]), || {});
    });
    waiter.map_err(|e| failed(program, e))?;
    CHILDREN.with(|c| c.borrow_mut().insert(pid, Spawned { input, answers, _hold: hold }));
    Ok(pid)
}

pub fn each_line(from: impl Read + Send + 'static, mut each: impl FnMut(String) + Send + 'static) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new().name("acde-child-out".into()).spawn(move || {
        for line in std::io::BufReader::new(from).split(b'\n') {
            let Ok(line) = line else { break };
            each(String::from_utf8_lossy(&line).into_owned());
        }
    })
}

fn to_uint32(n: f64) -> u32 {
    if n.is_finite() { n.trunc().rem_euclid(4_294_967_296.0) as u32 } else { 0 }
}

crate::host::binding::natives! { pub(crate) CHILD:
    "spawn" => fn spawn(args) {
        let argv = args.strings(0).unwrap_or_default();
        let Some((program, rest)) = argv.split_first() else {
            return Err(Error::new(ErrorKind::Type, "spawn: argv is not a non-empty array of strings"));
        };
        let Some(options) = Options::read(args.input(1)) else {
            return Err(Error::new(ErrorKind::Type, "spawn: options is not an object"));
        };
        let Some(on_exit) = args.callback(2) else {
            return Err(Error::new(ErrorKind::Type, "spawn: onExit is not a function"));
        };
        let on_stdout = args.callback(3);
        let on_call = args.callback(4);
        let hold = args.hold();
        start(program, rest, options, on_exit, on_stdout, on_call, hold).map(Value::from)
    }
    "answer" => fn answer(args) {
        let pid = to_uint32(args.f64(0));
        let text = args.string(1);
        let now = args.bool(2);
        Ok(CHILDREN
            .with(|c| {
                c.borrow().get(&pid).and_then(|c| c.answers.as_ref()).is_some_and(|answers| {
                    let to = if now { &answers.now } else { &answers.later };
                    to.send(text.into_bytes()).is_ok()
                })
            })
            .into())
    }
    "write" => fn write(args) {
        let pid = to_uint32(args.f64(0));
        let text = args.string(1);
        Ok(CHILDREN.with(|c| c.borrow().get(&pid).and_then(|c| c.input.as_ref()).is_some_and(|feed| feed.send(text.into_bytes()).is_ok())).into())
    }
    "endInput" => fn end_input(args) {
        let pid = to_uint32(args.f64(0));
        CHILDREN.with(|c| {
            if let Some(child) = c.borrow_mut().get_mut(&pid) {
                child.input = None;
            }
        });
        Ok(Value::Undefined)
    }
}

static GROUPS: Mutex<Vec<u32>> = Mutex::new(Vec::new());

pub(crate) fn forget(pid: u32) {
    GROUPS.lock().unwrap_or_else(|e| e.into_inner()).retain(|p| *p != pid);
}

#[cfg(target_os = "linux")]
pub(crate) fn detach(command: &mut Command) {
    let parent = process::getpid();
    unsafe {
        command.pre_exec(move || {
            process::setsid()?;
            process::set_parent_process_death_signal(Some(Signal::TERM))?;
            if process::getppid() != Some(parent) {
                return Err(Errno::SRCH.into());
            }
            Ok(())
        });
    }
}

#[cfg(all(unix, not(target_os = "linux")))]
pub(crate) fn detach(command: &mut Command) {
    unsafe {
        command.pre_exec(|| {
            process::setsid()?;
            Ok(())
        });
    }
}

#[cfg(windows)]
pub(crate) fn detach(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW};
    command.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
}

#[cfg(unix)]
pub(crate) fn adopt(child: &Child) {
    GROUPS.lock().unwrap_or_else(|e| e.into_inner()).push(child.id());
}

#[cfg(windows)]
pub(crate) fn adopt(child: &Child) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    struct Job(windows_sys::Win32::Foundation::HANDLE);
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}
    static JOB: OnceLock<Option<Job>> = OnceLock::new();
    let job = JOB.get_or_init(|| {
        let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if handle.is_null() {
            return None;
        }
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
        let set = unsafe { SetInformationJobObject(handle, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size) };
        (set != 0).then_some(Job(handle))
    });
    if let Some(job) = job {
        unsafe { AssignProcessToJobObject(job.0, child.as_raw_handle() as _) };
    }
}

pub fn stop_all() {
    crate::host::app_backend::stop_all();
    #[cfg(unix)]
    for pid in std::mem::take(&mut *GROUPS.lock().unwrap_or_else(|e| e.into_inner())) {
        if let Some(group) = process::Pid::from_raw(pid as i32) {
            _ = process::kill_process_group(group, Signal::TERM);
        }
    }
}
