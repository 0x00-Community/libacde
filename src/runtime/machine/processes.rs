use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use super::gpu;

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
    gpu: gpu::Clients,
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
    ticks: u64,
    io: Option<(u64, u64)>,
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct DiskCounters {
    read: u64,
    written: u64,
    reads: u64,
    writes: u64,
}

#[derive(Debug, PartialEq)]
struct Stat {
    pid: i32,
    name: String,
    state: char,
    parent: i32,
    ticks: u64,
    threads: u64,
    started: u64,
    pages: u64,
}

const FILES_SHOWN: usize = 200;
const COMMAND_CHARS: usize = 1024;
const SECTOR: u64 = 512;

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
        let ticks_per_second = rustix::param::clock_ticks_per_second().max(1) as f64;
        let page = rustix::param::page_size() as u64;
        let stat = fs::read_to_string("/proc/stat").unwrap_or_default();
        let cpu = cpu_ticks(&stat);
        let boot = boot_time(&stat);
        let disk = disk_counters(&fs::read_to_string("/proc/diskstats").unwrap_or_default(), &whole_disks());
        let network = network_counters(&fs::read_to_string("/proc/net/dev").unwrap_or_default());
        let me = rustix::process::getuid().as_raw();
        let users = users(&fs::read_to_string("/etc/passwd").unwrap_or_default());
        let mut guard = self.last.lock().unwrap_or_else(|e| e.into_inner());
        let previous = guard.take();
        let seconds = previous.as_ref().map(|p| now.duration_since(p.at).as_secs_f64()).filter(|s| *s > 0.0);
        let rate = |now: u64, then: u64| seconds.map_or(0.0, |s| now.saturating_sub(then) as f64 / s);
        let mut tasks = HashMap::new();
        let mut gpu_clients = gpu::Clients::new();
        let no_clients = gpu::Clients::new();
        let old_gpu = previous.as_ref().map_or(&no_clients, |p| &p.gpu);
        let mut processes = Vec::new();
        for pid in pids() {
            let Some(entry) = task(pid, page, ticks_per_second, boot, me, &users) else { continue };
            let then = previous.as_ref().and_then(|p| p.tasks.get(&pid)).filter(|t| t.started == entry.ticks.started);
            let cpu = match (then, seconds) {
                (Some(then), Some(s)) => entry.ticks.ticks.saturating_sub(then.ticks) as f64 / ticks_per_second / s * 100.0,
                _ => 0.0,
            };
            let io = |pick: fn((u64, u64)) -> u64| {
                entry.ticks.io.map(|now| match then.and_then(|t| t.io) {
                    Some(old) => rate(pick(now), pick(old)),
                    None => 0.0,
                })
            };
            let mut value = entry.value;
            value["cpu"] = json!(round(cpu));
            value["read"] = json!(io(|(r, _)| r).map(round));
            value["written"] = json!(io(|(_, w)| w).map(round));
            let drm = gpu::clients(pid);
            if let Some(used) = gpu::process(&drm, old_gpu, seconds) {
                value["gpu"] = json!(used.busiest);
                value["gpuMemory"] = json!(used.memory);
            }
            gpu_clients.extend(gpu::keyed(drm));
            tasks.insert(pid, entry.ticks);
            processes.push(value);
        }
        let old_cpu = previous.as_ref().map(|p| p.cpu.as_slice()).unwrap_or(&[]);
        let share = |at: usize| cpu_share(old_cpu.get(at).copied().unwrap_or_default(), cpu.get(at).copied().unwrap_or_default());
        let (usage, user, system) = share(0);
        let cores: Vec<f64> = (1..cpu.len()).map(|at| share(at).0).collect();
        let old_disk = previous.as_ref().map_or(disk, |p| p.disk);
        let old_network = previous.as_ref().map(|p| &p.network);
        let networks: Vec<Value> = network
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
                "load": load(&fs::read_to_string("/proc/loadavg").unwrap_or_default()),
            },
            "memory": memory(&fs::read_to_string("/proc/meminfo").unwrap_or_default(), fs::read_to_string("/proc/pressure/memory").ok().as_deref()),
            "disk": {
                "read": round(rate(disk.read, old_disk.read)),
                "written": round(rate(disk.written, old_disk.written)),
                "reads": round(rate(disk.reads, old_disk.reads)),
                "writes": round(rate(disk.writes, old_disk.writes)),
            },
            "network": networks,
            "power": power(Path::new("/sys/class/power_supply")),
            "processes": processes,
        });
        let gpus = gpu::loads(&gpu_clients, old_gpu, seconds);
        if !gpus.is_empty() {
            value["gpus"] = json!(gpus);
        }
        *guard = Some(Last { at: now, cpu, tasks, disk, network: network.into_iter().collect(), gpu: gpu_clients });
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
        let owner = fs::metadata(format!("/proc/{pid}")).map_err(|_| failed("failed", format!("acde:processes signal: there is no process {pid}")))?.uid();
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

fn checked_pid(pid: i64) -> Result<i32, String> {
    i32::try_from(pid).ok().filter(|p| *p > 0).ok_or_else(|| failed("bad_request", format!("acde:processes: {pid} is not a process id")))
}

pub(super) fn round(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn pids() -> Vec<i32> {
    let Ok(entries) = fs::read_dir("/proc") else { return Vec::new() };
    entries.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect()
}

struct Task {
    value: Value,
    ticks: TaskTicks,
}

fn task(pid: i32, page: u64, ticks_per_second: f64, boot: u64, me: u32, users: &HashMap<u32, String>) -> Option<Task> {
    let dir = format!("/proc/{pid}");
    let uid = fs::metadata(&dir).ok()?.uid();
    let stat = parse_stat(&fs::read_to_string(format!("{dir}/stat")).ok()?)?;
    let argv = argv(&fs::read(format!("{dir}/cmdline")).unwrap_or_default());
    let io = fs::read_to_string(format!("{dir}/io")).ok().and_then(|text| io_counters(&text));
    let command: String = argv.join(" ").chars().take(COMMAND_CHARS).collect();
    let value = json!({
        "pid": stat.pid,
        "parent": stat.parent,
        "name": display_name(&stat.name, &argv),
        "command": command,
        "user": users.get(&uid).cloned().unwrap_or_else(|| uid.to_string()),
        "uid": uid,
        "own": uid == me,
        "state": state_name(stat.state),
        "threads": stat.threads,
        "cpuTime": round(stat.ticks as f64 / ticks_per_second),
        "memory": stat.pages * page,
        "started": started_ms(boot, stat.started, ticks_per_second),
    });
    Some(Task { value, ticks: TaskTicks { started: stat.started, ticks: stat.ticks, io } })
}

fn started_ms(boot: u64, started: u64, ticks_per_second: f64) -> u64 {
    ((boot as f64 + started as f64 / ticks_per_second) * 1000.0) as u64
}

fn parse_stat(text: &str) -> Option<Stat> {
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    let pid = text[..open].trim().parse().ok()?;
    let name = text.get(open + 1..close)?.to_owned();
    let rest: Vec<&str> = text.get(close + 1..)?.split_whitespace().collect();
    let number = |at: usize| rest.get(at).and_then(|v| v.parse::<u64>().ok());
    Some(Stat {
        pid,
        name,
        state: rest.first()?.chars().next()?,
        parent: rest.get(1)?.parse().ok()?,
        ticks: number(11)? + number(12)?,
        threads: number(17)?,
        started: number(19)?,
        pages: number(21)?,
    })
}

fn argv(raw: &[u8]) -> Vec<String> {
    raw.split(|b| *b == 0).filter(|part| !part.is_empty()).map(|part| String::from_utf8_lossy(part).into_owned()).collect()
}

fn display_name(comm: &str, argv: &[String]) -> String {
    let base = argv.first().map(|first| first.rsplit('/').next().unwrap_or(first)).unwrap_or_default();
    if base.len() > comm.len() && base.starts_with(comm) { base.to_owned() } else { comm.to_owned() }
}

fn state_name(state: char) -> &'static str {
    match state {
        'R' => "running",
        'S' => "sleeping",
        'D' => "waiting",
        'T' | 't' => "stopped",
        'Z' | 'X' => "zombie",
        'I' => "idle",
        _ => "other",
    }
}

fn io_counters(text: &str) -> Option<(u64, u64)> {
    let field = |key: &str| text.lines().find_map(|line| line.strip_prefix(key)?.trim().parse::<u64>().ok());
    Some((field("read_bytes:")?, field("write_bytes:")?))
}

fn users(passwd: &str) -> HashMap<u32, String> {
    passwd
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(':');
            let name = fields.next()?;
            let uid = fields.nth(1)?.parse().ok()?;
            Some((uid, name.to_owned()))
        })
        .collect()
}

fn cpu_ticks(stat: &str) -> Vec<CpuTicks> {
    stat.lines()
        .filter(|line| line.starts_with("cpu"))
        .filter_map(|line| {
            let values: Vec<u64> = line.split_whitespace().skip(1).filter_map(|v| v.parse().ok()).collect();
            let at = |i: usize| values.get(i).copied().unwrap_or(0);
            (values.len() >= 4).then(|| CpuTicks { user: at(0) + at(1), system: at(2) + at(5) + at(6), idle: at(3) + at(4), total: (0..8).map(at).sum() })
        })
        .collect()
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

fn boot_time(stat: &str) -> u64 {
    stat.lines().find_map(|line| line.strip_prefix("btime")?.trim().parse().ok()).unwrap_or(0)
}

fn load(text: &str) -> [f64; 3] {
    let mut values = text.split_whitespace().map(|v| v.parse::<f64>().unwrap_or(0.0));
    [values.next().unwrap_or(0.0), values.next().unwrap_or(0.0), values.next().unwrap_or(0.0)]
}

fn memory(meminfo: &str, pressure: Option<&str>) -> Value {
    let kib = |key: &str| {
        meminfo.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix(':')?.trim().trim_end_matches("kB").trim().parse::<u64>().ok()).unwrap_or(0) * 1024
    };
    let total = kib("MemTotal");
    let available = kib("MemAvailable");
    let swap_total = kib("SwapTotal");
    json!({
        "total": total,
        "used": total.saturating_sub(available),
        "available": available,
        "cached": kib("Cached") + kib("Buffers") + kib("SReclaimable"),
        "swapTotal": swap_total,
        "swapUsed": swap_total.saturating_sub(kib("SwapFree")),
        "pressure": pressure.and_then(memory_pressure),
    })
}

fn memory_pressure(text: &str) -> Option<f64> {
    let some = text.lines().find(|line| line.starts_with("some"))?;
    some.split_whitespace().find_map(|field| field.strip_prefix("avg10=")?.parse().ok())
}

fn whole_disks() -> Vec<String> {
    let Ok(entries) = fs::read_dir("/sys/block") else { return Vec::new() };
    entries.flatten().filter(|e| e.path().join("device").exists()).filter_map(|e| e.file_name().into_string().ok()).collect()
}

fn disk_counters(diskstats: &str, disks: &[String]) -> DiskCounters {
    diskstats
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let name = *fields.get(2)?;
            let number = |at: usize| fields.get(at).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            disks.iter().any(|d| d == name).then(|| DiskCounters { reads: number(3), read: number(5) * SECTOR, writes: number(7), written: number(9) * SECTOR })
        })
        .fold(DiskCounters::default(), |sum, d| DiskCounters {
            read: sum.read + d.read,
            written: sum.written + d.written,
            reads: sum.reads + d.reads,
            writes: sum.writes + d.writes,
        })
}

fn network_counters(dev: &str) -> Vec<(String, (u64, u64))> {
    dev.lines()
        .skip(2)
        .filter_map(|line| {
            let (name, rest) = line.split_once(':')?;
            let name = name.trim();
            let fields: Vec<u64> = rest.split_whitespace().filter_map(|v| v.parse().ok()).collect();
            (name != "lo" && fields.len() >= 9).then(|| (name.to_owned(), (fields[0], fields[8])))
        })
        .collect()
}

fn power(supplies: &Path) -> Value {
    let Ok(entries) = fs::read_dir(supplies) else { return Value::Null };
    let mut dirs: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    dirs.sort();
    let read = |dir: &Path, file: &str| fs::read_to_string(dir.join(file)).ok().map(|s| s.trim().to_owned());
    let number = |dir: &Path, file: &str| read(dir, file).and_then(|s| s.parse::<f64>().ok());
    let Some(battery) = dirs.into_iter().find(|dir| read(dir, "type").as_deref() == Some("Battery")) else { return Value::Null };
    let micro_watts =
        number(&battery, "power_now").or_else(|| Some(number(&battery, "current_now")? * number(&battery, "voltage_now")? / 1_000_000.0)).unwrap_or(0.0);
    json!({
        "watts": round(micro_watts.abs() / 1_000_000.0),
        "charging": read(&battery, "status").as_deref() == Some("Charging"),
        "percent": number(&battery, "capacity"),
    })
}

fn details(pid: i32) -> Result<Value, String> {
    let dir = format!("/proc/{pid}");
    let gone = || failed("failed", format!("acde:processes details: there is no process {pid}"));
    let uid = fs::metadata(&dir).map_err(|_| gone())?.uid();
    let stat = parse_stat(&fs::read_to_string(format!("{dir}/stat")).map_err(|_| gone())?).ok_or_else(gone)?;
    let ticks_per_second = rustix::param::clock_ticks_per_second().max(1) as f64;
    let boot = boot_time(&fs::read_to_string("/proc/stat").unwrap_or_default());
    let users = users(&fs::read_to_string("/etc/passwd").unwrap_or_default());
    let argv = argv(&fs::read(format!("{dir}/cmdline")).unwrap_or_default());
    let link = |name: &str| fs::read_link(format!("{dir}/{name}")).ok().map(|p| p.display().to_string());
    let (files, more) = match fs::read_dir(format!("{dir}/fd")) {
        Ok(entries) => {
            let mut fds: Vec<u32> = entries.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect();
            fds.sort_unstable();
            let more = fds.len().saturating_sub(FILES_SHOWN);
            let files: Vec<String> = fds.into_iter().take(FILES_SHOWN).filter_map(|fd| link(&format!("fd/{fd}"))).collect();
            (Some(files), more)
        }
        Err(_) => (None, 0),
    };
    Ok(json!({
        "pid": stat.pid,
        "parent": stat.parent,
        "name": display_name(&stat.name, &argv),
        "user": users.get(&uid).cloned().unwrap_or_else(|| uid.to_string()),
        "own": uid == rustix::process::getuid().as_raw(),
        "command": argv,
        "executable": link("exe"),
        "cwd": link("cwd"),
        "started": started_ms(boot, stat.started, ticks_per_second),
        "files": files,
        "moreFiles": more,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stat_line_with_spaces_and_parens_in_the_name_parses() {
        let line = "4242 (Web (Content) x) S 1 4242 4242 0 -1 4194560 100 0 0 0 250 50 0 0 20 0 7 0 12345 1000 300 18446744073709551615";
        let stat = parse_stat(line).unwrap();
        assert_eq!(stat, Stat { pid: 4242, name: "Web (Content) x".into(), state: 'S', parent: 1, ticks: 300, threads: 7, started: 12345, pages: 300 });
    }

    #[test]
    fn the_shown_name_is_the_full_program_name_when_comm_is_cut() {
        let argv = vec!["/usr/lib/acdes/acdes-session-agent".to_owned(), "--x".to_owned()];
        assert_eq!(display_name("acdes-session-a", &argv), "acdes-session-agent");
        assert_eq!(display_name("bash", &["-bash".to_owned()]), "bash");
        assert_eq!(display_name("kworker/0:1", &[]), "kworker/0:1");
    }

    #[test]
    fn cpu_shares_come_from_tick_deltas() {
        let then = cpu_ticks("cpu  100 0 50 800 50 0 0 0 0 0\ncpu0 100 0 50 800 50 0 0 0 0 0\n");
        let now = cpu_ticks("cpu  160 0 70 900 70 0 0 0 0 0\ncpu0 160 0 70 900 70 0 0 0 0 0\n");
        assert_eq!(then.len(), 2);
        assert_eq!(cpu_share(then[0], now[0]), (40.0, 30.0, 10.0));
        assert_eq!(cpu_share(CpuTicks::default(), now[0]), (0.0, 0.0, 0.0));
    }

    #[test]
    fn memory_reads_meminfo_and_pressure() {
        let meminfo = concat!(
            "MemTotal:       1000 kB\nMemAvailable:    400 kB\nBuffers:          10 kB\nCached:          100 kB\n",
            "SReclaimable:     20 kB\nSwapTotal:       200 kB\nSwapFree:        150 kB\n",
        );
        let pressure = "some avg10=1.25 avg60=0.50 avg300=0.10 total=1\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n";
        let value = memory(meminfo, Some(pressure));
        assert_eq!(value["total"], 1000 * 1024);
        assert_eq!(value["used"], 600 * 1024);
        assert_eq!(value["cached"], 130 * 1024);
        assert_eq!(value["swapUsed"], 50 * 1024);
        assert_eq!(value["pressure"], 1.25);
        assert_eq!(memory(meminfo, None)["pressure"], Value::Null);
    }

    #[test]
    fn only_whole_disks_count() {
        let stats = "   8       0 sda 10 0 100 0 20 0 200 0 0 0 0\n   8       1 sda1 5 0 50 0 10 0 100 0 0 0 0\n   7       0 loop0 1 0 8 0 0 0 0 0 0 0 0\n";
        let disks = disk_counters(stats, &["sda".to_owned()]);
        assert_eq!(disks, DiskCounters { read: 100 * SECTOR, written: 200 * SECTOR, reads: 10, writes: 20 });
    }

    #[test]
    fn network_skips_loopback() {
        let dev = "Inter-|   Receive\n face |bytes\n    lo: 10 1 0 0 0 0 0 0 10 1 0 0 0 0 0 0\n  eth0: 5000 9 0 0 0 0 0 0 700 4 0 0 0 0 0 0\n";
        assert_eq!(network_counters(dev), vec![("eth0".to_owned(), (5000, 700))]);
    }

    #[test]
    fn io_users_and_load_parse() {
        assert_eq!(io_counters("rchar: 1\nread_bytes: 4096\nwrite_bytes: 8192\n"), Some((4096, 8192)));
        assert_eq!(io_counters("rchar: 1\n"), None);
        let users = users("root:x:0:0::/root:/bin/bash\ncogito:x:1000:1000::/home/cogito:/bin/zsh\n");
        assert_eq!(users.get(&1000).map(String::as_str), Some("cogito"));
        assert_eq!(load("0.50 1.00 1.50 2/300 4000\n"), [0.5, 1.0, 1.5]);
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
        std::thread::sleep(std::time::Duration::from_millis(50));
        let second = processes.call(ProcCall::Sample).unwrap();
        assert!(second["interval"].as_u64().unwrap() > 0);
        assert!(second["cpu"]["cores"].as_array().is_some_and(|c| !c.is_empty()));
        let details = processes.call(ProcCall::Details { pid: me as i64 }).unwrap();
        assert!(details["files"].as_array().is_some_and(|f| !f.is_empty()));
    }
}
