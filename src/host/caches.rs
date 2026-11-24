use std::cell::RefCell;
use std::sync::Arc;

use crate::storage::Lease;
use crate::storage::caches::{Entry, Headers, Operation, Query};

use crate::host::binding::{Error, ErrorKind, Executor, Input, Later, Value};
use crate::host::{bind, offload};

thread_local! {
    static LEASE: RefCell<Option<Lease>> = const { RefCell::new(None) };
    static QUEUE: RefCell<Option<Arc<offload::Queue>>> = const { RefCell::new(None) };
}

fn queue() -> Result<Arc<dyn Executor>, Error> {
    if let Some(existing) = QUEUE.with(|q| q.borrow().clone()) {
        return Ok(existing);
    }
    let queue = offload::Queue::new("acde-caches").map_err(|e| Error::new(ErrorKind::Error, format!("caches: no thread ({e})")))?;
    let queue = Arc::new(queue);
    QUEUE.with(|q| *q.borrow_mut() = Some(queue.clone()));
    Ok(queue)
}

pub fn install(scope: &mut v8::PinScope, storage: v8::Local<v8::Object>, lease: Lease) {
    adopt(lease);
    let caches = v8::Object::new(scope);
    crate::host::binding::v8::install(scope, caches, CACHES);
    bind::set(scope, storage, "caches", caches.into());
}

pub(crate) fn adopt(lease: Lease) {
    LEASE.with(|l| *l.borrow_mut() = Some(lease));
}

pub fn clear() {
    let lease = LEASE.with(|l| l.borrow_mut().take());
    let queue = QUEUE.with(|q| q.borrow_mut().take());
    drop((lease, queue));
}

fn lease() -> Result<Lease, Error> {
    LEASE.with(|l| l.borrow().clone()).ok_or_else(|| Error::new(ErrorKind::Error, "caches: released"))
}

fn headers(value: Option<&Input>) -> Headers {
    let Some(Input::Array(list)) = value else { return Vec::new() };
    list.iter()
        .filter_map(|pair| {
            let Input::Array(pair) = pair else { return None };
            Some((pair.first()?.text(), pair.get(1)?.text()))
        })
        .collect()
}

fn string(object: &Input, name: &str) -> Option<String> {
    object.get(name).and_then(Input::as_str).map(str::to_owned)
}

fn flag(object: &Input, name: &str) -> bool {
    object.get(name).is_some_and(Input::is_true)
}

fn query_of(object: &Input) -> Option<Query> {
    object.is_object().then(|| Query {
        url: string(object, "url").unwrap_or_default(),
        method: string(object, "method").unwrap_or_else(|| "GET".into()),
        headers: headers(object.get("headers")),
        ignore_search: flag(object, "ignoreSearch"),
        ignore_method: flag(object, "ignoreMethod"),
        ignore_vary: flag(object, "ignoreVary"),
    })
}

fn entry_of(object: &Input) -> Option<Entry> {
    if !object.is_object() {
        return None;
    }
    Some(Entry {
        url: string(object, "url")?,
        method: string(object, "method").unwrap_or_else(|| "GET".into()),
        request_headers: headers(object.get("requestHeaders")),
        response: string(object, "response")?,
        response_headers: headers(object.get("responseHeaders")),
        body: object.get("body").and_then(Input::bytes).map(<[u8]>::to_vec).unwrap_or_default(),
    })
}

fn js_headers(headers: &Headers) -> Value {
    Value::Array(headers.iter().map(|(name, value)| Value::Array(vec![name.as_str().into(), value.as_str().into()])).collect())
}

fn unknown(message: String) -> Error {
    Error::failure(message, None, "UnknownError")
}

fn later(work: impl FnOnce(Lease) -> Result<Value, String> + Send + 'static) -> Result<Value, Error> {
    let lease = lease()?;
    Ok(Value::Later(Later::on(queue()?, move || work(lease).map_err(unknown))))
}

crate::host::binding::natives! { pub(crate) CACHES:
    "names" => fn names(args) {
        later(|lease| lease.caches().names().map(|names| Value::Array(names.iter().map(|n| Value::Utf16(n.to_vec())).collect())).map_err(|e| e.to_string()))
    }
    "has" => fn has(args) {
        let lease = lease()?;
        let name: Box<[u16]> = args.utf16(0).into();
        let queue = queue()?;
        Ok(Value::Later(Later::on(queue, move || lease.caches().has(&name).map(Value::from).map_err(|e| unknown(e.to_string())))))
    }
    "open" => fn open(args) {
        let lease = lease()?;
        let name: Box<[u16]> = args.utf16(0).into();
        let queue = queue()?;
        Ok(Value::Later(Later::on(queue, move || lease.caches().open_cache(&name).map(|id| (id as f64).into()).map_err(|e| unknown(e.to_string())))))
    }
    "delete" => fn delete(args) {
        let lease = lease()?;
        let name: Box<[u16]> = args.utf16(0).into();
        let queue = queue()?;
        Ok(Value::Later(Later::on(queue, move || lease.caches().delete_cache(&name).map(Value::from).map_err(|e| unknown(e.to_string())))))
    }
    "query" => fn query(args) {
        let lease = lease()?;
        let cache = match args.input(0) {
            Input::Number(n) => Some(n as i64),
            _ => None,
        };
        let wanted = query_of(&args.input(1));
        let first = matches!(args.input(2), Input::Bool(true));
        let queue = queue()?;
        Ok(Value::Later(Later::on(queue, move || {
            let entries = lease.caches().query(cache, wanted.as_ref(), first).map_err(|e| unknown(e.to_string()))?;
            Ok(Value::Array(
                entries
                    .into_iter()
                    .map(|e| {
                        Value::Object(vec![
                            ("url", e.url.into()),
                            ("method", e.method.into()),
                            ("requestHeaders", js_headers(&e.request_headers)),
                            ("response", e.response.into()),
                            ("responseHeaders", js_headers(&e.response_headers)),
                            ("body", e.body.into()),
                        ])
                    })
                    .collect(),
            ))
        })))
    }
    "batch" => fn batch(args) {
        let lease = lease()?;
        let cache = args.f64(0) as i64;
        let Input::Array(list) = args.input(1) else { return Err(Error::new(ErrorKind::Type, "caches.batch: a list of operations")) };
        let mut operations = Vec::new();
        for item in list.iter().filter(|item| item.is_object()) {
            let kind = string(item, "type").unwrap_or_default();
            let operation = match kind.as_str() {
                "delete" => item.get("query").and_then(query_of).map(Operation::Delete),
                "put" => item.get("entry").and_then(entry_of).map(Operation::Put),
                _ => None,
            };
            match operation {
                Some(operation) => operations.push(operation),
                None => return Err(Error::new(ErrorKind::Type, "caches.batch: an operation is malformed")),
            }
        }
        let queue = queue()?;
        Ok(Value::Later(Later::on(queue, move || {
            let outcomes = lease.caches().batch(cache, &operations).map_err(|e| unknown(e.to_string()))?;
            Ok(Value::Array(outcomes.into_iter().map(Value::from).collect()))
        })))
    }
}
