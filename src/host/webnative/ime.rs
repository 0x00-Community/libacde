use crate::host::binding::{Args, Error, ErrorKind, Value};

use super::STATE;
use super::surface::{truthy, type_error};

fn ime_answer(a: &mut dyn Args, f: impl FnOnce(&mut dyn Args, &crate::runtime::Ime) -> Result<Option<bool>, String>) -> Result<Value, Error> {
    let id = a.u32(0);
    let answer = STATE.with(|s| s.borrow().imes.get(&id).map(|ime| f(a, ime)));
    match answer {
        None => Err(Error::new(ErrorKind::Error, "Ime: closed")),
        Some(Err(e)) => Err(Error::new(ErrorKind::Error, e)),
        Some(Ok(answer)) => Ok(answer.map_or(Value::Undefined, Value::from)),
    }
}

crate::host::binding::natives! { pub(crate) IME:
    "open" => fn ime_open(a) {
        let callback = a.callback(0).ok_or_else(|| type_error("Ime: the callback is not a function"))?;
        let ime = crate::runtime::Ime::open(move |event| _ = callback.call(vec![Value::Json(event)])).map_err(|e| Error::new(ErrorKind::Error, e))?;
        let backend = ime.backend();
        let id = STATE.with(|s| s.borrow_mut().imes.add(ime));
        Ok(Value::Object(vec![("id", id.into()), ("backend", backend.into())]))
    }
    "focusIn" => fn ime_focus_in(a) { ime_answer(a, |_, ime| ime.focus_in().map(|()| None)) }
    "focusOut" => fn ime_focus_out(a) { ime_answer(a, |_, ime| ime.focus_out().map(|()| None)) }
    "reset" => fn ime_reset(a) { ime_answer(a, |_, ime| ime.reset().map(|()| None)) }
    "setCursorRect" => fn ime_set_cursor_rect(a) {
        ime_answer(a, |a, ime| {
            let [x, y, w, h] = [1, 2, 3, 4].map(|i| a.f64(i) as i32);
            ime.set_cursor_rect(x, y, w, h).map(|()| None)
        })
    }
    "setSurroundingText" => fn ime_set_surrounding_text(a) {
        ime_answer(a, |a, ime| {
            let text = a.string(1);
            let (cursor, anchor) = (a.f64(2) as u32, a.f64(3) as u32);
            ime.set_surrounding_text(text, cursor, anchor).map(|()| None)
        })
    }
    "setCapability" => fn ime_set_capability(a) {
        ime_answer(a, |a, ime| {
            let options = a.input(1);
            let capability = crate::runtime::ImeCapability {
                preedit: truthy(options.get("preedit")),
                surrounding_text: truthy(options.get("surroundingText")),
                password: truthy(options.get("password")),
                client_panel: truthy(options.get("clientPanel")),
            };
            ime.set_capability(capability).map(|()| None)
        })
    }
    "processKey" => fn ime_process_key(a) {
        ime_answer(a, |a, ime| {
            let [keysym, keycode, state] = [1, 2, 3].map(|i| a.f64(i) as u32);
            let release = a.bool(4);
            ime.process_key(keysym, keycode, state, release).map(Some)
        })
    }
    "selectCandidate" => fn ime_select_candidate(a) {
        ime_answer(a, |a, ime| {
            let index = a.f64(1) as i32;
            ime.select_candidate(index).map(|()| None)
        })
    }
    "prevPage" => fn ime_prev_page(a) { ime_answer(a, |_, ime| ime.prev_page().map(|()| None)) }
    "nextPage" => fn ime_next_page(a) { ime_answer(a, |_, ime| ime.next_page().map(|()| None)) }
    "close" => fn ime_close(a) {
        let id = a.u32(0);
        let Some(ime) = STATE.with(|s| s.borrow_mut().imes.remove(&id)) else { return Ok(Value::Undefined) };
        ime.close().map_err(|e| Error::new(ErrorKind::Error, e))?;
        Ok(Value::Undefined)
    }
}
