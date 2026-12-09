use std::sync::Arc;
use std::thread::JoinHandle;

use crate::host::j8web::spawn::{Mailbox, Stop};
use crate::host::web::Grants;

pub(super) struct Running {
    stop: Arc<Stop>,
    mailbox: Mailbox,
    seat: Option<(super::link::Seat, JoinHandle<()>)>,
}

impl Running {
    pub(super) fn new(stop: Arc<Stop>, mailbox: Mailbox, seat: super::link::Seat, thread: JoinHandle<()>) -> Self {
        Self { stop, mailbox, seat: Some((seat, thread)) }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.kill(&self.mailbox);
        if let Some((seat, thread)) = self.seat.take() {
            seat.leave_with(thread);
        }
    }
}

pub(super) fn start(
    seat: super::link::Seat,
    name: String,
    init: String,
    entitled: crate::host::j8web::entitled::Entitled,
    grants: Grants,
    platform: crate::host::platform::Shared,
    origin: crate::host::origin::Held,
) -> Result<Running, String> {
    let grants = Grants { backend: crate::host::backend::frame_config(), ..grants };
    let (mailbox, stop) = (Mailbox::default(), Arc::new(Stop::default()));
    let start = crate::host::j8web::Start {
        name,
        init,
        env: Vec::new(),
        mailbox: mailbox.clone(),
        upstream: None,
        platform,
        grants: Some(grants),
        stats: Arc::default(),
        stop: stop.clone(),
        heap_mb: crate::host::j8web::heap_mb(),
        sys: false,
        entitled,
        origin,
    };
    let thread = crate::host::j8web::spawn::start(start, |_, _| {}).map_err(|e| e.to_string())?;
    Ok(Running::new(stop, mailbox, seat, thread))
}
