use std::cell::RefCell;
use std::ffi::OsString;
use std::io::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};

pub const BOUND: u64 = 128 << 20;
pub const MIN_SOURCE: usize = 1024;

const MAGIC: &[u8; 8] = b"acdecc\x00\x01";
const TEMP: &str = ".tmp-";
const STALE_TEMP: Duration = Duration::from_secs(600);
const FLUSH_WAIT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Module,
    Classic,
}

impl Kind {
    fn tag(self) -> u8 {
        match self {
            Kind::Module => b'm',
            Kind::Classic => b'c',
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    name: String,
    kind: Kind,
    url: String,
    engine: String,
    source: [u8; 32],
}

impl Key {
    pub fn new(kind: Kind, url: &str, engine: &str, source: &[u8]) -> Key {
        let mut name = Sha256::new();
        name.update([kind.tag()]);
        name.update((engine.len() as u64).to_le_bytes());
        name.update(engine.as_bytes());
        name.update(url.as_bytes());
        let name = name.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect();
        Key { name, kind, url: url.to_owned(), engine: engine.to_owned(), source: Sha256::digest(source).into() }
    }

    pub fn file_name(&self) -> &str {
        &self.name
    }

    fn header(&self, payload: &[u8]) -> Vec<u8> {
        let mut header = Vec::with_capacity(64 + self.engine.len() + self.url.len());
        header.extend_from_slice(MAGIC);
        header.extend_from_slice(&0u32.to_le_bytes());
        header.push(self.kind.tag());
        header.extend_from_slice(&(self.engine.len() as u32).to_le_bytes());
        header.extend_from_slice(self.engine.as_bytes());
        header.extend_from_slice(&(self.url.len() as u32).to_le_bytes());
        header.extend_from_slice(self.url.as_bytes());
        header.extend_from_slice(&self.source);
        header.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        header.extend_from_slice(&crc32fast::hash(payload).to_le_bytes());
        header.resize(header.len().next_multiple_of(8), 0);
        let len = header.len() as u32;
        header[MAGIC.len()..MAGIC.len() + 4].copy_from_slice(&len.to_le_bytes());
        header
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Unusable {
    Stale,
    Damaged(&'static str),
}

struct Reader<'a> {
    buf: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Unusable> {
        let end = self.at.checked_add(n).filter(|end| *end <= self.buf.len()).ok_or(Unusable::Damaged("the header is cut short"))?;
        let taken = &self.buf[self.at..end];
        self.at = end;
        Ok(taken)
    }

    fn u32(&mut self) -> Result<u32, Unusable> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap_or_default()))
    }

    fn u64(&mut self) -> Result<u64, Unusable> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap_or_default()))
    }
}

fn payload_of(buf: &[u8], key: &Key) -> Result<Range<usize>, Unusable> {
    let mut read = Reader { buf, at: 0 };
    if read.take(MAGIC.len())? != MAGIC {
        return Err(Unusable::Damaged("not a code cache file of this format"));
    }
    let header_len = read.u32()? as usize;
    if header_len % 8 != 0 || header_len > buf.len() {
        return Err(Unusable::Damaged("the header length is wrong"));
    }
    let kind = read.take(1)?[0];
    let engine_len = read.u32()? as usize;
    let engine = read.take(engine_len)?;
    let url_len = read.u32()? as usize;
    let url = read.take(url_len)?;
    let source = read.take(32)?;
    let payload_len = read.u64()?;
    let crc = read.u32()?;
    if read.at > header_len {
        return Err(Unusable::Damaged("the header length is wrong"));
    }
    if kind != key.kind.tag() || engine != key.engine.as_bytes() || url != key.url.as_bytes() || source != key.source {
        return Err(Unusable::Stale);
    }
    if (buf.len() - header_len) as u64 != payload_len {
        return Err(Unusable::Damaged("the payload is cut short or too long"));
    }
    let payload = header_len..buf.len();
    if crc32fast::hash(&buf[payload.clone()]) != crc {
        return Err(Unusable::Damaged("the payload checksum does not match"));
    }
    Ok(payload)
}

pub struct Payload {
    buf: Vec<u8>,
    range: Range<usize>,
}

impl Payload {
    pub fn bytes(&self) -> &[u8] {
        &self.buf[self.range.clone()]
    }
}

#[derive(Default, Debug)]
pub struct Stats {
    pub hits: AtomicU64,
    pub misses: AtomicU64,
    pub rejected: AtomicU64,
    pub written: AtomicU64,
}

pub struct Store {
    dir: PathBuf,
    bound: u64,
    stats: Stats,
}

impl Store {
    pub fn open(dir: PathBuf, bound: u64) -> std::io::Result<Arc<Store>> {
        private_dir(&dir, Holds::Entries)?;
        Ok(Arc::new(Store { dir, bound, stats: Stats::default() }))
    }

    pub fn for_partition(partition: &str) -> Option<Arc<Store>> {
        let root = crate::settings::with(|settings| root(settings, |name| std::env::var_os(name)))?;
        if !safe_name(partition) {
            return None;
        }
        let opened = private_dir(&root, Holds::Folders).and_then(|()| Store::open(root.join(partition), BOUND));
        opened.inspect_err(|e| log::warn!(target: "code_cache", "{}: no code cache: {e}", root.join(partition).display())).ok()
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    pub fn read(&self, key: &Key) -> Option<Payload> {
        let path = self.dir.join(&key.name);
        let buf = match std::fs::read(&path) {
            Ok(buf) => buf,
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    log::debug!(target: "code_cache", "{}: not read: {e}", path.display());
                }
                self.stats.misses.fetch_add(1, Ordering::Relaxed);
                return None;
            }
        };
        match payload_of(&buf, key) {
            Ok(range) => {
                self.stats.hits.fetch_add(1, Ordering::Relaxed);
                queue(Job::Touch(path));
                Some(Payload { buf, range })
            }
            Err(Unusable::Stale) => {
                self.stats.misses.fetch_add(1, Ordering::Relaxed);
                None
            }
            Err(Unusable::Damaged(why)) => {
                log::warn!(target: "code_cache", "{} ({}): {why}; dropped", path.display(), key.url);
                self.stats.rejected.fetch_add(1, Ordering::Relaxed);
                queue(Job::Remove(path));
                None
            }
        }
    }

    pub fn reject(&self, key: &Key) {
        log::debug!(target: "code_cache", "{}: the engine rejected the entry; dropped", key.url);
        self.stats.rejected.fetch_add(1, Ordering::Relaxed);
        queue(Job::Remove(self.dir.join(&key.name)));
    }

    pub fn write(self: &Arc<Self>, key: &Key, payload: Vec<u8>) {
        if payload.is_empty() || payload.len() as u64 > self.bound {
            return;
        }
        queue(Job::Write(self.clone(), key.clone(), payload));
    }

    fn store(&self, key: &Key, payload: &[u8]) -> std::io::Result<()> {
        private_dir(&self.dir, Holds::Entries)?;
        let header = key.header(payload);
        let temp = self.dir.join(format!("{}{TEMP}{}-{}", key.name, std::process::id(), next_temp()));
        let written = (|| {
            let mut file = private_file(&temp)?;
            file.write_all(&header)?;
            file.write_all(payload)?;
            std::fs::rename(&temp, self.dir.join(&key.name))
        })();
        if written.is_err() {
            _ = std::fs::remove_file(&temp);
        }
        written?;
        self.stats.written.fetch_add(1, Ordering::Relaxed);
        self.evict();
        Ok(())
    }

    fn evict(&self) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else { return };
        let now = SystemTime::now();
        let mut kept = Vec::new();
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if !meta.is_file() {
                continue;
            }
            let modified = meta.modified().unwrap_or(now);
            let name = entry.file_name().to_string_lossy().into_owned();
            if !entry_name(&name) {
                continue;
            }
            if name.contains(TEMP) {
                if now.duration_since(modified).is_ok_and(|age| age > STALE_TEMP) {
                    _ = std::fs::remove_file(entry.path());
                }
                continue;
            }
            kept.push((modified, meta.len(), entry.path()));
        }
        let mut total: u64 = kept.iter().map(|(_, len, _)| len).sum();
        kept.sort_by_key(|(modified, _, _)| *modified);
        for (_, len, path) in kept {
            if total <= self.bound {
                break;
            }
            if std::fs::remove_file(&path).is_ok() {
                total -= len;
                log::debug!(target: "code_cache", "{}: evicted ({len} bytes) to stay under {} bytes", path.display(), self.bound);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Holds {
    Folders,
    Entries,
}

fn entry_name(name: &str) -> bool {
    let base = name.split_once(TEMP).map_or(name, |(base, _)| base);
    base.len() == 32 && base.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn private_dir(dir: &Path, holds: Holds) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let meta = std::fs::symlink_metadata(dir)?;
        let refused = |why: &str| std::io::Error::new(std::io::ErrorKind::PermissionDenied, format!("{}: {why}", dir.display()));
        if !meta.is_dir() {
            return Err(refused("not a plain folder"));
        }
        if meta.uid() != rustix::process::getuid().as_raw() {
            return Err(refused("another user's folder"));
        }
        if meta.mode() & 0o077 != 0 {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
            if holds == Holds::Entries {
                let entries = std::fs::read_dir(dir)?;
                for entry in entries.flatten().filter(|e| e.file_type().is_ok_and(|t| !t.is_dir()) && entry_name(&e.file_name().to_string_lossy())) {
                    std::fs::remove_file(entry.path())?;
                }
            }
            log::warn!(target: "code_cache", "{}: other users could reach it; made private (its entries dropped)", dir.display());
        }
    }
    Ok(())
}

fn private_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

fn next_temp() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn safe_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\', '\0'])
}

fn root(settings: &crate::settings::Settings, var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    if !settings.code_cache {
        return None;
    }
    let absolute = |name: &str| var(name).map(PathBuf::from).filter(|p| p.is_absolute());
    settings
        .code_cache_dir
        .clone()
        .filter(|dir| dir.is_absolute())
        .or_else(|| Some(absolute("XDG_CACHE_HOME").or_else(|| Some(absolute("HOME")?.join(".cache")))?.join("acde").join("code")))
}

enum Job {
    Write(Arc<Store>, Key, Vec<u8>),
    Remove(PathBuf),
    Touch(PathBuf),
    Flush(Sender<()>),
}

static WRITER: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();

fn queue(job: Job) {
    let sender = WRITER.get_or_init(|| {
        let (tx, rx) = channel();
        let spawned = std::thread::Builder::new().name("acde-code-cache".into()).spawn(move || serve(rx));
        if let Err(e) = spawned {
            log::warn!(target: "code_cache", "no writer thread: {e}");
        }
        Mutex::new(tx)
    });
    if let Ok(sender) = sender.lock() {
        _ = sender.send(job);
    }
}

fn serve(jobs: Receiver<Job>) {
    for job in jobs {
        match job {
            Job::Write(store, key, payload) => {
                if let Err(e) = store.store(&key, &payload) {
                    log::debug!(target: "code_cache", "{} ({}): not written: {e}", store.dir.join(&key.name).display(), key.url);
                }
            }
            Job::Remove(path) => _ = std::fs::remove_file(path),
            Job::Touch(path) => {
                if let Ok(file) = std::fs::File::options().append(true).open(&path) {
                    _ = file.set_modified(SystemTime::now());
                }
            }
            Job::Flush(done) => _ = done.send(()),
        }
    }
}

pub fn flush() {
    if WRITER.get().is_none() {
        return;
    }
    let (tx, rx) = channel();
    queue(Job::Flush(tx));
    _ = rx.recv_timeout(FLUSH_WAIT);
}

thread_local! {
    static CURRENT: RefCell<Option<Arc<Store>>> = const { RefCell::new(None) };
}

pub fn use_store(store: Option<Arc<Store>>) {
    CURRENT.with(|c| *c.borrow_mut() = store);
}

pub fn current() -> Option<Arc<Store>> {
    CURRENT.with(|c| c.borrow().clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("acde-code-cache-{name}-{}", std::process::id()));
            _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const ENGINE: &str = "v8-test-1";
    const URL: &str = "http://acde.local/app.js";

    fn written(store: &Arc<Store>, key: &Key, payload: &[u8]) {
        store.write(key, payload.to_vec());
        flush();
    }

    #[test]
    fn an_entry_comes_back_only_for_the_same_source_engine_kind_and_url() {
        let scratch = Scratch::new("roundtrip");
        let store = Store::open(scratch.0.clone(), BOUND).unwrap();
        let key = Key::new(Kind::Module, URL, ENGINE, b"export const a = 1");
        assert!(store.read(&key).is_none(), "nothing yet");
        written(&store, &key, b"compiled");
        assert_eq!(store.read(&key).expect("a hit").bytes(), b"compiled");
        let edited = Key::new(Kind::Module, URL, ENGINE, b"export const a = 2");
        assert_eq!(edited.file_name(), key.file_name(), "an edit replaces the entry of its URL");
        assert!(store.read(&edited).is_none(), "another source is a miss");
        assert!(scratch.0.join(key.file_name()).exists(), "a stale entry stays until it is replaced");
        assert!(store.read(&Key::new(Kind::Module, URL, "v8-test-2", b"export const a = 1")).is_none(), "another engine or flags");
        assert!(store.read(&Key::new(Kind::Classic, URL, ENGINE, b"export const a = 1")).is_none(), "a classic script of the same text");
        assert_eq!(store.stats().hits.load(Ordering::Relaxed), 1);
        assert_eq!(store.stats().written.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn the_payload_starts_aligned() {
        let key = Key::new(Kind::Module, "http://acde.local/odd-length-url.js", ENGINE, b"x");
        assert_eq!(key.header(b"abc").len() % 8, 0);
    }

    fn damaged(name: &str, damage: impl FnOnce(&mut Vec<u8>)) {
        let scratch = Scratch::new(name);
        let store = Store::open(scratch.0.clone(), BOUND).unwrap();
        let key = Key::new(Kind::Classic, URL, ENGINE, b"var a = 1");
        written(&store, &key, &[7u8; 4096]);
        let path = scratch.0.join(key.file_name());
        let mut bytes = std::fs::read(&path).unwrap();
        damage(&mut bytes);
        std::fs::write(&path, &bytes).unwrap();
        assert!(store.read(&key).is_none(), "{name}: rejected");
        flush();
        assert!(!path.exists(), "{name}: the damaged file is removed");
        assert_eq!(store.stats().rejected.load(Ordering::Relaxed), 1, "{name}");
    }

    #[test]
    fn a_damaged_or_partial_file_is_rejected_and_removed() {
        damaged("flipped", |bytes| {
            let last = bytes.len() - 1;
            bytes[last] ^= 0x40;
        });
        damaged("truncated", |bytes| bytes.truncate(bytes.len() - 100));
        damaged("header-only", |bytes| bytes.truncate(20));
        damaged("empty", Vec::clear);
        damaged("longer", |bytes| bytes.extend_from_slice(b"tail"));
        damaged("other-format", |bytes| bytes[7] = 9);
        damaged("huge-lengths", |bytes| bytes[13..17].copy_from_slice(&u32::MAX.to_le_bytes()));
    }

    #[test]
    fn the_oldest_entries_go_when_the_folder_outgrows_its_bound() {
        let scratch = Scratch::new("bound");
        let store = Store::open(scratch.0.clone(), 10_000).unwrap();
        let keys: Vec<Key> = (0..4).map(|i| Key::new(Kind::Module, &format!("http://acde.local/{i}.js"), ENGINE, b"s")).collect();
        for key in &keys {
            written(&store, key, &[1u8; 3000]);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(store.read(&keys[0]).is_none(), "the oldest went");
        assert!(keys[1..].iter().all(|key| scratch.0.join(key.file_name()).exists()));
        written(&store, &Key::new(Kind::Module, "http://acde.local/big.js", ENGINE, b"s"), &[1u8; 20_000]);
        assert!(!scratch.0.join(Key::new(Kind::Module, "http://acde.local/big.js", ENGINE, b"s").file_name()).exists(), "larger than the bound: not kept");
        std::fs::write(scratch.0.join(format!("{}{TEMP}1-1", keys[1].file_name())), b"left by a crash").unwrap();
        let old = SystemTime::now() - STALE_TEMP * 2;
        std::fs::File::options().append(true).open(scratch.0.join(format!("{}{TEMP}1-1", keys[1].file_name()))).unwrap().set_modified(old).unwrap();
        written(&store, &keys[0], &[1u8; 10]);
        assert!(!scratch.0.join(format!("{}{TEMP}1-1", keys[1].file_name())).exists(), "an old temporary file goes");
    }

    #[cfg(unix)]
    #[test]
    fn the_cache_is_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let scratch = Scratch::new("private");
        let store = Store::open(scratch.0.join("app-x"), BOUND).unwrap();
        assert_eq!((mode(&scratch.0), mode(store.dir())), (0o700, 0o700), "made 0700, its new parents too");
        let key = Key::new(Kind::Module, URL, ENGINE, b"s");
        written(&store, &key, b"compiled");
        assert_eq!(mode(&store.dir().join(key.file_name())), 0o600);
        assert!(store.read(&key).is_some());
        std::fs::set_permissions(store.dir(), std::fs::Permissions::from_mode(0o777)).unwrap();
        let planted = Key::new(Kind::Module, "http://acde.local/planted.js", ENGINE, b"s");
        std::fs::write(store.dir().join(planted.file_name()), b"code").unwrap();
        std::fs::write(store.dir().join("notes.txt"), b"not ours").unwrap();
        let again = Store::open(store.dir().to_path_buf(), BOUND).unwrap();
        assert_eq!(mode(again.dir()), 0o700, "an open folder is tightened");
        let left: Vec<_> = std::fs::read_dir(again.dir()).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, ["notes.txt"], "its entries are dropped (anyone may have put them there), nothing else");
        written(&again, &key, b"compiled again");
        std::fs::set_permissions(again.dir(), std::fs::Permissions::from_mode(0o755)).unwrap();
        written(&again, &Key::new(Kind::Module, "http://acde.local/other.js", ENGINE, b"s"), b"other");
        assert_eq!(mode(again.dir()), 0o700, "and again before a write");
        assert!(again.read(&key).is_none(), "what was there when it was open is gone");
        std::os::unix::fs::symlink(again.dir(), scratch.0.join("link")).unwrap();
        assert!(Store::open(scratch.0.join("link"), BOUND).is_err(), "a link is not used");
        std::fs::write(scratch.0.join("file"), b"").unwrap();
        assert!(Store::open(scratch.0.join("file"), BOUND).is_err());
        let root = scratch.0.join("root");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("0123456789abcdef0123456789abcdef"), b"a user's file").unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
        private_dir(&root, Holds::Folders).unwrap();
        assert_eq!(mode(&root), 0o700, "a root of app folders is tightened");
        assert!(root.join("0123456789abcdef0123456789abcdef").exists(), "and nothing in it is deleted");
    }

    #[test]
    fn only_entry_names_are_the_caches() {
        let key = Key::new(Kind::Module, URL, ENGINE, b"s");
        assert!(entry_name(key.file_name()) && entry_name(&format!("{}{TEMP}12-3", key.file_name())));
        assert!(!entry_name("notes.txt") && !entry_name("0123456789ABCDEF0123456789ABCDEF") && !entry_name(".DS_Store"));
    }

    #[test]
    fn the_folder_is_the_launchers_else_the_users_cache_unless_switched_off() {
        let var = |given: &'static [(&'static str, &'static str)]| move |name: &str| given.iter().find(|(k, _)| *k == name).map(|(_, v)| OsString::from(v));
        let vars = |given: &'static [(&'static str, &'static str)]| (crate::settings::Settings::from_vars(var(given)), var(given));
        let root = |(settings, var): (crate::settings::Settings, _)| root(&settings, var);
        assert_eq!(root(vars(&[("ACDE_CODE_CACHE_DIR", "/run/cc"), ("XDG_CACHE_HOME", "/c")])), Some("/run/cc".into()));
        assert_eq!(root(vars(&[("ACDE_CODE_CACHE_DIR", "relative"), ("XDG_CACHE_HOME", "/c")])), Some("/c/acde/code".into()));
        assert_eq!(root(vars(&[("HOME", "/home/a")])), Some("/home/a/.cache/acde/code".into()));
        assert_eq!(root(vars(&[("ACDE_CODE_CACHE", "off"), ("HOME", "/home/a")])), None);
        assert_eq!(root(vars(&[])), None);
        assert!(safe_name("app-org.example.notes") && !safe_name("../x") && !safe_name("..") && !safe_name(""));
    }
}
