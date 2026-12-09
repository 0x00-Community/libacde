use std::sync::Arc;

use crate::host::family::{Branch, Kin, Seat};
use crate::host::j8web::spawn::{Mailbox, Stop};
use crate::host::web::Grants;
use crate::host::worker::HeapShare;

pub(super) struct Running {
    branch: Arc<Branch>,
}

impl Running {
    pub(super) fn new(branch: Arc<Branch>) -> Self {
        Self { branch }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.branch.cut();
    }
}

pub(super) struct Room {
    pub(super) seat: Seat,
    pub(super) heap: Option<HeapShare>,
}

pub(super) fn start(
    room: Room,
    name: String,
    init: String,
    entitled: crate::host::j8web::entitled::Entitled,
    grants: Grants,
    platform: crate::host::platform::Shared,
    origin: crate::host::origin::Held,
) -> Result<Running, String> {
    let grants = Grants { backend: crate::host::backend::frame_config(), ..grants };
    let (mailbox, stop) = (Mailbox::default(), Arc::new(Stop::default()));
    let (family, parent) = crate::host::family::current();
    let branch = {
        let (stop, mailbox): (Arc<Stop>, Mailbox) = (stop.clone(), mailbox.clone());
        parent.sprout(move || stop.kill(&mailbox))
    };
    let start = crate::host::j8web::Start {
        name,
        init,
        env: Vec::new(),
        mailbox,
        upstream: None,
        platform,
        grants: Some(grants),
        stats: Arc::default(),
        stop,
        heap_mb: crate::host::j8web::heap_mb(),
        sys: false,
        entitled,
        origin,
        kin: Some(Kin { family, branch: branch.clone(), seat: Some(room.seat), heap: room.heap }),
    };
    crate::host::j8web::spawn::start(start, |_, _| {}).map_err(|e| e.to_string())?;
    Ok(Running::new(branch))
}
