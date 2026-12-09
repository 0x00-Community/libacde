use std::sync::Arc;

use crate::host::j8web::spawn::{Mailbox, Stop};
use crate::host::web::Grants;

pub(super) struct Running {
    stop: Arc<Stop>,
    mailbox: Mailbox,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.kill(&self.mailbox);
    }
}

pub(super) fn start(
    name: String,
    init: String,
    entitled: crate::host::j8web::entitled::Entitled,
    grants: Grants,
    platform: crate::host::platform::Shared,
    origin: crate::host::origin::Held,
) -> Result<Running, String> {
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
    crate::host::j8web::spawn::start(start, |_, _| {}).map_err(|e| e.to_string())?;
    Ok(Running { stop, mailbox })
}
