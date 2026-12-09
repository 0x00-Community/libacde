use std::path::PathBuf;

use super::Assets;
use crate::render::Resource;

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("acde-assets-{name}-{}", std::process::id()));
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("lent")).unwrap();
        std::fs::create_dir_all(dir.join("outside")).unwrap();
        std::fs::write(dir.join("lent/ok.mp4"), b"ok").unwrap();
        std::fs::write(dir.join("outside/secret"), b"secret").unwrap();
        Self(dir)
    }

    fn assets(&self) -> Assets {
        Assets::new(vec![Resource { prefix: "/media/".into(), dirs: vec![self.0.join("lent").to_string_lossy().into_owned()] }])
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_lent_file_is_found_and_dot_dot_is_not() {
    let scratch = Scratch::new("plain");
    let assets = scratch.assets();
    assert!(assets.file("http://acde.local/media/ok.mp4", false).is_some());
    assert!(assets.file("http://acde.local/media/../outside/secret", false).is_none());
    assert!(assets.file("http://other.example/media/ok.mp4", false).is_none());
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_out_of_the_lent_folder_is_not_followed() {
    let scratch = Scratch::new("link");
    std::os::unix::fs::symlink(scratch.0.join("outside/secret"), scratch.0.join("lent/escape")).unwrap();
    std::os::unix::fs::symlink(scratch.0.join("outside"), scratch.0.join("lent/dir")).unwrap();
    std::os::unix::fs::symlink(scratch.0.join("lent/ok.mp4"), scratch.0.join("lent/alias.mp4")).unwrap();
    let assets = scratch.assets();
    assert!(assets.file("http://acde.local/media/escape", false).is_none());
    assert!(assets.file("http://acde.local/media/dir/secret", false).is_none());
    assert!(assets.file("http://acde.local/media/alias.mp4", false).is_some(), "a link that stays inside is fine");
}

#[test]
fn a_sealed_body_finishes_its_load_as_opaque_and_only_for_its_destination() {
    use crate::host::sealed::{self, Sealed};
    use crate::runtime::FetchDestination;
    let (tx, rx) = std::sync::mpsc::channel();
    let start = |destination: &'static str| {
        let tx = tx.clone();
        let load = crate::render::Load::probe("https://img.example/a.png", destination, move |bytes, opaque| tx.send((bytes, opaque)).unwrap());
        super::LOADS.with(|l| l.borrow_mut().pending.add(load))
    };
    let hold = |destination| sealed::hold(Sealed { body: b"PNG".to_vec(), destination, encoding: encoding_rs::UTF_8 }).unwrap();
    super::finish_load(start("image"), super::Arrived::Sealed(hold(FetchDestination::Image)));
    assert_eq!(rx.recv().unwrap(), (Some(b"PNG".to_vec()), true), "a sealed body is opaque whatever the page says");
    super::finish_load(start("style"), super::Arrived::Sealed(hold(FetchDestination::Image)));
    assert_eq!(rx.recv().unwrap(), (None, false), "an image's body is no style sheet");
    let spent = hold(FetchDestination::Image);
    super::finish_load(start("image"), super::Arrived::Sealed(spent));
    super::finish_load(start("image"), super::Arrived::Sealed(spent));
    assert_eq!((rx.recv().unwrap().1, rx.recv().unwrap()), (true, (None, false)), "a handle is used once");
    super::finish_load(start("image"), super::Arrived::Given(Some(b"own".to_vec()), false));
    assert_eq!(rx.recv().unwrap(), (Some(b"own".to_vec()), false), "bytes the page holds need no taint");
    super::finish_load(start("image"), super::Arrived::Given(Some(b"own".to_vec()), true));
    assert_eq!(rx.recv().unwrap(), (Some(b"own".to_vec()), true), "the page may ask for more taint");
    sealed::clear();
    super::clear_loads();
}
