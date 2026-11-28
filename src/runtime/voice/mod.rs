mod doubao;
mod heard;
mod level;
mod local;
mod mic;

use std::sync::{Arc, Mutex};
use std::time::Instant;

use acde_wire::asr::Reason;
use napi::bindgen_prelude::Unknown;
use napi::threadsafe_function::ThreadsafeFunctionCallMode;
use napi::{Env, Error, Result, Status};
use napi_derive::napi;
use serde_json::{Value, json};

use self::heard::Heard;
use crate::runtime::js::JsFn;
use crate::runtime::sync::Locked;

enum Ctl {
    Finish,
    Cancel,
}

#[derive(Clone, Copy)]
enum Backend {
    Local,
    Doubao,
}

impl Backend {
    fn parse(name: Option<&str>) -> Result<Self> {
        match name {
            None | Some("local") => Ok(Backend::Local),
            Some("doubao") => Ok(Backend::Doubao),
            Some(other) => Err(Error::new(Status::InvalidArg, format!("acde:voice: backend is 'local' or 'doubao', not {other:?}"))),
        }
    }
}

#[napi(object)]
pub struct VoiceOptions {
    #[napi(ts_type = "'local' | 'doubao'")]
    pub backend: Option<String>,
    pub hotwords: Option<Vec<String>>,
}

struct Failure {
    message: String,
    reason: Option<Reason>,
}

impl Failure {
    fn because(reason: Reason, message: String) -> Self {
        Self { message, reason: Some(reason) }
    }
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self { message, reason: None }
    }
}

impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        Self { message: message.to_owned(), reason: None }
    }
}

#[derive(Default)]
struct Current {
    id: u32,
    ctl: Option<async_channel::Sender<Ctl>>,
}

#[napi]
pub struct Voice {
    current: Arc<Mutex<Current>>,
}

#[napi]
impl Voice {
    #[napi(constructor)]
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self { current: Arc::default() }
    }

    #[napi(ts_args_type = "onEvent: (event: { type: 'level', value: number } | { type: 'partial', text: string } \
                           | { type: 'final', text: string } | { type: 'error', message: string, reason?: string }) => void, \
                           options?: VoiceOptions")]
    pub fn listen(&self, env: Env, on_event: Unknown, options: Option<VoiceOptions>) -> Result<u32> {
        let backend = Backend::parse(options.as_ref().and_then(|o| o.backend.as_deref()))?;
        let hotwords = options.and_then(|o| o.hotwords).unwrap_or_default();
        let sink: Arc<JsFn<Value>> = Arc::new(JsFn::new(&env, on_event)?);
        let (tx, rx) = async_channel::unbounded();
        let id = {
            let mut current = self.current.locked();
            if let Some(old) = current.ctl.replace(tx)
                && old.try_send(Ctl::Cancel).is_ok()
            {
                log::info!("voice #{}: cancelled by a new recording", current.id);
            }
            current.id = current.id.wrapping_add(1);
            current.id
        };
        log::info!("voice #{id}: recording");
        let current = self.current.clone();
        crate::runtime::rt::spawn(async move {
            crate::runtime::rt::local(move || run(id, backend, hotwords, rx, move |event| sink.notify(event, ThreadsafeFunctionCallMode::NonBlocking))).await;
            let mut current = current.locked();
            if current.id == id {
                current.ctl = None;
            }
        });
        Ok(id)
    }

    #[napi]
    pub fn stop(&self, id: u32) -> bool {
        let current = self.current.locked();
        let stopped = current.id == id && current.ctl.as_ref().is_some_and(|tx| tx.try_send(Ctl::Finish).is_ok());
        if stopped {
            log::info!("voice #{id}: stopped recording, waiting for the result");
        } else {
            log::info!("voice #{id}: stop requested, but it already ended (current #{})", current.id);
        }
        stopped
    }

    #[napi(ts_return_type = "Promise<{ available: true, model: string } | { available: false, reason: string | null, message: string }>")]
    pub async fn check(&self) -> Result<Value> {
        Ok(crate::runtime::rt::local(local::check).await.unwrap_or_else(|| json!({"available": false, "reason": null, "message": "the check stopped"})))
    }
}

async fn run(id: u32, backend: Backend, hotwords: Vec<String>, ctl: async_channel::Receiver<Ctl>, emit: impl Fn(Value)) {
    let started = Instant::now();
    let mut heard = Heard::default();
    let result = match backend {
        Backend::Local => local::session(id, ctl, hotwords, &emit, &mut heard).await,
        Backend::Doubao => doubao::session(id, ctl, &emit, &mut heard).await.map_err(Failure::from),
    };
    let took = started.elapsed().as_secs_f64();
    let audio = heard.seconds();
    match result {
        Ok(Some(text)) => {
            log::info!("voice #{id}: finished, recognized {} chars; took {took:.1} s, received {audio:.1} s of audio", text.chars().count());
            emit(json!({"type": "final", "text": text}));
        }
        Ok(None) => log::info!("voice #{id}: cancelled; took {took:.1} s, received {audio:.1} s of audio"),
        Err(Failure { message, reason }) => {
            log::warn!("voice #{id}: ended with error: {message}; took {took:.1} s, received {audio:.1} s of audio");
            let mut event = json!({"type": "error", "message": message});
            if let Some(reason) = reason {
                event["reason"] = reason.as_str().into();
            }
            emit(event);
        }
    }
}
