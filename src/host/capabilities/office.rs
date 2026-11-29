use std::cell::RefCell;

use crate::runtime::{OfficeCall, OfficeService};

use crate::host::bind;
use crate::host::binding::{Args, Error, ErrorKind, Later, Value};

const NOT_GIVEN: &str = "acde.office: not given to this web";
const UNSERIALIZABLE: &str = "undefined";

thread_local! {
    static SERVICE: RefCell<Option<OfficeService>> = const { RefCell::new(None) };
}

pub fn install(scope: &mut v8::PinScope, natives: v8::Local<v8::Object>, office: OfficeService) {
    adopt(office);
    let object = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, object, OFFICE);
    bind::set(scope, natives, "office", object.into());
}

pub(crate) fn adopt(office: OfficeService) {
    SERVICE.with(|o| *o.borrow_mut() = Some(office));
}

#[cfg(feature = "engine-j8")]
pub fn clear() {
    let office = SERVICE.with(|o| o.borrow_mut().take());
    drop(office);
}

fn send(call: OfficeCall) -> Result<Value, Error> {
    let office = SERVICE.with(|o| o.borrow().clone()).ok_or_else(|| Error::new(ErrorKind::Error, NOT_GIVEN))?;
    Ok(Value::Later(Later::new("acde-office", move || office.call(call).map(Value::Json).map_err(Error::reply))))
}

fn text(args: &mut dyn Args, i: usize) -> Option<String> {
    args.given(i).then(|| args.string(i))
}

fn body(args: &mut dyn Args, i: usize) -> Option<serde_json::Value> {
    if !args.given(i) {
        return None;
    }
    Some(args.json(i).unwrap_or_else(|| serde_json::Value::String(UNSERIALIZABLE.into())))
}

crate::host::binding::natives! { pub(crate) OFFICE:
    "server" => fn server(args) { send(OfficeCall::Server) }
    "state" => fn state(args) {
        let (root, dir, path) = (text(args, 0), text(args, 1), text(args, 2));
        send(OfficeCall::State { root, dir, path })
    }
    "openLent" => fn open_lent(args) { send(OfficeCall::Lent { name: args.string(0) }) }
    "status" => fn status(args) { send(OfficeCall::Status { key: args.string(0) }) }
    "save" => fn save(args) { send(OfficeCall::Save { body: body(args, 0) }) }
    "new" => fn create(args) { send(OfficeCall::New { body: body(args, 0) }) }
}
