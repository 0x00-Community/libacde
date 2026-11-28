use acde::render::Options;

use crate::common::Doc;

const CSS: &str = "
    html, body { height: 100%; margin: 0; }
    .list { position: absolute; left: 200px; top: 0; width: 100px; height: 100px; overflow: scroll; }
    .item { height: 50px; }
";

fn div(doc: &Doc, parent: u32, class: &str) -> u32 {
    let id = doc.create_element("div").unwrap();
    doc.set_attribute(id, "class", class).unwrap();
    doc.append_child(parent, id).unwrap();
    id
}

#[cfg(target_os = "linux")]
fn resident_bytes() -> Option<u64> {
    let statm = std::fs::read_to_string("/proc/self/statm").unwrap();
    Some(statm.split_whitespace().nth(1).unwrap().parse::<u64>().unwrap() * 4096)
}

#[cfg(target_os = "macos")]
fn resident_bytes() -> Option<u64> {
    #[repr(C, packed(4))]
    #[derive(Default)]
    struct MachTaskBasicInfo {
        virtual_size: u64,
        resident_size: u64,
        resident_size_max: u64,
        user_time: [i32; 2],
        system_time: [i32; 2],
        policy: i32,
        suspend_count: i32,
    }
    unsafe extern "C" {
        static mach_task_self_: u32;
        fn task_info(task: u32, flavor: i32, info: *mut MachTaskBasicInfo, count: *mut u32) -> i32;
    }
    const MACH_TASK_BASIC_INFO: i32 = 20;
    let mut info = MachTaskBasicInfo::default();
    let mut count = (size_of::<MachTaskBasicInfo>() / size_of::<u32>()) as u32;
    let status = unsafe { task_info(mach_task_self_, MACH_TASK_BASIC_INFO, &mut info, &mut count) };
    assert_eq!(status, 0, "task_info failed with {status}");
    Some(info.resident_size)
}

#[cfg(windows)]
fn resident_bytes() -> Option<u64> {
    #[repr(C)]
    #[derive(Default)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, counters: *mut ProcessMemoryCounters, cb: u32) -> i32;
    }
    let mut counters = ProcessMemoryCounters { cb: size_of::<ProcessMemoryCounters>() as u32, ..Default::default() };
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
    assert_ne!(ok, 0, "GetProcessMemoryInfo failed: {}", std::io::Error::last_os_error());
    Some(counters.working_set_size as u64)
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn resident_bytes() -> Option<u64> {
    None
}

#[test]
fn release_keeps_memory_flat() {
    if resident_bytes().is_none() {
        eprintln!("skipped: no resident memory reading on this platform");
        return;
    }
    let rss = || resident_bytes().unwrap();
    let doc = Doc::new(800, 600, 2.0, &Options::default()).unwrap();
    doc.add_stylesheet(CSS).unwrap();
    let body = doc.create_element("body").unwrap();
    doc.append_child(0, body).unwrap();
    let round = || {
        let root = div(&doc, body, "list");
        (0..49).for_each(|_| _ = div(&doc, root, "item"));
        doc.rect(root).unwrap();
        doc.remove(root).unwrap();
        doc.release(root).unwrap();
    };
    (0..200).for_each(|_| round());
    let before = rss();
    (0..2000).for_each(|_| round());
    let grown = rss().saturating_sub(before);
    eprintln!("rss grew {} KiB over 2000 rounds (100k nodes)", grown / 1024);
    assert!(grown < 16 << 20, "rss grew {grown} bytes");
}
