use std::time::{Duration, Instant};

use j8::frame::{Error, ErrorKind, JsObject, Scope, ScopeGlobal, Settle, Value, ValueBrand};
use serde_json::json;

use super::{NOT_FOUND, with};
use crate::host::inspector::devtools::{QUEUED, reloading};

const HANDLER_WAIT: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct Page {
    handler: Option<ScopeGlobal<'static, ValueBrand>>,
    waiting: Vec<(u32, String)>,
    until: Option<Instant>,
}

pub(crate) fn install<'s>(a: &Scope<'s, '_>, host: JsObject<'s>) {
    j8::Glue::function(a, host, "devtoolsHandler", register, 1);
    j8::Glue::function(a, host, "devtoolsSend", reply, 2);
}

fn register<'s>(a: &mut Scope<'s, '_>, _: Value<'s>, args: &[Value<'s>]) -> Result<Value<'s>, Error> {
    let Some(callback) = args.first().copied().filter(|v| a.is_callable(*v)) else {
        return Err(a.throw(ErrorKind::Type, "devtoolsHandler: the handler is a function"));
    };
    let Some((name, waiting)) = with(|state| {
        state.page.handler = Some(a.global(callback));
        state.page.until = None;
        (state.name.clone(), std::mem::take(&mut state.page.waiting))
    }) else {
        return Ok(Value::Undefined);
    };
    if !waiting.is_empty() {
        j8::Glue::spawn(a, async move {
            let settle: Settle = Box::new(move |a| {
                for (session, text) in waiting {
                    message(a, session, text);
                }
                Ok(Value::Undefined)
            });
            settle
        })?;
    }
    Ok(a.string(&name).into())
}

fn reply<'s>(a: &mut Scope<'s, '_>, _: Value<'s>, args: &[Value<'s>]) -> Result<Value<'s>, Error> {
    if let [session, value, ..] = args
        && let Some(session) = session.as_number()
        && (0.0..=f64::from(u32::MAX)).contains(&session)
        && session.fract() == 0.0
        && let Some(sink) = with(|state| state.sessions.get(&(session as u32)).map(|session| session.sink.clone())).flatten()
    {
        sink(String::from(&**a.to_string(*value)?));
    }
    Ok(Value::Undefined)
}

fn call<'s>(a: &mut Scope<'s, '_>, handler: Value<'s>, session: u32, text: Value<'s>) {
    if let Err(error) = a.call(handler, Value::Undefined, &[Value::Number(f64::from(session)), text]) {
        let _ = a.take_exception();
        log::warn!("devtools page handler: {error}");
    }
}

pub(super) fn message(a: &mut Scope<'_, '_>, session: u32, text: String) {
    let Some((handler, pending, sink)) = with(|state| {
        let sink = state.sessions.get(&session)?.sink.clone();
        let page = &state.page;
        Some((page.handler.as_ref().map(|handler| a.local(handler)), page.until.is_some_and(|until| until > Instant::now()), sink))
    }).flatten() else { return };
    if let Some(handler) = handler {
        let text = a.string(&text);
        call(a, handler, session, text.into());
    } else if pending {
        with(|state| {
            if state.page.waiting.len() == QUEUED {
                sink(reloading(&text));
            } else {
                state.page.waiting.push((session, text));
            }
        });
    } else {
        sink(not_found(&text));
    }
}

pub(super) fn expect(a: &mut Scope<'_, '_>) {
    let until = Instant::now() + HANDLER_WAIT;
    if !with(|state| {
        if state.page.handler.is_some() || state.page.until.is_some() {
            return false;
        }
        state.page.until = Some(until);
        true
    }).unwrap_or(false) { return }
    let result = j8::Glue::spawn(a, async move {
        async_io::Timer::at(until).await;
        let settle: Settle = Box::new(move |a| {
            let waiting = with(|state| {
                if state.page.until != Some(until) { return Vec::new() }
                state.page.until = None;
                std::mem::take(&mut state.page.waiting)
            }).unwrap_or_default();
            for (session, text) in waiting {
                message(a, session, text);
            }
            Ok(Value::Undefined)
        });
        settle
    });
    if result.is_err() {
        let _ = a.take_exception();
        with(|state| state.page.until = None);
    }
}

pub(super) fn disconnected(a: &mut Scope<'_, '_>, session: u32) {
    let handler = with(|state| {
        state.page.waiting.retain(|(id, _)| *id != session);
        state.page.handler.as_ref().map(|handler| a.local(handler))
    }).flatten();
    if let Some(handler) = handler {
        call(a, handler, session, Value::Null);
    }
}

fn not_found(text: &str) -> String {
    let request: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    let method = request["method"].as_str().unwrap_or_default();
    let mut answer = json!({"id": request["id"], "error": {"code": NOT_FOUND, "message": format!("'{method}' wasn't found")}});
    if let Some(session) = request.get("sessionId") {
        answer["sessionId"] = session.clone();
    }
    answer.to_string()
}
