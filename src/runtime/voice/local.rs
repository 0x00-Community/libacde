use std::os::unix::net::UnixStream;
use std::time::Instant;

use acde_wire::asr::{self, Client, Frame, Frames, Reason, Reply, Request, Start};
use async_io::Async;
use futures_lite::future::or;
use futures_lite::{AsyncReadExt, AsyncWriteExt};
use ntex::time::Millis;
use serde_json::{Value, json};

use super::heard::{ANSWER, LIMIT};
use super::{Ctl, Failure};

pub(super) async fn open() -> Result<(Service, String), Failure> {
    let mut service = Service::connect().await?;
    let model = service.hello().await?;
    Ok((service, model))
}

pub(super) async fn microphone(name: Option<String>) -> Result<Service, Failure> {
    let mut service = Service::connect().await?;
    match service.hello().await {
        Ok(_) | Err(Failure { reason: Some(_), .. }) => {}
        Err(failure) => return Err(failure),
    }
    service.request(&Request::Start(Start { client: Client::Voice, hotwords: Vec::new(), recognize: false, name })).await?;
    Ok(service)
}

pub(super) async fn session(
    id: u32,
    mut service: Service,
    ctl: async_channel::Receiver<Ctl>,
    start: Start,
    emit: &impl Fn(Value),
) -> Result<Option<String>, Failure> {
    service.request(&Request::Start(start)).await?;
    let started = Instant::now();
    let mut finishing: Option<Instant> = None;
    let mut transcript = String::new();
    loop {
        let deadline = finishing.unwrap_or(started + LIMIT);
        let wait = Millis::from(deadline.saturating_duration_since(Instant::now()));
        let step = or(
            async { Step::Incoming(service.next().await) },
            or(async { Step::Ctl(ctl.recv().await.ok()) }, async {
                ntex::time::sleep(wait).await;
                Step::Timeout
            }),
        )
        .await;
        match step {
            Step::Ctl(Some(Ctl::Finish)) | Step::Timeout if finishing.is_none() => {
                if matches!(step, Step::Timeout) {
                    log::info!("voice #{id}: reached {} s, stopping", LIMIT.as_secs());
                }
                service.request(&Request::Finish).await?;
                finishing = Some(Instant::now() + ANSWER);
            }
            Step::Timeout => return Err("local speech recognition timed out".into()),
            Step::Ctl(_) => {
                _ = service.request(&Request::Cancel).await;
                return Ok(None);
            }
            Step::Incoming(incoming) => match incoming? {
                Incoming::Reply(Reply::Recording) => log::info!("voice #{id}: the speech service opened the microphone"),
                Incoming::Reply(Reply::Level { value }) => emit(json!({"type": "level", "value": value})),
                Incoming::Reply(Reply::Partial { text }) => emit(json!({"type": "partial", "text": format!("{transcript}{text}")})),
                Incoming::Reply(Reply::Final { text }) => {
                    transcript.push_str(&text);
                    emit(json!({"type": "partial", "text": transcript}));
                }
                Incoming::Reply(Reply::Error { reason, detail }) => return Err(Failure::because(reason, detail)),
                Incoming::Reply(Reply::Done) => return Ok(Some(transcript)),
                Incoming::Reply(Reply::Ready(_) | Reply::Unavailable { .. }) | Incoming::Audio(_) => {}
            },
        }
    }
}

pub(super) async fn check() -> Value {
    match open().await {
        Ok((_, model)) => json!({"available": true, "model": model}),
        Err(failure) => json!({"available": false, "reason": failure.reason.map(Reason::as_str), "message": failure.message}),
    }
}

enum Step {
    Incoming(Result<Incoming, Failure>),
    Ctl(Option<Ctl>),
    Timeout,
}

pub(super) enum Incoming {
    Reply(Reply),
    Audio(Vec<i16>),
}

pub(super) struct Service {
    stream: Async<UnixStream>,
    frames: Frames,
}

impl Service {
    async fn connect() -> Result<Self, Failure> {
        let missing = |detail: String| Failure::because(Reason::ServiceMissing, detail);
        let path = asr::socket_path().ok_or_else(|| missing("XDG_RUNTIME_DIR is not set".into()))?;
        let stream = Async::<UnixStream>::connect(&path).await.map_err(|error| missing(format!("{}: {error}", path.display())))?;
        Ok(Self { stream, frames: Frames::default() })
    }

    async fn hello(&mut self) -> Result<String, Failure> {
        self.request(&Request::Hello { version: asr::VERSION }).await?;
        let answer = ntex::time::timeout(Millis::from(ANSWER), self.next()).await.map_err(|()| Failure::from("the speech service did not answer hello"))?;
        match answer? {
            Incoming::Reply(Reply::Ready(model)) => Ok(model.id),
            Incoming::Reply(Reply::Unavailable { reason, detail }) => Err(Failure::because(reason, detail)),
            Incoming::Reply(other) => Err(format!("the speech service answered hello with {other:?}").into()),
            Incoming::Audio(_) => Err("the speech service answered hello with audio".into()),
        }
    }

    pub(super) async fn request(&mut self, request: &Request) -> Result<(), Failure> {
        let frame = Frame::Control(request.to_json()).encode();
        self.stream.write_all(&frame).await.map_err(|error| Failure::from(format!("the speech service connection: {error}")))
    }

    pub(super) async fn next(&mut self) -> Result<Incoming, Failure> {
        loop {
            match self.frames.next_frame() {
                Some(Ok(Frame::Control(value))) => {
                    return Reply::from_json(&value).map(Incoming::Reply).map_err(|why| format!("the speech service sent {why}").into());
                }
                Some(Ok(Frame::Audio(samples))) => return Ok(Incoming::Audio(samples)),
                Some(Err(error)) => return Err(format!("the speech service sent a bad frame: {error}").into()),
                None => {}
            }
            let mut buffer = [0u8; 4096];
            match self.stream.read(&mut buffer).await {
                Ok(0) => return Err("the speech service closed the connection".into()),
                Ok(read) => self.frames.push(&buffer[..read]),
                Err(error) => return Err(format!("the speech service connection: {error}").into()),
            }
        }
    }
}
