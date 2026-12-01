use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use serde_json::{Value, json};

use super::super::gpu;
use super::{CpuTicks, Details, DiskCounters, FILES_SHOWN, NANOS, Reading, Task, TaskTicks, command_line, display_name, round};

pub(super) type Carry = gpu::Clients;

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

const SECTOR: u64 = 512;

pub(super) fn read(then: Option<&Carry>, seconds: Option<f64>) -> Reading {
    let ticks_per_second = rustix::param::clock_ticks_per_second().max(1) as f64;
    let page = rustix::param::page_size() as u64;
    let stat = fs::read_to_string("/proc/stat").unwrap_or_default();
    let boot = boot_time(&stat);
    let me = rustix::process::getuid().as_raw();
    let users = users(&fs::read_to_string("/etc/passwd").unwrap_or_default());
    let mut clients = gpu::Clients::new();
    let mut tasks = Vec::new();
    for pid in pids() {
        let Some(mut entry) = task(pid, page, ticks_per_second, boot, me, &users) else { continue };
        let drm = gpu::clients(pid);
        entry.gpu = gpu::process(&drm, then, seconds).map(|used| (used.busiest, used.memory));
        clients.extend(gpu::keyed(drm));
        tasks.push(entry);
    }
    let gpus = gpu::loads(&clients, then, seconds);
    Reading {
        cpu: cpu_ticks(&stat),
        load: load(&fs::read_to_string("/proc/loadavg").unwrap_or_default()),
        memory: memory(&fs::read_to_string("/proc/meminfo").unwrap_or_default(), fs::read_to_string("/proc/pressure/memory").ok().as_deref()),
        disk: disk_counters(&fs::read_to_string("/proc/diskstats").unwrap_or_default(), &whole_disks()),
        network: network_counters(&fs::read_to_string("/proc/net/dev").unwrap_or_default()),
        power: power(Path::new("/sys/class/power_supply")),
        tasks,
        gpus,
        carry: clients,
    }
}

pub(super) fn owner(pid: i32) -> Option<u32> {
    fs::metadata(format!("/proc/{pid}")).ok().map(|m| m.uid())
}

fn pids() -> Vec<i32> {
    let Ok(entries) = fs::read_dir("/proc") else { return Vec::new() };
    entries.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect()
}

fn task(pid: i32, page: u64, ticks_per_second: f64, boot: u64, me: u32, users: &HashMap<u32, String>) -> Option<Task> {
    let dir = format!("/proc/{pid}");
    let uid = fs::metadata(&dir).ok()?.uid();
    let stat = parse_stat(&fs::read_to_string(format!("{dir}/stat")).ok()?)?;
    let argv = argv(&fs::read(format!("{dir}/cmdline")).unwrap_or_default());
    let io = fs::read_to_string(format!("{dir}/io")).ok().and_then(|text| io_counters(&text));
    let value = json!({
        "pid": stat.pid,
        "parent": stat.parent,
        "name": display_name(&stat.name, &argv),
        "command": command_line(&argv),
        "user": users.get(&uid).cloned().unwrap_or_else(|| uid.to_string()),
        "uid": uid,
        "own": uid == me,
        "state": state_name(stat.state),
        "threads": stat.threads,
        "cpuTime": round(stat.ticks as f64 / ticks_per_second),
        "memory": stat.pages * page,
        "started": started_ms(boot, stat.started, ticks_per_second),
    });
    let cpu_ns = (stat.ticks as f64 / ticks_per_second * NANOS) as u64;
    Some(Task { value, ticks: Some(TaskTicks { started: stat.started, cpu_ns, io }), gpu: None })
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

pub(super) fn details(pid: i32) -> Option<Details> {
    let dir = format!("/proc/{pid}");
    let uid = fs::metadata(&dir).ok()?.uid();
    let stat = parse_stat(&fs::read_to_string(format!("{dir}/stat")).ok()?)?;
    let ticks_per_second = rustix::param::clock_ticks_per_second().max(1) as f64;
    let boot = boot_time(&fs::read_to_string("/proc/stat").unwrap_or_default());
    let users = users(&fs::read_to_string("/etc/passwd").unwrap_or_default());
    let argv = argv(&fs::read(format!("{dir}/cmdline")).unwrap_or_default());
    let link = |name: &str| fs::read_link(format!("{dir}/{name}")).ok().map(|p| p.display().to_string());
    let (files, more_files) = match fs::read_dir(format!("{dir}/fd")) {
        Ok(entries) => {
            let mut fds: Vec<u32> = entries.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect();
            fds.sort_unstable();
            let more = fds.len().saturating_sub(FILES_SHOWN);
            let files: Vec<String> = fds.into_iter().take(FILES_SHOWN).filter_map(|fd| link(&format!("fd/{fd}"))).collect();
            (Some(files), more)
        }
        Err(_) => (None, 0),
    };
    Some(Details {
        pid: stat.pid,
        parent: stat.parent,
        name: display_name(&stat.name, &argv),
        user: users.get(&uid).cloned().unwrap_or_else(|| uid.to_string()),
        uid,
        command: argv,
        executable: link("exe"),
        cwd: link("cwd"),
        started: started_ms(boot, stat.started, ticks_per_second),
        files,
        more_files,
    })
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
    fn proc_stat_cpu_lines_become_ticks() {
        let then = cpu_ticks("cpu  100 0 50 800 50 0 0 0 0 0\ncpu0 100 0 50 800 50 0 0 0 0 0\n");
        assert_eq!(then.len(), 2);
        assert_eq!(then[0], CpuTicks { user: 100, system: 50, idle: 850, total: 1000 });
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
}
