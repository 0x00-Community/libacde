use std::cell::RefCell;

use crate::runtime::{SoundCall, Sounds};

use crate::host::bind;
use crate::host::binding::{Error, ErrorKind, Later, Value};

#[derive(Default)]
struct State {
    sounds: Option<Sounds>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn install(scope: &mut v8::PinScope, natives: v8::Local<v8::Object>, sounds: Sounds) {
    adopt(sounds);
    let sound = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, sound, SOUND);
    bind::set(scope, natives, "sound", sound.into());
}

pub(crate) fn adopt(sounds: Sounds) {
    STATE.with(|s| s.borrow_mut().sounds = Some(sounds));
}

pub fn clear() {
    let state = STATE.with(|s| std::mem::take(&mut *s.borrow_mut()));
    drop(state);
}

fn sounds() -> Result<Sounds, Error> {
    STATE.with(|s| s.borrow().sounds.clone()).ok_or_else(|| Error::new(ErrorKind::Error, "acde.audio: not given to this web"))
}

fn send(call: SoundCall) -> Result<Value, Error> {
    let sounds = sounds()?;
    Ok(Value::Later(Later::new("acde-sound-call", move || sounds.call(call).map(Value::json_or_undefined).map_err(Error::reply))))
}

crate::host::binding::natives! { pub(crate) SOUND:
    "state" => fn state(args) { send(SoundCall::State) }
    "setDefault" => fn set_default(args) { send(SoundCall::SetDefault { id: args.string(0) }) }
    "setVolume" => fn set_volume(args) {
        let id = args.string(0);
        send(SoundCall::SetVolume { id, volume: args.f64(1) })
    }
    "setMuted" => fn set_muted(args) {
        let id = args.string(0);
        send(SoundCall::SetMuted { id, muted: args.bool(1) })
    }
    "setBalance" => fn set_balance(args) {
        let id = args.string(0);
        send(SoundCall::SetBalance { id, balance: args.f64(1) })
    }
    "setPort" => fn set_port(args) {
        let id = args.string(0);
        send(SoundCall::SetPort { id, port: args.string(1) })
    }
    "setProfile" => fn set_profile(args) {
        let card = args.string(0);
        send(SoundCall::SetProfile { card, profile: args.string(1) })
    }
    "moveStream" => fn move_stream(args) {
        let id = args.string(0);
        let device = args.text(1);
        send(SoundCall::MoveStream { id, device })
    }
    "watch" => fn watch(args) {
        let Some(callback) = args.callback(0) else {
            return Err(Error::new(ErrorKind::Type, "acde.audio.watch: the callback is not a function"));
        };
        let sounds = sounds()?;
        let started = std::thread::Builder::new().name("acde-sound-call".into()).spawn(move || {
            if let Err(e) = sounds.listen(move |state: serde_json::Value| callback.call(vec![Value::Json(state)])) {
                log::warn!("acde.audio.watch: {e}");
            }
        });
        started.map_err(|e| Error::new(ErrorKind::Error, format!("acde.audio.watch: {e}")))?;
        Ok(Value::Undefined)
    }
}
