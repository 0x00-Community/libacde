use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::mem::{MaybeUninit, offset_of, size_of};
use std::sync::OnceLock;

use serde_json::{Value, json};

use super::super::iokit;
use super::{CpuTicks, Details, DiskCounters, FILES_SHOWN, Reading, Task, TaskTicks, command_line, display_name, round};

#[derive(Default)]
pub(super) struct Carry {
    names: HashMap<(i32, u64), Named>,
    users: HashMap<u32, String>,
}

#[derive(Clone)]
struct Named {
    name: String,
    command: String,
}

#[repr(C)]
struct KinfoProc {
    start: libc::timeval,
    _before_stat: [u8; 20],
    stat: c_char,
    _before_pid: [u8; 3],
    pid: libc::pid_t,
    _before_comm: [u8; 199],
    comm: [c_char; 17],
    _before_uid: [u8; 160],
    uid: libc::uid_t,
    _before_ppid: [u8; 136],
    ppid: libc::pid_t,
    _rest: [u8; 84],
}

const _: () = {
    assert!(size_of::<KinfoProc>() == 648);
    assert!(offset_of!(KinfoProc, stat) == 36);
    assert!(offset_of!(KinfoProc, pid) == 40);
    assert!(offset_of!(KinfoProc, comm) == 243);
    assert!(offset_of!(KinfoProc, uid) == 420);
    assert!(offset_of!(KinfoProc, ppid) == 560);
};

#[repr(C)]
struct VnodeFdInfoWithPath {
    file: [u8; 24],
    path: libc::vnode_info_path,
}

const _: () = assert!(size_of::<VnodeFdInfoWithPath>() == 1200);

const PROC_PIDFDVNODEPATHINFO: c_int = 2;
const SIDL: c_char = 1;
const SSTOP: c_char = 4;
const SZOMB: c_char = 5;

impl KinfoProc {
    fn started_us(&self) -> u64 {
        self.start.tv_sec as u64 * 1_000_000 + self.start.tv_usec as u64
    }

    fn started_ms(&self) -> u64 {
        self.started_us() / 1000
    }

    fn comm(&self) -> String {
        c_text(&self.comm)
    }
}

fn c_text(raw: &[c_char]) -> String {
    let bytes: Vec<u8> = raw.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

fn sysctl_bytes(mib: &mut [c_int]) -> Option<Vec<u8>> {
    for _ in 0..4 {
        let mut size = 0usize;
        if unsafe { libc::sysctl(mib.as_mut_ptr(), mib.len() as u32, std::ptr::null_mut(), &mut size, std::ptr::null_mut(), 0) } != 0 {
            return None;
        }
        size += size / 8 + 4096;
        let mut buffer = vec![0u8; size];
        if unsafe { libc::sysctl(mib.as_mut_ptr(), mib.len() as u32, buffer.as_mut_ptr().cast(), &mut size, std::ptr::null_mut(), 0) } == 0 {
            buffer.truncate(size);
            return Some(buffer);
        }
        if std::io::Error::last_os_error().raw_os_error() != Some(libc::ENOMEM) {
            return None;
        }
    }
    None
}

fn sysctl_value<T: Copy>(name: &CStr) -> Option<T> {
    let mut value = MaybeUninit::<T>::uninit();
    let mut size = size_of::<T>();
    let ok = unsafe { libc::sysctlbyname(name.as_ptr(), value.as_mut_ptr().cast(), &mut size, std::ptr::null_mut(), 0) } == 0;
    (ok && size == size_of::<T>()).then(|| unsafe { value.assume_init() })
}

fn kinfo_all() -> Vec<KinfoProc> {
    let Some(bytes) = sysctl_bytes(&mut [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_ALL, 0]) else { return Vec::new() };
    bytes.as_chunks::<{ size_of::<KinfoProc>() }>().0.iter().map(|chunk| unsafe { std::ptr::read_unaligned(chunk.as_ptr().cast::<KinfoProc>()) }).collect()
}

fn kinfo(pid: i32) -> Option<KinfoProc> {
    let bytes = sysctl_bytes(&mut [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_PID, pid])?;
    (bytes.len() >= size_of::<KinfoProc>()).then(|| unsafe { std::ptr::read_unaligned(bytes.as_ptr().cast::<KinfoProc>()) })
}

fn pid_info<T>(pid: i32, flavor: c_int, arg: u64) -> Option<T> {
    let mut value = MaybeUninit::<T>::zeroed();
    let size = size_of::<T>() as c_int;
    let got = unsafe { libc::proc_pidinfo(pid, flavor, arg, value.as_mut_ptr().cast(), size) };
    (got == size).then(|| unsafe { value.assume_init() })
}

fn rusage(pid: i32) -> Option<libc::rusage_info_v4> {
    let mut value = MaybeUninit::<libc::rusage_info_v4>::zeroed();
    let ok = unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, value.as_mut_ptr().cast()) } == 0;
    ok.then(|| unsafe { value.assume_init() })
}

fn timebase() -> (u64, u64) {
    static TIMEBASE: OnceLock<(u64, u64)> = OnceLock::new();
    *TIMEBASE.get_or_init(|| {
        let mut info = mach2::mach_time::mach_timebase_info { numer: 0, denom: 0 };
        unsafe { mach2::mach_time::mach_timebase_info(&mut info) };
        if info.numer == 0 || info.denom == 0 { (1, 1) } else { (u64::from(info.numer), u64::from(info.denom)) }
    })
}

fn mach_ns(ticks: u64) -> u64 {
    let (numer, denom) = timebase();
    (u128::from(ticks) * u128::from(numer) / u128::from(denom)) as u64
}

fn argv(pid: i32) -> Option<Vec<String>> {
    let bytes = sysctl_bytes(&mut [libc::CTL_KERN, libc::KERN_PROCARGS2, pid])?;
    parse_procargs(&bytes)
}

fn parse_procargs(bytes: &[u8]) -> Option<Vec<String>> {
    let argc = usize::try_from(i32::from_ne_bytes(bytes.get(..4)?.try_into().ok()?)).ok()?;
    let rest = bytes.get(4..)?;
    let exec_end = rest.iter().position(|b| *b == 0)?;
    let args_start = exec_end + rest[exec_end..].iter().position(|b| *b != 0)?;
    let args: Vec<String> = rest[args_start..].split(|b| *b == 0).take(argc).map(|part| String::from_utf8_lossy(part).into_owned()).collect();
    (args.len() == argc && argc > 0).then_some(args)
}

fn executable(pid: i32) -> Option<String> {
    let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let length = unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    (length > 0).then(|| String::from_utf8_lossy(&buffer[..length as usize]).into_owned())
}

fn user_name(uid: u32) -> String {
    let mut buffer = vec![0 as c_char; 4096];
    let mut entry = MaybeUninit::<libc::passwd>::zeroed();
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    let ok = unsafe { libc::getpwuid_r(uid, entry.as_mut_ptr(), buffer.as_mut_ptr(), buffer.len(), &mut found) } == 0;
    if ok && !found.is_null() {
        let name = unsafe { CStr::from_ptr((*found).pw_name) };
        return name.to_string_lossy().into_owned();
    }
    uid.to_string()
}

fn state_name(stat: c_char, running_threads: Option<i32>) -> &'static str {
    match (stat, running_threads) {
        (SZOMB, _) => "zombie",
        (SSTOP, _) => "stopped",
        (SIDL, _) => "idle",
        (_, Some(running)) if running > 0 => "running",
        (_, Some(_)) => "sleeping",
        (_, None) => "other",
    }
}

fn named(pid: i32, comm: &str) -> Named {
    match argv(pid) {
        Some(args) => Named { name: display_name(comm, &args), command: command_line(&args) },
        None => match executable(pid) {
            Some(path) => Named { name: display_name(comm, std::slice::from_ref(&path)), command: path },
            None => Named { name: comm.to_owned(), command: String::new() },
        },
    }
}

pub(super) fn read(then: Option<&Carry>, _seconds: Option<f64>) -> Reading {
    let me = rustix::process::getuid().as_raw();
    let mut carry = Carry { names: HashMap::new(), users: then.map(|c| c.users.clone()).unwrap_or_default() };
    let mut tasks = Vec::new();
    for proc in kinfo_all() {
        let pid = proc.pid;
        if pid <= 0 {
            continue;
        }
        let key = (pid, proc.started_us());
        let named = then.and_then(|c| c.names.get(&key)).cloned().unwrap_or_else(|| named(pid, &proc.comm()));
        let user = carry.users.entry(proc.uid).or_insert_with(|| user_name(proc.uid)).clone();
        let info = pid_info::<libc::proc_taskinfo>(pid, libc::PROC_PIDTASKINFO, 0);
        let usage = rusage(pid);
        let cpu_ns = info.map(|t| mach_ns(t.pti_total_user + t.pti_total_system));
        let memory = usage.map(|u| u.ri_phys_footprint).filter(|m| *m > 0).or(info.map(|t| t.pti_resident_size));
        let value = json!({
            "pid": pid,
            "parent": proc.ppid,
            "name": named.name,
            "command": named.command,
            "user": user,
            "uid": proc.uid,
            "own": proc.uid == me,
            "state": state_name(proc.stat, info.map(|t| t.pti_numrunning)),
            "threads": info.map(|t| t.pti_threadnum),
            "cpuTime": cpu_ns.map(|ns| round(ns as f64 / super::NANOS)),
            "memory": memory,
            "started": proc.started_ms(),
        });
        let io = usage.map(|u| (u.ri_diskio_bytesread, u.ri_diskio_byteswritten));
        let ticks = cpu_ns.map(|cpu_ns| TaskTicks { started: proc.started_us(), cpu_ns, io });
        carry.names.insert(key, named);
        tasks.push(Task { value, ticks, gpu: None });
    }
    Reading {
        cpu: cpu_ticks(),
        load: load(),
        memory: memory(),
        disk: disk_counters(),
        network: network_counters(),
        power: power(),
        tasks,
        gpus: Vec::new(),
        carry,
    }
}

pub(super) fn owner(pid: i32) -> Option<u32> {
    kinfo(pid).filter(|p| p.pid == pid).map(|p| p.uid)
}

fn cpu_ticks() -> Vec<CpuTicks> {
    let mut count: libc::natural_t = 0;
    let mut info: libc::processor_info_array_t = std::ptr::null_mut();
    let mut info_count: libc::mach_msg_type_number_t = 0;
    let host = unsafe { mach2::mach_init::mach_host_self() };
    if unsafe { libc::host_processor_info(host, libc::PROCESSOR_CPU_LOAD_INFO, &mut count, &mut info, &mut info_count) } != libc::KERN_SUCCESS {
        return Vec::new();
    }
    let states = libc::CPU_STATE_MAX as usize;
    let raw = unsafe { std::slice::from_raw_parts(info.cast::<u32>(), info_count as usize) };
    let cores: Vec<CpuTicks> = raw
        .chunks_exact(states)
        .take(count as usize)
        .map(|tick| {
            let at = |state: c_int| u64::from(tick[state as usize]);
            let (user, system, idle, nice) = (at(libc::CPU_STATE_USER), at(libc::CPU_STATE_SYSTEM), at(libc::CPU_STATE_IDLE), at(libc::CPU_STATE_NICE));
            CpuTicks { user: user + nice, system, idle, total: user + system + idle + nice }
        })
        .collect();
    unsafe {
        mach2::vm::mach_vm_deallocate(mach2::traps::mach_task_self(), info as u64, u64::from(info_count) * size_of::<libc::integer_t>() as u64);
    }
    let total = cores.iter().fold(CpuTicks::default(), |sum, c| CpuTicks {
        user: sum.user + c.user,
        system: sum.system + c.system,
        idle: sum.idle + c.idle,
        total: sum.total + c.total,
    });
    std::iter::once(total).chain(cores).collect()
}

fn load() -> [f64; 3] {
    let mut values = [0.0f64; 3];
    let got = unsafe { libc::getloadavg(values.as_mut_ptr(), 3) };
    if got == 3 { values.map(|v| (v * 100.0).round() / 100.0) } else { [0.0; 3] }
}

fn memory() -> Value {
    let total: u64 = sysctl_value(c"hw.memsize").unwrap_or(0);
    let swap: Option<libc::xsw_usage> = sysctl_value(c"vm.swapusage");
    let page = rustix::param::page_size() as u64;
    let mut stats = MaybeUninit::<libc::vm_statistics64>::zeroed();
    let mut count = libc::HOST_VM_INFO64_COUNT;
    let host = unsafe { mach2::mach_init::mach_host_self() };
    let ok = unsafe { libc::host_statistics64(host, libc::HOST_VM_INFO64, stats.as_mut_ptr().cast(), &mut count) } == libc::KERN_SUCCESS;
    let (used, cached) = if ok {
        let stats = unsafe { stats.assume_init() };
        let pages = |n: u64| n * page;
        let app = pages(u64::from(stats.internal_page_count).saturating_sub(u64::from(stats.purgeable_count)));
        let used = app + pages(u64::from(stats.wire_count)) + pages(u64::from(stats.compressor_page_count));
        (used.min(total), pages(u64::from(stats.external_page_count) + u64::from(stats.purgeable_count)))
    } else {
        (0, 0)
    };
    json!({
        "total": total,
        "used": used,
        "available": total.saturating_sub(used),
        "cached": cached,
        "swapTotal": swap.map_or(0, |s| s.xsu_total),
        "swapUsed": swap.map_or(0, |s| s.xsu_used),
        "pressure": Value::Null,
    })
}

fn disk_counters() -> DiskCounters {
    let mut sum = DiskCounters::default();
    iokit::each_service(c"IOBlockStorageDriver", |driver| {
        let Some(stats) = iokit::child(driver, "Statistics") else { return };
        let at = |key: &str| iokit::number(&stats, key).and_then(|n| u64::try_from(n).ok()).unwrap_or(0);
        sum.read += at("Bytes (Read)");
        sum.written += at("Bytes (Write)");
        sum.reads += at("Operations (Read)");
        sum.writes += at("Operations (Write)");
    });
    sum
}

fn network_counters() -> Vec<(String, (u64, u64))> {
    let Some(bytes) = sysctl_bytes(&mut [libc::CTL_NET, libc::PF_ROUTE, 0, 0, libc::NET_RT_IFLIST2, 0]) else { return Vec::new() };
    let mut found = Vec::new();
    let mut at = 0usize;
    while at + size_of::<libc::if_msghdr>() <= bytes.len() {
        let header = unsafe { std::ptr::read_unaligned(bytes[at..].as_ptr().cast::<libc::if_msghdr>()) };
        let length = usize::from(header.ifm_msglen);
        if length == 0 {
            break;
        }
        if c_int::from(header.ifm_type) == libc::RTM_IFINFO2 && at + size_of::<libc::if_msghdr2>() <= bytes.len() {
            let info = unsafe { std::ptr::read_unaligned(bytes[at..].as_ptr().cast::<libc::if_msghdr2>()) };
            let flags = info.ifm_flags;
            let index = info.ifm_index;
            let data = info.ifm_data;
            let live = flags & libc::IFF_UP != 0 && flags & libc::IFF_RUNNING != 0 && flags & libc::IFF_LOOPBACK == 0;
            if live
                && data.ifi_ibytes + data.ifi_obytes > 0
                && let Some(name) = interface_name(u32::from(index))
            {
                found.push((name, (data.ifi_ibytes, data.ifi_obytes)));
            }
        }
        at += length;
    }
    found
}

fn interface_name(index: u32) -> Option<String> {
    let mut buffer = [0 as c_char; libc::IF_NAMESIZE];
    let name = unsafe { libc::if_indextoname(index, buffer.as_mut_ptr()) };
    (!name.is_null()).then(|| c_text(&buffer))
}

fn power() -> Value {
    match iokit::battery() {
        Some(battery) => json!({
            "watts": round(battery.watts.unwrap_or(0.0)),
            "charging": battery.charging,
            "percent": round(battery.percent),
        }),
        None => Value::Null,
    }
}

pub(super) fn details(pid: i32) -> Option<Details> {
    let proc = kinfo(pid).filter(|p| p.pid == pid)?;
    let path = executable(pid);
    let command = argv(pid).unwrap_or_else(|| path.iter().cloned().collect());
    let cwd = pid_info::<libc::proc_vnodepathinfo>(pid, libc::PROC_PIDVNODEPATHINFO, 0).map(|info| vnode_path(&info.pvi_cdir)).filter(|p| !p.is_empty());
    let (files, more_files) = match open_files(pid) {
        Some(fds) => {
            let more = fds.len().saturating_sub(FILES_SHOWN);
            (Some(fds.into_iter().take(FILES_SHOWN).filter_map(|fd| describe_fd(pid, fd)).collect()), more)
        }
        None => (None, 0),
    };
    Some(Details {
        pid,
        parent: proc.ppid,
        name: display_name(&proc.comm(), &command),
        user: user_name(proc.uid),
        uid: proc.uid,
        command,
        executable: path,
        cwd,
        started: proc.started_ms(),
        files,
        more_files,
    })
}

fn vnode_path(info: &libc::vnode_info_path) -> String {
    let flat: &[c_char] = unsafe { std::slice::from_raw_parts(info.vip_path.as_ptr().cast::<c_char>(), libc::MAXPATHLEN as usize) };
    c_text(flat)
}

fn open_files(pid: i32) -> Option<Vec<libc::proc_fdinfo>> {
    let wanted = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
    if wanted <= 0 {
        return None;
    }
    let room = wanted as usize / size_of::<libc::proc_fdinfo>() + 32;
    let mut fds: Vec<libc::proc_fdinfo> = Vec::with_capacity(room);
    let bytes = (room * size_of::<libc::proc_fdinfo>()) as c_int;
    let got = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, fds.as_mut_ptr().cast::<c_void>(), bytes) };
    if got <= 0 {
        return None;
    }
    unsafe { fds.set_len(got as usize / size_of::<libc::proc_fdinfo>()) };
    fds.sort_unstable_by_key(|fd| fd.proc_fd);
    Some(fds)
}

fn describe_fd(pid: i32, fd: libc::proc_fdinfo) -> Option<String> {
    let kind = match fd.proc_fdtype as c_int {
        libc::PROX_FDTYPE_VNODE => {
            let mut info = MaybeUninit::<VnodeFdInfoWithPath>::zeroed();
            let size = size_of::<VnodeFdInfoWithPath>() as c_int;
            let got = unsafe { libc::proc_pidfdinfo(pid, fd.proc_fd, PROC_PIDFDVNODEPATHINFO, info.as_mut_ptr().cast(), size) };
            if got != size {
                return None;
            }
            let path = vnode_path(&unsafe { info.assume_init() }.path);
            return (!path.is_empty()).then_some(path);
        }
        libc::PROX_FDTYPE_SOCKET => "socket",
        libc::PROX_FDTYPE_PIPE => "pipe",
        libc::PROX_FDTYPE_KQUEUE => "kqueue",
        libc::PROX_FDTYPE_PSHM => "shm",
        libc::PROX_FDTYPE_PSEM => "semaphore",
        libc::PROX_FDTYPE_FSEVENTS => "fsevents",
        libc::PROX_FDTYPE_ATALK => "appletalk",
        _ => "other",
    };
    Some(format!("{kind}:[{}]", fd.proc_fd))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procargs_give_the_arguments_after_the_executable_path() {
        let mut raw = 2i32.to_ne_bytes().to_vec();
        raw.extend_from_slice(b"/bin/sleep\0\0\0\0sleep\x0030\0PATH=/bin\0");
        assert_eq!(parse_procargs(&raw), Some(vec!["sleep".to_owned(), "30".to_owned()]));
        assert_eq!(parse_procargs(&[1, 0]), None);
        let mut empty = 3i32.to_ne_bytes().to_vec();
        empty.extend_from_slice(b"/bin/echo\0\0\0echo\0\0x\0TOKEN=secret\0");
        assert_eq!(parse_procargs(&empty), Some(vec!["echo".to_owned(), String::new(), "x".to_owned()]));
    }

    #[test]
    fn every_process_is_listed_even_when_its_counters_are_closed() {
        let mut ps = std::process::Command::new("ps").args(["-A", "-o", "pid="]).output().unwrap();
        ps.stdout.retain(|b| *b != b' ');
        let listed: std::collections::HashSet<i32> = kinfo_all().iter().map(|p| p.pid).collect();
        let shown: Vec<i32> = String::from_utf8_lossy(&ps.stdout).lines().filter_map(|l| l.trim().parse().ok()).collect();
        let missing = shown.iter().filter(|pid| !listed.contains(pid)).count();
        assert!(missing * 50 <= shown.len(), "{missing} of {} processes missing", shown.len());
        let reading = read(None, None);
        let launchd = reading.tasks.iter().find(|t| t.value["pid"] == 1).expect("launchd is listed");
        assert_eq!(launchd.value["user"], "root");
        assert!(launchd.value["started"].as_u64().is_some_and(|s| s > 0));
    }

    #[test]
    fn cpu_ticks_have_a_total_and_one_row_per_core() {
        let ticks = cpu_ticks();
        assert_eq!(ticks.len(), std::thread::available_parallelism().unwrap().get() + 1);
        assert_eq!(ticks[0].total, ticks[1..].iter().map(|c| c.total).sum::<u64>());
    }

    #[test]
    fn memory_and_network_are_read() {
        let memory = memory();
        let total = memory["total"].as_u64().unwrap();
        let used = memory["used"].as_u64().unwrap();
        assert!(total > 0 && used > 0 && used <= total, "{memory}");
        assert!(network_counters().iter().all(|(name, _)| !name.starts_with("lo")));
    }

    #[test]
    fn this_process_lists_its_open_files_and_its_directory() {
        let me = std::process::id() as i32;
        let file = std::fs::File::open("/etc/hosts").unwrap();
        let details = details(me).unwrap();
        drop(file);
        let files = details.files.unwrap();
        assert!(files.iter().any(|f| f.ends_with("/hosts")), "{files:?}");
        assert_eq!(details.cwd.as_deref(), std::env::current_dir().unwrap().to_str());
    }
}
