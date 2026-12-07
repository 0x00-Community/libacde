#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "linux")]
use linux as os;
#[cfg(target_os = "macos")]
use macos as os;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

pub enum ProcCall {
    Sample,
    Details { pid: i64 },
    Signal { pid: i64, signal: String },
}

#[derive(Clone)]
pub struct Processes {
    last: Arc<Mutex<Option<Last>>>,
    signal: bool,
}

struct Last {
    at: Instant,
    cpu: Vec<CpuTicks>,
    tasks: HashMap<i32, TaskTicks>,
    disk: DiskCounters,
    network: HashMap<String, (u64, u64)>,
    carry: os::Carry,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct CpuTicks {
    user: u64,
    system: u64,
    idle: u64,
    total: u64,
}

#[derive(Clone, Copy)]
struct TaskTicks {
    started: u64,
    cpu_ns: u64,
    io: Option<(u64, u64)>,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct DiskCounters {
    read: u64,
    written: u64,
    reads: u64,
    writes: u64,
}

struct Task {
    value: Value,
    ticks: Option<TaskTicks>,
    gpu: Option<(f64, u64)>,
}

struct Reading {
    cpu: Vec<CpuTicks>,
    load: [f64; 3],
    memory: Value,
    disk: DiskCounters,
    network: Vec<(String, (u64, u64))>,
    power: Value,
    tasks: Vec<Task>,
    gpus: Vec<Value>,
    carry: os::Carry,
}

struct Details {
    pid: i32,
    parent: i32,
    name: String,
    user: String,
    uid: u32,
    command: Vec<String>,
    executable: Option<String>,
    cwd: Option<String>,
    started: u64,
    files: Option<Vec<String>>,
    more_files: usize,
}

const FILES_SHOWN: usize = 200;
const COMMAND_CHARS: usize = 1024;
const NANOS: f64 = 1_000_000_000.0;

fn failed(code: &str, message: impl std::fmt::Display) -> String {
    json!({ "code": code, "message": message.to_string() }).to_string()
}

impl Processes {
    pub fn new(signal: bool) -> Self {
        Processes { last: Arc::new(Mutex::new(None)), signal }
    }

    pub fn can_signal(&self) -> bool {
        self.signal
    }

    pub fn call(&self, call: ProcCall) -> Result<Value, String> {
        match call {
            ProcCall::Sample => Ok(self.sample()),
            ProcCall::Details { pid } => details(checked_pid(pid)?),
            ProcCall::Signal { pid, signal } => self.send(checked_pid(pid)?, &signal).map(|()| Value::Null),
        }
    }

    fn sample(&self) -> Value {
        let now = Instant::now();
        let mut guard = self.last.lock().unwrap_or_else(|e| e.into_inner());
        let previous = guard.take();
        let seconds = previous.as_ref().map(|p| now.duration_since(p.at).as_secs_f64()).filter(|s| *s > 0.0);
        let rate = |now: u64, then: u64| seconds.map_or(0.0, |s| now.saturating_sub(then) as f64 / s);
        let reading = os::read(previous.as_ref().map(|p| &p.carry), seconds);
        let mut tasks = HashMap::new();
        let mut processes = Vec::with_capacity(reading.tasks.len());
        for task in reading.tasks {
            let mut value = task.value;
            let pid = value["pid"].as_i64().and_then(|p| i32::try_from(p).ok()).unwrap_or(0);
            let then = task.ticks.and_then(|now| previous.as_ref()?.tasks.get(&pid).filter(|t| t.started == now.started).copied());
            value["cpu"] = match (task.ticks, then, seconds) {
                (Some(now), Some(then), Some(s)) => json!(round(now.cpu_ns.saturating_sub(then.cpu_ns) as f64 / NANOS / s * 100.0)),
                (Some(_), _, _) => json!(0.0),
                (None, _, _) => Value::Null,
            };
            let io = |pick: fn((u64, u64)) -> u64| {
                task.ticks.and_then(|t| t.io).map(|now| match then.and_then(|t| t.io) {
                    Some(old) => rate(pick(now), pick(old)),
                    None => 0.0,
                })
            };
            value["read"] = json!(io(|(r, _)| r).map(round));
            value["written"] = json!(io(|(_, w)| w).map(round));
            if let Some((busiest, memory)) = task.gpu {
                value["gpu"] = json!(busiest);
                value["gpuMemory"] = json!(memory);
            }
            if let Some(ticks) = task.ticks {
                tasks.insert(pid, ticks);
            }
            processes.push(value);
        }
        let cpu = reading.cpu;
        let old_cpu = previous.as_ref().map(|p| p.cpu.as_slice()).unwrap_or(&[]);
        let share = |at: usize| cpu_share(old_cpu.get(at).copied().unwrap_or_default(), cpu.get(at).copied().unwrap_or_default());
        let (usage, user, system) = share(0);
        let cores: Vec<f64> = (1..cpu.len()).map(|at| share(at).0).collect();
        let disk = reading.disk;
        let old_disk = previous.as_ref().map_or(disk, |p| p.disk);
        let old_network = previous.as_ref().map(|p| &p.network);
        let networks: Vec<Value> = reading
            .network
            .iter()
            .map(|&(ref name, (received, sent))| {
                let (old_received, old_sent) = old_network.and_then(|n| n.get(name)).copied().unwrap_or((received, sent));
                json!({
                    "name": name,
                    "received": round(rate(received, old_received)),
                    "sent": round(rate(sent, old_sent)),
                    "receivedTotal": received,
                    "sentTotal": sent,
                })
            })
            .collect();
        let mut value = json!({
            "at": SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64),
            "interval": seconds.map_or(0, |s| (s * 1000.0).round() as u64),
            "cpu": {
                "usage": usage,
                "user": user,
                "system": system,
                "cores": cores,
                "load": reading.load,
            },
            "memory": reading.memory,
            "disk": {
                "read": round(rate(disk.read, old_disk.read)),
                "written": round(rate(disk.written, old_disk.written)),
                "reads": round(rate(disk.reads, old_disk.reads)),
                "writes": round(rate(disk.writes, old_disk.writes)),
            },
            "network": networks,
            "power": reading.power,
            "processes": processes,
        });
        if !reading.gpus.is_empty() {
            value["gpus"] = json!(reading.gpus);
        }
        *guard = Some(Last { at: now, cpu, tasks, disk, network: reading.network.into_iter().collect(), carry: reading.carry });
        value
    }

    fn send(&self, pid: i32, signal: &str) -> Result<(), String> {
        if !self.signal {
            return Err(failed("forbidden", "acde:processes signal is not given to this app (\"processes\": {\"signal\": true} in its manifest)"));
        }
        let signal = match signal {
            "terminate" => rustix::process::Signal::TERM,
            "kill" => rustix::process::Signal::KILL,
            other => return Err(failed("bad_request", format!("acde:processes signal: {other:?} is not a signal (terminate or kill)"))),
        };
        let owner = os::owner(pid).ok_or_else(|| failed("failed", format!("acde:processes signal: there is no process {pid}")))?;
        if owner != rustix::process::getuid().as_raw() {
            return Err(failed("forbidden", format!("acde:processes signal: process {pid} is not the user's own")));
        }
        let target = rustix::process::Pid::from_raw(pid).ok_or_else(|| failed("bad_request", "acde:processes signal: bad process id"))?;
        rustix::process::kill_process(target, signal).map_err(|e| match e {
            rustix::io::Errno::PERM => failed("forbidden", format!("acde:processes signal: process {pid} may not be signalled ({e})")),
            rustix::io::Errno::SRCH => failed("failed", format!("acde:processes signal: there is no process {pid}")),
            e => failed("failed", format!("acde:processes signal: {e}")),
        })
    }
}

fn details(pid: i32) -> Result<Value, String> {
    let found = os::details(pid).ok_or_else(|| failed("failed", format!("acde:processes details: there is no process {pid}")))?;
    Ok(json!({
        "pid": found.pid,
        "parent": found.parent,
        "name": found.name,
        "user": found.user,
        "own": found.uid == rustix::process::getuid().as_raw(),
        "command": found.command,
        "executable": found.executable,
        "cwd": found.cwd,
        "started": found.started,
        "files": found.files,
        "moreFiles": found.more_files,
    }))
}

fn checked_pid(pid: i64) -> Result<i32, String> {
    i32::try_from(pid).ok().filter(|p| *p > 0).ok_or_else(|| failed("bad_request", format!("acde:processes: {pid} is not a process id")))
}

pub(super) fn round(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn command_line(argv: &[String]) -> String {
    argv.join(" ").chars().take(COMMAND_CHARS).collect()
}

fn display_name(comm: &str, argv: &[String]) -> String {
    let base = argv.first().map(|first| first.rsplit('/').next().unwrap_or(first)).unwrap_or_default();
    if base.len() > comm.len() && base.starts_with(comm) { base.to_owned() } else { comm.to_owned() }
}

fn cpu_share(then: CpuTicks, now: CpuTicks) -> (f64, f64, f64) {
    let total = now.total.saturating_sub(then.total);
    if then == CpuTicks::default() || total == 0 {
        return (0.0, 0.0, 0.0);
    }
    let part = |now: u64, then: u64| round(now.saturating_sub(then) as f64 * 100.0 / total as f64);
    let idle = part(now.idle, then.idle);
    (round((100.0 - idle).clamp(0.0, 100.0)), part(now.user, then.user), part(now.system, then.system))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shown_name_is_the_full_program_name_when_comm_is_cut() {
        let argv = vec!["/usr/lib/acdes/acdes-session-agent".to_owned(), "--x".to_owned()];
        assert_eq!(display_name("acdes-session-a", &argv), "acdes-session-agent");
        assert_eq!(display_name("bash", &["-bash".to_owned()]), "bash");
        assert_eq!(display_name("kworker/0:1", &[]), "kworker/0:1");
    }

    #[test]
    fn cpu_shares_come_from_tick_deltas() {
        let then = CpuTicks { user: 100, system: 50, idle: 850, total: 1000 };
        let now = CpuTicks { user: 160, system: 70, idle: 970, total: 1200 };
        assert_eq!(cpu_share(then, now), (40.0, 30.0, 10.0));
        assert_eq!(cpu_share(CpuTicks::default(), now), (0.0, 0.0, 0.0));
    }

    #[test]
    fn signalling_needs_the_grant() {
        let error = Processes::new(false).call(ProcCall::Signal { pid: 1, signal: "terminate".into() }).unwrap_err();
        assert!(error.contains("\"forbidden\""));
        let error = Processes::new(true).call(ProcCall::Signal { pid: 0, signal: "terminate".into() }).unwrap_err();
        assert!(error.contains("\"bad_request\""));
        let error = Processes::new(true).call(ProcCall::Signal { pid: std::process::id() as i64, signal: "hup".into() }).unwrap_err();
        assert!(error.contains("\"bad_request\""));
    }

    #[test]
    fn a_child_of_this_process_can_be_terminated() {
        let mut child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let processes = Processes::new(true);
        processes.call(ProcCall::Signal { pid: child.id() as i64, signal: "terminate".into() }).unwrap();
        assert!(!child.wait().unwrap().success());
    }

    #[test]
    fn a_sample_lists_this_process_and_rates_start_at_zero() {
        let processes = Processes::new(false);
        let first = processes.call(ProcCall::Sample).unwrap();
        assert_eq!(first["interval"], 0);
        let me = std::process::id() as u64;
        let mine = first["processes"].as_array().unwrap().iter().find(|p| p["pid"] == me).unwrap();
        assert_eq!(mine["own"], true);
        assert_eq!(mine["cpu"], 0.0);
        assert!(mine["memory"].as_u64().is_some_and(|m| m > 0));
        assert!(mine["started"].as_u64().is_some_and(|s| s > 1_600_000_000_000));
        std::thread::sleep(std::time::Duration::from_millis(50));
        let second = processes.call(ProcCall::Sample).unwrap();
        assert!(second["interval"].as_u64().unwrap() > 0);
        assert!(second["cpu"]["cores"].as_array().is_some_and(|c| !c.is_empty()));
        assert!(second["memory"]["total"].as_u64().is_some_and(|t| t > 0));
        let details = processes.call(ProcCall::Details { pid: me as i64 }).unwrap();
        assert!(details["files"].as_array().is_some_and(|f| !f.is_empty()));
        assert_eq!(details["own"], true);
        assert!(details["executable"].as_str().is_some_and(|e| !e.is_empty()));
    }

    #[test]
    fn a_busy_childs_cpu_time_matches_what_the_kernel_charged_it() {
        use std::os::unix::process::ExitStatusExt;
        use std::process::{Child, Command, ExitStatus};

        struct ReapOnDrop(Option<Child>);

        impl Drop for ReapOnDrop {
            fn drop(&mut self) {
                if let Some(child) = &mut self.0 {
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }

        let child = Command::new("sh").arg("-c").arg("while :; do :; done").spawn().unwrap();
        let pid = child.id() as libc::pid_t;
        let mut child = ReapOnDrop(Some(child));
        let processes = Processes::new(true);
        let cpu_time = || {
            let sample = processes.call(ProcCall::Sample).unwrap();
            let busy = sample["processes"].as_array().unwrap().iter().find(|p| p["pid"] == i64::from(pid)).unwrap();
            (busy["cpuTime"].as_f64().unwrap(), busy["cpu"].as_f64().unwrap())
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let (mut seen, mut share) = cpu_time();
        while seen < 0.5 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(200));
            (seen, share) = cpu_time();
        }
        processes.call(ProcCall::Signal { pid: i64::from(pid), signal: "kill".into() }).unwrap();
        let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
        let mut status = 0;
        loop {
            let waited = unsafe { libc::wait4(pid, &mut status, 0, usage.as_mut_ptr()) };
            if waited == pid {
                let _ = child.0.take();
                break;
            }
            let error = std::io::Error::last_os_error();
            assert_eq!(error.kind(), std::io::ErrorKind::Interrupted, "wait4: {error}");
        }
        assert_eq!(ExitStatus::from_raw(status).signal(), Some(libc::SIGKILL));
        let usage = unsafe { usage.assume_init() };
        let seconds = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
        let charged = seconds(usage.ru_utime) + seconds(usage.ru_stime);
        assert!(seen >= 0.5, "the child got {seen} s of CPU in 20 s");
        assert!(seen <= charged + 0.1 && charged - seen < 0.6, "sampled {seen} s, the kernel charged {charged} s");
        assert!(share > 0.0 && share <= 110.0, "{share}%");
    }
}
