mod doubao;
mod heard;
mod local;

use std::sync::{Arc, Mutex};
use std::time::Instant;

use acde_wire::asr::{Client, Reason, Start};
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Backend {
    Auto,
    Local,
    Doubao,
}

impl Backend {
    fn parse(name: Option<&str>) -> Result<Self> {
        match name {
            None | Some("auto") => Ok(Backend::Auto),
            Some("local") => Ok(Backend::Local),
            Some("doubao") => Ok(Backend::Doubao),
            Some(other) => Err(Error::new(Status::InvalidArg, format!("acde:voice: backend is 'auto', 'local' or 'doubao', not {other:?}"))),
        }
    }
}

#[napi(object)]
pub struct VoiceOptions {
    #[napi(ts_type = "'auto' | 'local' | 'doubao'")]
    pub backend: Option<String>,
    pub hotwords: Option<Vec<String>>,
    pub name: Option<String>,
}

#[derive(Debug)]
struct Failure {
    message: String,
    reason: Option<Reason>,
    tried: Vec<(&'static str, Option<Reason>, String)>,
}

impl Failure {
    fn because(reason: Reason, message: String) -> Self {
        Self { message, reason: Some(reason), tried: Vec::new() }
    }

    fn after_local(local: Failure, doubao: Failure) -> Self {
        Self {
            message: format!("local: {}; doubao: {}", local.message, doubao.message),
            reason: local.reason,
            tried: vec![("local", local.reason, local.message), ("doubao", doubao.reason, doubao.message)],
        }
    }

    fn event(&self) -> Value {
        let mut event = json!({"type": "error", "message": self.message});
        if let Some(reason) = self.reason {
            event["reason"] = reason.as_str().into();
        }
        if !self.tried.is_empty() {
            let tried = self.tried.iter().map(|(backend, reason, message)| {
                let mut entry = json!({"backend": backend, "message": message});
                if let Some(reason) = reason {
                    entry["reason"] = reason.as_str().into();
                }
                entry
            });
            event["failures"] = tried.collect();
        }
        event
    }
}

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self { message, reason: None, tried: Vec::new() }
    }
}

impl From<&str> for Failure {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

fn backend_event(backend: &str, model: Option<&str>, instead_of_local: Option<&Failure>) -> Value {
    let mut event = json!({"type": "backend", "backend": backend});
    if let Some(model) = model {
        event["model"] = model.into();
    }
    if let Some(local) = instead_of_local {
        event["fallback"] = json!({"from": "local", "message": local.message});
        if let Some(reason) = local.reason {
            event["fallback"]["reason"] = reason.as_str().into();
        }
    }
    event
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
                           | { type: 'final', text: string } | { type: 'backend', backend: string, model?: string, fallback?: object } \
                           | { type: 'error', message: string, reason?: string, failures?: object[] }) => void, \
                           options?: VoiceOptions")]
    pub fn listen(&self, env: Env, on_event: Unknown, options: Option<VoiceOptions>) -> Result<u32> {
        let backend = Backend::parse(options.as_ref().and_then(|o| o.backend.as_deref()))?;
        let (hotwords, name) = options.map(|o| (o.hotwords.unwrap_or_default(), o.name)).unwrap_or_default();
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
            let start = Start { client: Client::Voice, hotwords, recognize: true, name };
            crate::runtime::rt::local(move || run(id, backend, start, rx, move |event| sink.notify(event, ThreadsafeFunctionCallMode::NonBlocking))).await;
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

async fn run(id: u32, backend: Backend, start: Start, ctl: async_channel::Receiver<Ctl>, emit: impl Fn(Value)) {
    let started = Instant::now();
    let mut heard = Heard::default();
    let result = recognize(id, backend, start, ctl, &emit, &mut heard).await;
    let took = format!("took {:.1} s{}", started.elapsed().as_secs_f64(), heard.summary());
    match result {
        Ok(Some(text)) => {
            log::info!("voice #{id}: finished, recognized {} chars; {took}", text.chars().count());
            emit(json!({"type": "final", "text": text}));
        }
        Ok(None) => log::info!("voice #{id}: cancelled; {took}"),
        Err(failure) => {
            log::warn!("voice #{id}: ended with error: {}; {took}", failure.message);
            emit(failure.event());
        }
    }
}

async fn recognize(
    id: u32,
    backend: Backend,
    start: Start,
    ctl: async_channel::Receiver<Ctl>,
    emit: &impl Fn(Value),
    heard: &mut Heard,
) -> std::result::Result<Option<String>, Failure> {
    if backend == Backend::Doubao {
        emit(backend_event("doubao", None, None));
        return doubao::session(id, ctl, start.name, emit, heard).await;
    }
    match local::open().await {
        Ok((service, model)) => {
            log::info!("voice #{id}: local recognition with {model}");
            emit(backend_event("local", Some(&model), None));
            local::session(id, service, ctl, start, emit).await
        }
        Err(local) if backend == Backend::Auto => {
            log::info!("voice #{id}: local recognition unavailable ({}), using Doubao", local.message);
            emit(backend_event("doubao", None, Some(&local)));
            doubao::session(id, ctl, start.name, emit, heard).await.map_err(|doubao| Failure::after_local(local, doubao))
        }
        Err(local) => Err(local),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_backend_defaults_to_auto() {
        assert_eq!(Backend::parse(None).ok(), Some(Backend::Auto));
        assert_eq!(Backend::parse(Some("local")).ok(), Some(Backend::Local));
        assert_eq!(Backend::parse(Some("doubao")).ok(), Some(Backend::Doubao));
        assert!(Backend::parse(Some("cloud")).is_err());
    }

    #[test]
    fn a_fallback_names_why_local_was_not_used() {
        let local = Failure::because(Reason::ModelMissing, "no model".into());
        assert_eq!(
            backend_event("doubao", None, Some(&local)),
            json!({"type": "backend", "backend": "doubao", "fallback": {"from": "local", "reason": "model-missing", "message": "no model"}})
        );
        assert_eq!(backend_event("local", Some("zipformer"), None), json!({"type": "backend", "backend": "local", "model": "zipformer"}));
    }

    #[test]
    fn when_both_fail_the_error_carries_both() {
        let both = Failure::after_local(Failure::because(Reason::ServiceMissing, "no socket".into()), "offline".into());
        assert_eq!(
            both.event(),
            json!({
                "type": "error",
                "message": "local: no socket; doubao: offline",
                "reason": "service-missing",
                "failures": [
                    {"backend": "local", "reason": "service-missing", "message": "no socket"},
                    {"backend": "doubao", "message": "offline"},
                ],
            })
        );
        assert_eq!(Failure::from("x").event(), json!({"type": "error", "message": "x"}));
    }
}
