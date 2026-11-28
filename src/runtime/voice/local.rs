use std::os::unix::net::UnixStream;
use std::time::Instant;

use acde_wire::asr::{self, Frame, Frames, Reason, Reply, Request};
use async_io::Async;
use futures_lite::future::or;
use futures_lite::{AsyncReadExt, AsyncWriteExt};
use ntex::time::Millis;
use serde_json::{Value, json};

use super::heard::{ANSWER, FRAME, Heard, LIMIT};
use super::{Ctl, Failure, mic};

pub(super) async fn session(
    id: u32,
    ctl: async_channel::Receiver<Ctl>,
    hotwords: Vec<String>,
    emit: &impl Fn(Value),
    heard: &mut Heard,
) -> Result<Option<String>, Failure> {
    let mut service = Service::connect().await?;
    let model = service.hello().await?;
    log::info!("voice #{id}: local recognition with {model}");
    let (mic, pcm) = mic::open(id).await?;
    let mut mic = Some(mic);
    service.request(&Request::Start { hotwords }).await?;
    let started = Instant::now();
    let mut finishing: Option<Instant> = None;
    let mut transcript = String::new();
    loop {
        let deadline = finishing.unwrap_or(started + LIMIT);
        let wait = Millis::from(deadline.saturating_duration_since(Instant::now()));
        let step = or(
            or(async { Step::Reply(service.reply().await) }, async {
                if finishing.is_some() { std::future::pending().await } else { Step::Pcm(pcm.recv().await.ok()) }
            }),
            or(async { Step::Ctl(ctl.recv().await.ok()) }, async {
                ntex::time::sleep(wait).await;
                Step::Timeout
            }),
        )
        .await;
        match step {
            Step::Pcm(Some(chunk)) => {
                heard.take(id, &chunk, emit);
                while heard.pending.len() >= FRAME {
                    let frame: Vec<u8> = heard.pending.drain(..FRAME).collect();
                    service.audio(&frame).await?;
                }
            }
            Step::Pcm(None) => return Err("the microphone stopped".into()),
            Step::Ctl(Some(Ctl::Finish)) | Step::Timeout if finishing.is_none() => {
                if matches!(step, Step::Timeout) {
                    log::info!("voice #{id}: reached {} s, stopping", LIMIT.as_secs());
                }
                mic = None;
                while let Ok(chunk) = pcm.try_recv() {
                    heard.pending.extend_from_slice(&chunk);
                }
                let rest = std::mem::take(&mut heard.pending);
                for frame in rest.chunks(FRAME) {
                    service.audio(frame).await?;
                }
                service.request(&Request::Finish).await?;
                finishing = Some(Instant::now() + ANSWER);
            }
            Step::Timeout => return Err("local speech recognition timed out".into()),
            Step::Ctl(_) => {
                _ = service.request(&Request::Cancel).await;
                return Ok(None);
            }
            Step::Reply(reply) => match reply? {
                Reply::Partial { text } => emit(json!({"type": "partial", "text": format!("{transcript}{text}")})),
                Reply::Final { text } => {
                    transcript.push_str(&text);
                    emit(json!({"type": "partial", "text": transcript}));
                }
                Reply::Error { reason, detail } => return Err(Failure::because(reason, detail)),
                Reply::Done => {
                    drop(mic);
                    return Ok(Some(transcript));
                }
                Reply::Ready(_) | Reply::Unavailable { .. } => {}
            },
        }
    }
}

pub(super) async fn check() -> Value {
    let checked = async {
        let mut service = Service::connect().await?;
        service.hello().await
    };
    match checked.await {
        Ok(model) => json!({"available": true, "model": model}),
        Err(failure) => json!({"available": false, "reason": failure.reason.map(Reason::as_str), "message": failure.message}),
    }
}

enum Step {
    Reply(Result<Reply, Failure>),
    Pcm(Option<Vec<u8>>),
    Ctl(Option<Ctl>),
    Timeout,
}

struct Service {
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
        let answer = ntex::time::timeout(Millis::from(ANSWER), self.reply()).await.map_err(|()| Failure::from("the speech service did not answer hello"))?;
        match answer? {
            Reply::Ready(model) => Ok(model.id),
            Reply::Unavailable { reason, detail } => Err(Failure::because(reason, detail)),
            other => Err(format!("the speech service answered hello with {other:?}").into()),
        }
    }

    async fn request(&mut self, request: &Request) -> Result<(), Failure> {
        self.send(&Frame::Control(request.to_json())).await
    }

    async fn audio(&mut self, pcm: &[u8]) -> Result<(), Failure> {
        self.send(&Frame::Audio(pcm.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect())).await
    }

    async fn send(&mut self, frame: &Frame) -> Result<(), Failure> {
        self.stream.write_all(&frame.encode()).await.map_err(|error| Failure::from(format!("the speech service connection: {error}")))
    }

    async fn reply(&mut self) -> Result<Reply, Failure> {
        loop {
            match self.frames.next_frame() {
                Some(Ok(Frame::Control(value))) => return Reply::from_json(&value).map_err(|why| format!("the speech service sent {why}").into()),
                Some(Ok(Frame::Audio(_))) => continue,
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
