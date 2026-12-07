use std::time::{SystemTime, UNIX_EPOCH};

use j8::frame::{Error, Scope, Value};
use serde_json::json;

use super::{CONTEXT, send, with};

fn publish<'s>(a: &mut Scope<'s, '_>, kind: &str, args: &[Value<'s>]) {
    with(|state| {
        if !state.sessions.values().any(|session| session.runtime) {
            return;
        }
        let args: Vec<_> = args.iter().map(|arg| state.objects.remote(a, *arg, Some("console"), false)).collect();
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64() * 1000.0;
        let event = json!({"type": kind, "args": args, "executionContextId": CONTEXT, "timestamp": timestamp});
        for session in state.sessions.values().filter(|session| session.runtime) {
            send(session, "Runtime.consoleAPICalled", &event);
        }
    });
}

macro_rules! methods {
    ($($rust:ident => ($name:literal, $event:literal)),+ $(,)?) => {
        $(
            fn $rust<'s>(a: &mut Scope<'s, '_>, _: Value<'s>, args: &[Value<'s>]) -> Result<Value<'s>, Error> {
                publish(a, $event, args);
                Ok(Value::Undefined)
            }
        )+

        pub(super) fn install(a: &mut Scope<'_, '_>) -> Result<(), Error> {
            let console = a.object();
            $(j8::Glue::function(a, console, $name, $rust, 0);)+
            j8::Glue::function(a, console, "assert", assertion, 0);
            a.set_named(a.context.global.into(), "console", console.into())
        }
    };
}

methods! {
    log => ("log", "log"),
    debug => ("debug", "debug"),
    info => ("info", "info"),
    warn => ("warn", "warning"),
    error => ("error", "error"),
    dir => ("dir", "dir"),
    dirxml => ("dirxml", "dirxml"),
    table => ("table", "table"),
    trace => ("trace", "trace"),
    group => ("group", "startGroup"),
    collapsed => ("groupCollapsed", "startGroupCollapsed"),
    group_end => ("groupEnd", "endGroup"),
    clear => ("clear", "clear"),
}

fn assertion<'s>(a: &mut Scope<'s, '_>, _: Value<'s>, args: &[Value<'s>]) -> Result<Value<'s>, Error> {
    let (condition, rest) = args.split_first().map_or((Value::Undefined, &[][..]), |(condition, rest)| (*condition, rest));
    if !a.to_boolean(condition) {
        publish(a, "assert", rest);
    }
    Ok(Value::Undefined)
}
