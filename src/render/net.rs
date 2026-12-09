use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use acdom::traits::net::{Bytes, NetHandler, NetProvider, Request, Url};

use crate::render::Resource;
use crate::render::taint::{Arrival, Images};

type Done = Box<dyn FnOnce(Option<Vec<u8>>, bool) + Send>;

pub struct Load {
    pub url: String,
    pub destination: &'static str,
    pub cors: &'static str,
    pub preload: bool,
    pub served: bool,
    pub cached: bool,
    done: Option<Done>,
}

impl Load {
    #[cfg(test)]
    pub(crate) fn probe(url: &str, destination: &'static str, done: impl FnOnce(Option<Vec<u8>>, bool) + Send + 'static) -> Self {
        Self { url: url.to_owned(), destination, cors: "", preload: false, served: false, cached: false, done: Some(Box::new(done)) }
    }

    pub fn finish(mut self, bytes: Option<Vec<u8>>) {
        if let Some(done) = self.done.take() {
            done(bytes, false);
        }
    }

    pub fn finish_opaque(mut self, bytes: Vec<u8>) {
        if let Some(done) = self.done.take() {
            done(Some(bytes), true);
        }
    }
}

impl Drop for Load {
    fn drop(&mut self) {
        if let Some(done) = self.done.take() {
            done(None, false);
        }
    }
}

#[derive(Clone)]
pub struct Loader(Arc<dyn Fn(Load) + Send + Sync>);

impl Loader {
    pub fn new(load: impl Fn(Load) + Send + Sync + 'static) -> Self {
        Self(Arc::new(load))
    }
}

impl std::fmt::Debug for Loader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Loader")
    }
}

pub(crate) struct LocalNet {
    pub(crate) base: Url,
    /// the document is not at `base`'s origin (an app scheme's page): the app's files are another origin's to it, so they go through
    /// the page's loader (CORS for fonts, opaque for stylesheets and images) rather than straight from disk
    pub(crate) foreign: Arc<AtomicBool>,
    pub(crate) resources: Vec<Resource>,
    pub(crate) arrived: Arc<AtomicBool>,
    pub(crate) images: Images,
    pub(crate) system: Arc<Mutex<Option<SystemFiles>>>,
    loader: Option<Loader>,
    wake: Weak<Sender<()>>,
}

impl LocalNet {
    pub(crate) fn new(base: Url, resources: &[Resource], arrived: Arc<AtomicBool>, loader: Option<Loader>, wake: Weak<Sender<()>>) -> Self {
        let mut resources = resources.to_vec();
        resources.sort_by_key(|r| std::cmp::Reverse(r.prefix.len()));
        Self {
            base,
            foreign: Arc::default(),
            resources,
            arrived,
            images: Images::default(),
            system: Arc::new(Mutex::new(Some(SystemFiles::of_host()))),
            loader,
            wake,
        }
    }

    fn path(&self, url: &Url) -> Option<PathBuf> {
        if url.scheme() == "file" {
            return self.file_path(url);
        }
        if url.origin() != self.base.origin() || (self.foreign.load(Ordering::Acquire) && self.loader.is_some()) {
            return None;
        }
        let path = url.path();
        if !self.foreign.load(Ordering::Acquire)
            && let Some(file) = self.system.lock().unwrap_or_else(PoisonError::into_inner).as_ref().and_then(|system| system.file(path))
        {
            return Some(file);
        }
        let (resource, rest) = self.resources.iter().find_map(|r| Some((r, path.strip_prefix(r.prefix.as_str())?)))?;
        resource_file(&resource.dirs, rest)
    }
}

#[derive(Clone)]
pub(crate) struct Starter {
    loader: Loader,
    arrived: Arc<AtomicBool>,
    wake: Weak<Sender<()>>,
    images: Images,
}

impl Starter {
    pub(crate) fn start(&self, url: String, destination: &'static str, cors: &'static str, handler: Box<dyn NetHandler>) {
        let (arrived, wake, resolved) = (self.arrived.clone(), self.wake.clone(), url.clone());
        let images = (destination == "image").then(|| self.images.clone());
        let preload = handler.preload();
        let mut handler = handler;
        let done: Done = Box::new(move |bytes, opaque| {
            match images {
                Some(images) => images.lock().push_back(Arrival::new(handler, resolved, bytes.map(Bytes::from), opaque)),
                None => {
                    if opaque {
                        handler.opaque();
                    }
                    match bytes {
                        Some(bytes) => handler.bytes(resolved, Bytes::from(bytes)),
                        None => handler.failed(resolved),
                    }
                }
            }
            arrived.store(true, Ordering::Release);
            if let Some(wake) = wake.upgrade() {
                _ = wake.send(());
            }
        });
        (self.loader.0)(Load { url, destination, cors, preload, served: false, cached: false, done: Some(done) });
    }
}

impl LocalNet {
    pub(crate) fn starter(&self) -> Option<Starter> {
        let loader = self.loader.clone()?;
        Some(Starter { loader, arrived: self.arrived.clone(), wake: self.wake.clone(), images: self.images.clone() })
    }
}

const ICONS: &str = "/acde-icons/";
const SOUNDS: &str = "/acde-sounds/";

impl LocalNet {
    fn file_path(&self, url: &Url) -> Option<PathBuf> {
        if !crate::runtime::dev_mode() {
            return None;
        }
        let path = url.to_file_path().ok()?;
        self.resources.iter().flat_map(|r| r.dirs.iter().map(PathBuf::from)).find_map(|d| within(&d, &path))
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SystemFiles {
    pub(crate) icons: Vec<PathBuf>,
    pub(crate) sounds: Vec<PathBuf>,
}

impl SystemFiles {
    pub(crate) fn of_host() -> Self {
        Self { icons: icon_dirs(), sounds: sound_dirs() }
    }

    pub(crate) fn file(&self, path: &str) -> Option<PathBuf> {
        let (rest, dirs) = match (path.strip_prefix(ICONS), path.strip_prefix(SOUNDS)) {
            (Some(rest), _) => (rest, &self.icons),
            (_, Some(rest)) => (rest, &self.sounds),
            _ => return None,
        };
        system_file_among(dirs, rest)
    }
}

fn system_file_among(dirs: &[PathBuf], rest: &str) -> Option<PathBuf> {
    let path = Path::new("/").join(decoded(rest)?);
    dirs.iter().find_map(|d| within(d, &path))
}

const INDEX: [&str; 2] = ["index.html", "index.htm"];

pub(crate) fn resource_file(dirs: &[String], rest: &str) -> Option<PathBuf> {
    let folder = rest.is_empty() || rest.ends_with('/');
    let rest = if rest.trim_start_matches('/').is_empty() { PathBuf::new() } else { decoded(rest)? };
    if rest.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.')) {
        return None;
    }
    dirs.iter().find_map(|d| {
        let path = Path::new(d).join(&rest);
        if folder { INDEX.iter().find_map(|index| within(Path::new(d), &path.join(index))) } else { within(Path::new(d), &path) }
    })
}

fn decoded(rest: &str) -> Option<PathBuf> {
    let rest = PathBuf::from(&*percent_encoding::percent_decode_str(rest.trim_start_matches('/')).decode_utf8().ok()?);
    (rest.components().next().is_some() && rest.components().all(|c| matches!(c, Component::Normal(_)))).then_some(rest)
}

fn shares() -> (Option<PathBuf>, Vec<PathBuf>) {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let data_home = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| home.as_ref().map(|h| h.join(".local/share")));
    let data_dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    (home, data_home.into_iter().chain(data_dirs.split(':').filter(|d| !d.is_empty()).map(PathBuf::from)).collect())
}

fn sound_dirs() -> Vec<PathBuf> {
    shares().1.into_iter().map(|s| s.join("sounds")).collect()
}

fn icon_dirs() -> Vec<PathBuf> {
    let (home, shares) = shares();
    let mut dirs: Vec<PathBuf> = shares.into_iter().flat_map(|s| [s.join("icons"), s.join("pixmaps"), s.join("swcatalog/icons")]).collect();
    dirs.extend(home.map(|h| h.join(".icons")));
    dirs
}

pub(crate) const MAX_READ: u64 = 256 << 20;

const READS_MOST: usize = 1 << 30;

static READING: crate::runtime::FetchPool = crate::runtime::FetchPool::new(READS_MOST);

pub(crate) fn read_capped(path: &Path, most: u64) -> Option<Vec<u8>> {
    read_capped_from(&READING, path, most)
}

fn read_capped_from(reading: &'static crate::runtime::FetchPool, path: &Path, most: u64) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    if size > most {
        log::warn!("{} is not read: its {size} bytes are more than the {most} one read may take", path.display());
        return None;
    }
    let Some(_reading) = reading.lend(usize::try_from(size).ok()?) else {
        log::warn!("{} is not read: the files being read at once already take {} MiB", path.display(), READS_MOST >> 20);
        return None;
    };
    let mut bytes = Vec::with_capacity(usize::try_from(size).ok()?);
    std::io::Read::read_to_end(&mut std::io::Read::take(file, size.saturating_add(1)), &mut bytes).ok()?;
    if bytes.len() as u64 > size {
        log::warn!("{} is not read: it grew while it was read", path.display());
        return None;
    }
    Some(bytes)
}

pub(crate) fn within(dir: &Path, path: &Path) -> Option<PathBuf> {
    let root = std::fs::canonicalize(dir).ok()?;
    let real = std::fs::canonicalize(path).ok()?;
    (real.starts_with(&root) && real.is_file()).then_some(real)
}

impl NetProvider for LocalNet {
    fn reused(&self, url: &Url, destination: &'static str) {
        if let Some(loader) = &self.loader
            && matches!(url.scheme(), "http" | "https" | "blob")
        {
            (loader.0)(Load { url: url.to_string(), destination, cors: "", preload: false, served: true, cached: true, done: None });
        }
    }

    fn fetch(&self, _doc_id: usize, request: Request, handler: Box<dyn NetHandler>) {
        let url = request.url;
        let bytes = match url.scheme() {
            "data" => data_url::DataUrl::process(url.as_str()).ok().and_then(|d| d.decode_to_vec().ok()).map(|(bytes, _)| bytes),
            _ => self.path(&url).and_then(|p| read_capped(&p, MAX_READ)),
        };
        // the page's loader also takes the app's own schemes, which a URL alias (acde:window alias) may serve from the page's origin
        if let (None, Some(starter)) = (&bytes, self.starter())
            && !matches!(url.scheme(), "data" | "file" | "acde")
        {
            let (destination, cors) = (handler.destination(), handler.cors());
            return starter.start(url.to_string(), destination, cors, handler);
        }
        if let (Some(_), Some(loader)) = (&bytes, &self.loader)
            && matches!(url.scheme(), "http" | "https")
        {
            (loader.0)(Load {
                url: url.to_string(),
                destination: handler.destination(),
                cors: handler.cors(),
                preload: handler.preload(),
                served: true,
                cached: false,
                done: None,
            });
        }
        if bytes.is_none() {
            log::warn!("not loaded: {url}");
        }
        if handler.destination() == "image" {
            self.images.lock().push_back(Arrival::new(handler, url.to_string(), bytes.map(Bytes::from), false));
        } else {
            match bytes {
                Some(bytes) => handler.bytes(url.to_string(), Bytes::from(bytes)),
                None => handler.failed(url.to_string()),
            }
        }
        self.arrived.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod read_tests;

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("acde-net-{name}-{}", std::process::id()));
            _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("lent")).unwrap();
            std::fs::create_dir_all(dir.join("outside")).unwrap();
            std::fs::write(dir.join("lent/ok.png"), b"ok").unwrap();
            std::fs::write(dir.join("outside/secret"), b"secret").unwrap();
            Self(dir)
        }

        fn net(&self) -> LocalNet {
            let lent = self.0.join("lent").to_string_lossy().into_owned();
            let resources = [Resource { prefix: "/media/".into(), dirs: vec![lent] }];
            LocalNet::new(Url::parse("http://acde.local/").unwrap(), &resources, Arc::default(), None, Weak::new())
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn a_lent_file_is_read_and_dot_dot_is_not() {
        let scratch = Scratch::new("plain");
        let net = scratch.net();
        assert!(net.path(&url("http://acde.local/media/ok.png")).is_some());
        std::fs::write(scratch.0.join("lent/a b.png"), b"ab").unwrap();
        assert!(net.path(&url("http://acde.local/media/a%20b.png")).is_some(), "the path is percent-decoded");
        assert!(net.path(&url("http://acde.local/media/%2e%2e/outside/secret")).is_none());
        std::fs::write(scratch.0.join("lent/.env"), b"secret").unwrap();
        assert!(net.path(&url("http://acde.local/media/.env")).is_none(), "a hidden file is not served");
        assert!(net.path(&url("http://acde.local/media/")).is_none());
        assert!(net.path(&url("http://acde.local/media/../outside/secret")).is_none());
        assert!(net.path(&url("http://other.example/media/ok.png")).is_none());
    }

    #[test]
    fn a_folder_address_reads_its_index_and_only_with_the_slash() {
        let scratch = Scratch::new("index");
        let net = scratch.net();
        assert!(net.path(&url("http://acde.local/media/")).is_none(), "a folder without an index is nothing");
        std::fs::write(scratch.0.join("lent/index.html"), b"root").unwrap();
        std::fs::create_dir_all(scratch.0.join("lent/docs/old")).unwrap();
        std::fs::write(scratch.0.join("lent/docs/index.html"), b"docs").unwrap();
        std::fs::write(scratch.0.join("lent/docs/old/index.htm"), b"old").unwrap();
        let read = |text: &str| net.path(&url(text)).map(|p| std::fs::read(p).unwrap());
        assert_eq!(read("http://acde.local/media/"), Some(b"root".to_vec()));
        assert_eq!(read("http://acde.local/media/docs/"), Some(b"docs".to_vec()));
        assert_eq!(read("http://acde.local/media/docs/old/"), Some(b"old".to_vec()), "index.htm too");
        assert_eq!(read("http://acde.local/media/docs/?q=1"), Some(b"docs".to_vec()));
        assert!(net.path(&url("http://acde.local/media/docs")).is_none(), "without the slash it is the folder, which the page redirects");
        std::fs::create_dir_all(scratch.0.join("lent/.git")).unwrap();
        std::fs::write(scratch.0.join("lent/.git/index.html"), b"hidden").unwrap();
        assert!(net.path(&url("http://acde.local/media/.git/")).is_none(), "a hidden folder serves no index");
        assert!(net.path(&url("http://acde.local/media/%2e%2e/")).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn an_index_linked_out_of_the_lent_folder_is_not_followed() {
        let scratch = Scratch::new("index-link");
        std::fs::create_dir_all(scratch.0.join("lent/away")).unwrap();
        std::os::unix::fs::symlink(scratch.0.join("outside/secret"), scratch.0.join("lent/away/index.html")).unwrap();
        std::os::unix::fs::symlink(scratch.0.join("outside"), scratch.0.join("lent/out")).unwrap();
        std::fs::write(scratch.0.join("outside/index.html"), b"secret").unwrap();
        let net = scratch.net();
        assert!(net.path(&url("http://acde.local/media/away/")).is_none());
        assert!(net.path(&url("http://acde.local/media/out/")).is_none());
    }

    #[test]
    fn a_document_of_another_origin_gets_the_apps_files_through_the_page_not_from_disk() {
        let scratch = Scratch::new("foreign");
        let mut net = scratch.net();
        net.loader = Some(Loader::new(|_| {}));
        assert!(net.path(&url("http://acde.local/media/ok.png")).is_some(), "the app's own document reads them");
        net.foreign.store(true, Ordering::Release);
        assert!(net.path(&url("http://acde.local/media/ok.png")).is_none(), "an app scheme's document asks the page, which applies CORS");
    }

    #[test]
    fn a_file_url_is_refused_outside_dev_mode() {
        let scratch = Scratch::new("file");
        let net = scratch.net();
        let file = |path: &Path| Url::from_file_path(path).unwrap();
        if !crate::runtime::dev_mode() {
            assert!(net.path(&file(&scratch.0.join("lent/ok.png"))).is_none());
        }
        assert!(net.path(&file(&scratch.0.join("outside/secret"))).is_none());
        assert!(net.path(&url("file:///etc/passwd")).is_none());
    }

    #[test]
    fn acde_icons_reads_only_files_under_an_icon_folder() {
        let scratch = Scratch::new("icons");
        let net = scratch.net();
        let icons = |path: &Path| url(&format!("http://acde.local/acde-icons{}", path.display()));
        assert!(net.path(&url("http://acde.local/acde-icons/etc/passwd")).is_none());
        assert!(net.path(&icons(&scratch.0.join("lent/ok.png"))).is_none(), "a lent folder is not an icon folder");
        assert!(net.path(&url("http://acde.local/acde-icons/usr/share/icons/../../../etc/passwd")).is_none());
        assert!(net.path(&url("http://other.example/acde-icons/usr/share/icons/x.png")).is_none());
        let dir = scratch.0.join("share/icons/hi color");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("图标.png"), b"png").unwrap();
        let encoded = Url::from_file_path(dir.join("图标.png")).unwrap().path().trim_start_matches('/').to_owned();
        assert!(encoded.contains("%20") && encoded.contains("%E5"), "{encoded}");
        let decoded = system_file_among(&[scratch.0.join("share/icons")], &encoded);
        assert_eq!(decoded, std::fs::canonicalize(dir.join("图标.png")).ok(), "a percent-encoded path is decoded first");
        let hidden = scratch.0.join(".icons");
        std::fs::create_dir_all(&hidden).unwrap();
        std::fs::write(hidden.join("x.png"), b"png").unwrap();
        let rest = hidden.join("x.png").to_string_lossy().trim_start_matches('/').to_owned();
        assert!(system_file_among(std::slice::from_ref(&hidden), &rest).is_some(), "~/.icons is an icon folder, its dot is fine");
        let icon = icon_dirs().into_iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten().map(|e| e.path()).find(|p| p.is_file());
        if let Some(icon) = icon {
            assert_eq!(net.path(&icons(&icon)), std::fs::canonicalize(&icon).ok(), "an icon under an icon folder: {}", icon.display());
        }
    }

    #[test]
    fn a_document_of_another_origin_reads_no_icons_or_sounds() {
        let scratch = Scratch::new("foreign-icons");
        let dir = scratch.0.join("share/icons");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("x.png"), b"png").unwrap();
        let net = scratch.net();
        *net.system.lock().unwrap() = Some(SystemFiles { icons: vec![dir.clone()], sounds: Vec::new() });
        let icon = url(&format!("http://acde.local/acde-icons{}", dir.join("x.png").display()));
        assert!(net.path(&icon).is_some(), "the app's own document");
        net.foreign.store(true, Ordering::Release);
        assert!(net.path(&icon).is_none(), "a document of another origin");
    }

    #[test]
    fn acde_sounds_reads_only_files_under_a_sounds_folder() {
        let scratch = Scratch::new("sounds");
        let net = scratch.net();
        assert!(net.path(&url("http://acde.local/acde-sounds/etc/passwd")).is_none());
        assert!(net.path(&url("http://acde.local/acde-sounds/usr/share/sounds/../../../etc/passwd")).is_none());
        let dir = scratch.0.join("share/sounds/freedesktop/stereo");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("bell.oga"), b"ogg").unwrap();
        let rest = dir.join("bell.oga").to_string_lossy().trim_start_matches('/').to_owned();
        let sounds = [scratch.0.join("share/sounds")];
        assert_eq!(system_file_among(&sounds, &rest), std::fs::canonicalize(dir.join("bell.oga")).ok());
        assert!(system_file_among(&[scratch.0.join("share/icons")], &rest).is_none(), "a sound is not under an icon folder");
        assert!(sound_dirs().iter().all(|d| d.ends_with("sounds")));
    }

    #[cfg(unix)]
    #[test]
    fn a_symbolic_link_out_of_the_lent_folder_is_not_followed() {
        let scratch = Scratch::new("link");
        std::os::unix::fs::symlink(scratch.0.join("outside/secret"), scratch.0.join("lent/escape")).unwrap();
        std::os::unix::fs::symlink(scratch.0.join("outside"), scratch.0.join("lent/dir")).unwrap();
        std::os::unix::fs::symlink(scratch.0.join("lent/ok.png"), scratch.0.join("lent/alias.png")).unwrap();
        let net = scratch.net();
        assert!(net.path(&url("http://acde.local/media/escape")).is_none());
        assert!(net.path(&url("http://acde.local/media/dir/secret")).is_none());
        assert!(net.path(&url("http://acde.local/media/alias.png")).is_some(), "a link that stays inside is fine");
    }
}
