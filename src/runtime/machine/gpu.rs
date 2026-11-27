use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use super::processes::round;

#[derive(Clone, Debug, PartialEq)]
pub struct Client {
    card: String,
    id: u64,
    engines: Vec<Engine>,
    memory: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct Engine {
    name: String,
    nanoseconds: Option<u64>,
    cycles: Option<u64>,
    total_cycles: Option<u64>,
    capacity: u64,
}

pub type Clients = HashMap<(String, u64), Client>;

pub struct ProcessGpu {
    pub busiest: f64,
    pub memory: u64,
}

impl Client {
    fn key(&self) -> (String, u64) {
        (self.card.clone(), self.id)
    }

    fn engine(&mut self, name: &str) -> &mut Engine {
        if let Some(at) = self.engines.iter().position(|e| e.name == name) {
            return &mut self.engines[at];
        }
        self.engines.push(Engine { name: name.to_owned(), nanoseconds: None, cycles: None, total_cycles: None, capacity: 1 });
        self.engines.last_mut().expect("just pushed")
    }

    fn busy_since(&self, then: Option<&Client>, seconds: Option<f64>) -> impl Iterator<Item = (&str, f64)> {
        self.engines.iter().map(move |now| {
            let old = then.and_then(|t| t.engines.iter().find(|e| e.name == now.name));
            (now.name.as_str(), old.zip(seconds).map_or(0.0, |(old, seconds)| now.busy_since(old, seconds)))
        })
    }
}

impl Engine {
    fn busy_since(&self, then: &Engine, seconds: f64) -> f64 {
        let delta = |now: Option<u64>, then: Option<u64>| Some(now?.checked_sub(then?)? as f64);
        let share = match (delta(self.cycles, then.cycles), delta(self.total_cycles, then.total_cycles)) {
            (Some(cycles), Some(total)) if total > 0.0 => cycles / total,
            _ => delta(self.nanoseconds, then.nanoseconds).map_or(0.0, |ns| ns / (seconds * 1e9)),
        };
        (share * 100.0 / self.capacity.max(1) as f64).clamp(0.0, 100.0)
    }
}

pub fn parse_fdinfo(text: &str) -> Option<Client> {
    let (mut pdev, mut driver, mut id) = (None, None, None);
    let mut client = Client { card: String::new(), id: 0, engines: Vec::new(), memory: 0 };
    let mut regions: [BTreeMap<&str, u64>; 3] = Default::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else { continue };
        let (key, value) = (key.trim(), value.trim());
        let number = || value.split_whitespace().next()?.parse::<u64>().ok();
        match key {
            "drm-pdev" => pdev = Some(value.to_owned()),
            "drm-driver" => driver = Some(value.to_owned()),
            "drm-client-id" => id = number(),
            _ => {
                if let Some(name) = key.strip_prefix("drm-engine-capacity-") {
                    client.engine(name).capacity = number().unwrap_or(1);
                } else if let Some(name) = key.strip_prefix("drm-engine-") {
                    client.engine(name).nanoseconds = number();
                } else if let Some(name) = key.strip_prefix("drm-total-cycles-") {
                    client.engine(name).total_cycles = number();
                } else if let Some(name) = key.strip_prefix("drm-cycles-") {
                    client.engine(name).cycles = number();
                } else if let Some(((at, region), bytes)) = memory_key(key).zip(size(value)) {
                    regions[at].insert(region, bytes);
                }
            }
        }
    }
    client.card = pdev.or(driver)?;
    client.id = id?;
    client.memory = regions.iter().find(|r| !r.is_empty()).map_or(0, |r| r.values().sum());
    Some(client)
}

fn memory_key(key: &str) -> Option<(usize, &str)> {
    ["drm-resident-", "drm-memory-", "drm-total-"].iter().enumerate().find_map(|(at, prefix)| Some((at, key.strip_prefix(prefix)?)))
}

fn size(value: &str) -> Option<u64> {
    let mut parts = value.split_whitespace();
    let number: u64 = parts.next()?.parse().ok()?;
    let unit = match parts.next() {
        None => 1,
        Some("KiB") => 1 << 10,
        Some("MiB") => 1 << 20,
        Some("GiB") => 1 << 30,
        Some(_) => return None,
    };
    Some(number * unit)
}

pub fn clients(pid: i32) -> Vec<Client> {
    let Ok(fds) = fs::read_dir(format!("/proc/{pid}/fd")) else { return Vec::new() };
    let mut found: Vec<Client> = Vec::new();
    for fd in fds.flatten() {
        if !fs::read_link(fd.path()).is_ok_and(|target| target.starts_with("/dev/dri/")) {
            continue;
        }
        let info = fs::read_to_string(format!("/proc/{pid}/fdinfo/{}", fd.file_name().to_string_lossy()));
        if let Some(client) = info.ok().as_deref().and_then(parse_fdinfo).filter(|c| found.iter().all(|f| f.key() != c.key())) {
            found.push(client);
        }
    }
    found
}

fn engines<'a>(clients: impl Iterator<Item = &'a Client>, then: Option<&Clients>, seconds: Option<f64>) -> BTreeMap<String, f64> {
    let mut sum = BTreeMap::new();
    for client in clients {
        for (name, busy) in client.busy_since(then.and_then(|t| t.get(&client.key())), seconds) {
            *sum.entry(name.to_owned()).or_insert(0.0) += busy;
        }
    }
    sum.into_iter().map(|(name, busy)| (name, round(busy.min(100.0)))).collect()
}

fn busiest(engines: &BTreeMap<String, f64>) -> f64 {
    engines.values().copied().fold(0.0, f64::max)
}

pub fn process(clients: &[Client], then: Option<&Clients>, seconds: Option<f64>) -> Option<ProcessGpu> {
    (!clients.is_empty()).then(|| ProcessGpu { busiest: busiest(&engines(clients.iter(), then, seconds)), memory: clients.iter().map(|c| c.memory).sum() })
}

struct Card {
    slot: String,
    driver: String,
    memory: Option<(u64, u64)>,
}

fn cards(root: &Path) -> Vec<Card> {
    let Ok(entries) = fs::read_dir(root) else { return Vec::new() };
    let mut named: Vec<(u32, std::path::PathBuf)> =
        entries.flatten().filter_map(|e| Some((e.file_name().to_str()?.strip_prefix("card")?.parse().ok()?, e.path().join("device")))).collect();
    named.sort();
    named
        .into_iter()
        .filter_map(|(_, device)| {
            let name = |link: &Path| Some(fs::canonicalize(link).ok()?.file_name()?.to_str()?.to_owned());
            let read = |file: &str| fs::read_to_string(device.join(file)).ok()?.trim().parse::<u64>().ok();
            let memory = read("mem_info_vram_used").zip(read("mem_info_vram_total"));
            Some(Card { slot: name(&device)?, driver: name(&device.join("driver"))?, memory })
        })
        .collect()
}

pub fn loads(now: &Clients, then: Option<&Clients>, seconds: Option<f64>) -> Vec<Value> {
    cards(Path::new("/sys/class/drm"))
        .into_iter()
        .filter_map(|card| {
            let mut mine = now.values().filter(|c| c.card == card.slot || c.card == card.driver).peekable();
            let seen = mine.peek().is_some();
            let engines = engines(mine, then, seconds);
            (seen || card.memory.is_some()).then(|| {
                json!({
                    "id": card.slot,
                    "driver": card.driver,
                    "usage": seen.then(|| busiest(&engines)),
                    "engines": engines,
                    "memory": card.memory.map(|(used, total)| json!({ "used": used, "total": total })),
                })
            })
        })
        .collect()
}

pub fn keyed(clients: Vec<Client>) -> impl Iterator<Item = ((String, u64), Client)> {
    clients.into_iter().map(|c| (c.key(), c))
}

#[cfg(test)]
mod tests {
    use super::*;

    const AMDGPU: &str = concat!(
        "pos:\t0\nflags:\t02100002\nmnt_id:\t26\nino:\t1066\ndrm-driver:\tamdgpu\ndrm-client-id:\t42\ndrm-pdev:\t0000:03:00.0\n",
        "drm-engine-gfx:\t2000000000 ns\ndrm-engine-dec:\t0 ns\ndrm-memory-vram:\t4096 KiB\ndrm-memory-gtt:\t1024 KiB\ndrm-memory-cpu:\t0 KiB\n",
    );
    const XE: &str = concat!(
        "drm-driver:\txe\ndrm-client-id:\t7\ndrm-pdev:\t0000:00:02.0\ndrm-total-system:\t8 MiB\ndrm-resident-system:\t6 MiB\n",
        "drm-resident-vram0:\t2 MiB\ndrm-cycles-rcs:\t500\ndrm-total-cycles-rcs:\t1000\ndrm-engine-capacity-ccs:\t2\ndrm-cycles-ccs:\t0\n",
        "drm-total-cycles-ccs:\t1000\n",
    );

    fn later(text: &str, from: &str, to: &str) -> Client {
        parse_fdinfo(&text.replace(from, to)).unwrap()
    }

    #[test]
    fn fdinfo_gives_the_card_the_client_the_engines_and_the_memory() {
        let amd = parse_fdinfo(AMDGPU).unwrap();
        assert_eq!((amd.card.as_str(), amd.id, amd.memory), ("0000:03:00.0", 42, 5 * 1024 * 1024));
        assert_eq!(amd.engines.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["gfx", "dec"]);
        let xe = parse_fdinfo(XE).unwrap();
        assert_eq!(xe.memory, 8 * 1024 * 1024, "resident wins over total, summed over regions");
        assert_eq!(xe.engines.iter().find(|e| e.name == "ccs").map(|e| e.capacity), Some(2));
        assert_eq!(parse_fdinfo("drm-driver:\tamdgpu\ndrm-engine-gfx:\t1 ns\n"), None, "no client id");
        assert_eq!(parse_fdinfo("pos:\t0\nflags:\t0\n"), None, "not a DRM file");
        assert_eq!(parse_fdinfo("drm-driver:\tpanfrost\ndrm-client-id:\t3\n").map(|c| c.card), Some("panfrost".into()), "no PCI address: the driver");
        assert_eq!(size("12"), Some(12));
        assert_eq!(size("3 GiB"), Some(3 << 30));
        assert_eq!(size("3 lb"), None);
    }

    #[test]
    fn busy_time_over_the_interval_is_the_engine_usage() {
        let then = parse_fdinfo(AMDGPU).unwrap();
        let now = later(AMDGPU, "2000000000 ns", "2500000000 ns");
        let old: Clients = keyed(vec![then]).collect();
        let usage = engines([&now].into_iter(), Some(&old), Some(1.0));
        assert_eq!(usage.get("gfx"), Some(&50.0));
        assert_eq!(usage.get("dec"), Some(&0.0));
        assert_eq!(engines([&now].into_iter(), Some(&old), None).get("gfx"), Some(&0.0), "no interval yet");
        assert_eq!(engines([&now].into_iter(), None, Some(1.0)).get("gfx"), Some(&0.0), "a new client starts at zero");
    }

    #[test]
    fn cycles_over_total_cycles_divided_by_capacity() {
        let old: Clients = keyed(vec![parse_fdinfo(XE).unwrap()]).collect();
        let text = [("drm-cycles-rcs:\t500", "drm-cycles-rcs:\t1250"), ("drm-cycles-ccs:\t0", "drm-cycles-ccs:\t1000")]
            .into_iter()
            .chain([("drm-total-cycles-rcs:\t1000", "drm-total-cycles-rcs:\t2000"), ("drm-total-cycles-ccs:\t1000", "drm-total-cycles-ccs:\t2000")])
            .fold(XE.to_owned(), |text, (from, to)| text.replace(from, to));
        let now = parse_fdinfo(&text).unwrap();
        let usage = engines([&now].into_iter(), Some(&old), Some(1.0));
        assert_eq!(usage.get("rcs"), Some(&75.0));
        assert_eq!(usage.get("ccs"), Some(&50.0), "1000 of 1000 cycles on one of two engines");
    }

    #[test]
    fn a_process_shows_its_busiest_engine_and_its_memory() {
        let old: Clients = keyed(vec![parse_fdinfo(AMDGPU).unwrap()]).collect();
        let now = later(AMDGPU, "drm-engine-dec:\t0 ns", "drm-engine-dec:\t250000000 ns");
        let gpu = process(&[now], Some(&old), Some(1.0)).unwrap();
        assert_eq!((gpu.busiest, gpu.memory), (25.0, 5 * 1024 * 1024));
        assert!(process(&[], Some(&old), Some(1.0)).is_none(), "no DRM file: no gpu fields");
    }
}
