use std::collections::HashMap;

use j8::frame::{JsObject, ObjectKind, PropertyKey, Scope, ScopeGlobal, Slot, Value as JsValue, ValueBrand, ValueKind, number_text};
use serde_json::{Value, json};

pub(super) const BACKTRACE: &str = "backtrace";

type Held = ScopeGlobal<'static, ValueBrand>;

enum Object {
    Value(Held),
    Scope(Vec<(String, Held)>),
}

#[derive(Default)]
pub(super) struct Objects {
    next: u64,
    held: HashMap<u64, (Object, Option<String>)>,
}

impl Objects {
    fn keep(&mut self, object: Object, group: Option<&str>) -> String {
        self.next += 1;
        self.held.insert(self.next, (object, group.map(str::to_owned)));
        self.next.to_string()
    }

    pub(super) fn release(&mut self, id: &str) {
        if let Ok(id) = id.parse() {
            self.held.remove(&id);
        }
    }

    pub(super) fn release_group(&mut self, group: &str) {
        self.held.retain(|_, (_, g)| g.as_deref() != Some(group));
    }

    pub(super) fn clear(&mut self) {
        self.held.clear();
    }

    pub(super) fn value<'s>(&self, a: &Scope<'s, '_>, id: &str) -> Option<JsValue<'s>> {
        match self.held.get(&id.parse().ok()?)? {
            (Object::Value(held), _) => Some(a.local(held)),
            (Object::Scope(_), _) => None,
        }
    }

    pub(super) fn scope<'s>(&mut self, a: &Scope<'s, '_>, variables: Vec<(Box<str>, JsValue<'s>)>, group: &str) -> Value {
        let held = variables.into_iter().map(|(name, v)| (name.into(), a.global(v))).collect();
        let id = self.keep(Object::Scope(held), Some(group));
        json!({"type": "object", "className": "Object", "description": "Object", "objectId": id})
    }

    pub(super) fn remote<'s>(&mut self, a: &mut Scope<'s, '_>, v: JsValue<'s>, group: Option<&str>, by_value: bool) -> Value {
        let mut remote = describe(a, v);
        if by_value && let Some(o) = v.as_object() {
            remote["value"] = plain(a, o, 0);
        } else if matches!(v.kind(), ValueKind::Object(_) | ValueKind::Symbol(_)) {
            remote["objectId"] = self.keep(Object::Value(a.global(v)), group).into();
        }
        remote
    }

    pub(super) fn properties<'s>(&mut self, a: &mut Scope<'s, '_>, id: &str, own: bool, accessors: bool, group: Option<&str>) -> Option<Value> {
        let target = match &self.held.get(&id.parse().ok()?)?.0 {
            Object::Scope(variables) => {
                let variables: Vec<(String, JsValue<'s>)> = variables.iter().map(|(name, held)| (name.clone(), a.local(held))).collect();
                let result = variables.into_iter().map(|(name, v)| {
                    let value = self.remote(a, v, group, false);
                    json!({"name": name, "value": value, "writable": true, "configurable": false, "enumerable": true, "isOwn": true})
                });
                return Some(json!({"result": result.collect::<Vec<_>>()}));
            }
            Object::Value(held) => a.local(held).as_object()?,
        };
        let proxy = match &target.borrow().kind {
            ObjectKind::Proxy(p) => Some((p.handler, p.target)),
            _ => None,
        };
        if let Some((handler, target)) = proxy {
            let internal = [("[[Handler]]", handler), ("[[Target]]", target)].map(|(name, o)| {
                let value = o.map_or_else(|| json!({"type": "object", "subtype": "null", "value": null}), |o| self.remote(a, JsValue::Object(o), group, false));
                json!({"name": name, "value": value})
            });
            return Some(json!({"result": [], "internalProperties": internal}));
        }
        let mut result = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut at = Some(target);
        let mut is_own = true;
        while let Some(o) = at {
            for key in a.own_property_keys(o).unwrap_or_default() {
                let (name, symbol) = match &key {
                    PropertyKey::String(s) => (String::from(&***s), None),
                    PropertyKey::Symbol(s) => (String::from(&**a.symbol_descriptive(*s)), Some(JsValue::Symbol(*s))),
                };
                if !seen.insert(name.clone()) {
                    continue;
                }
                let Ok(Some(p)) = a.get_own_property(o, key.key()) else { continue };
                let mut entry = json!({"name": name, "configurable": p.configurable, "enumerable": p.enumerable, "isOwn": is_own});
                match p.slot {
                    Slot::Data(_) if accessors => continue,
                    Slot::Data(v) => {
                        entry["value"] = self.remote(a, v, group, false);
                        entry["writable"] = p.writable.into();
                    }
                    Slot::Accessor { get, set } => {
                        for (field, f) in [("get", get), ("set", set)] {
                            entry[field] = f.map_or_else(|| json!({"type": "undefined"}), |f| self.remote(a, JsValue::Object(f), group, false));
                        }
                    }
                }
                if let Some(symbol) = symbol {
                    entry["symbol"] = self.remote(a, symbol, group, false);
                }
                result.push(entry);
            }
            if own {
                break;
            }
            at = a.get_prototype_of(o).ok().flatten();
            is_own = false;
        }
        let mut answer = json!({"result": result});
        if own
            && !accessors
            && let Ok(Some(proto)) = a.get_prototype_of(target)
        {
            answer["internalProperties"] = json!([{"name": "[[Prototype]]", "value": self.remote(a, JsValue::Object(proto), group, false)}]);
        }
        Some(answer)
    }
}

const EXACT: f64 = 9_007_199_254_740_992.0;

fn number(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() < EXACT { json!(x as i64) } else { json!(x) }
}

fn describe<'s>(a: &mut Scope<'s, '_>, v: JsValue<'s>) -> Value {
    match v.kind() {
        ValueKind::Undefined | ValueKind::Uninit => json!({"type": "undefined"}),
        ValueKind::Null => json!({"type": "object", "subtype": "null", "value": null}),
        ValueKind::Bool(b) => json!({"type": "boolean", "value": b}),
        ValueKind::Number(x) if x.is_finite() && !(x == 0.0 && x.is_sign_negative()) => {
            json!({"type": "number", "value": number(x), "description": &*number_text(x)})
        }
        ValueKind::Number(x) => {
            let text = if x == 0.0 { String::from("-0") } else { String::from(&*number_text(x)) };
            json!({"type": "number", "unserializableValue": text, "description": text})
        }
        ValueKind::String(s) => json!({"type": "string", "value": &**s}),
        ValueKind::Symbol(s) => json!({"type": "symbol", "description": &**a.symbol_descriptive(s)}),
        ValueKind::BigInt(_) => {
            let text = a.describe(v);
            json!({"type": "bigint", "unserializableValue": text, "description": text})
        }
        ValueKind::Object(o) => object(a, o),
    }
}

fn object<'s>(a: &mut Scope<'s, '_>, o: JsObject<'s>) -> Value {
    let class = class_name(a, o);
    let (subtype, description) = {
        let data = o.borrow();
        let own = |key: &str| data.get_own(a.mc, key).and_then(|p| p.value());
        match &data.kind {
            ObjectKind::Array => (Some("array"), format!("{class}({})", own("length").and_then(JsValue::as_number).unwrap_or(0.0))),
            ObjectKind::Error(_) => (Some("error"), own("stack").and_then(|s| s.as_string().map(|s| String::from(&**s))).unwrap_or_else(|| class.clone())),
            ObjectKind::RegExp(_) => (Some("regexp"), class.clone()),
            ObjectKind::Date(_) => (Some("date"), class.clone()),
            ObjectKind::Map(_) => (Some("map"), class.clone()),
            ObjectKind::Set(_) => (Some("set"), class.clone()),
            ObjectKind::Promise { .. } => (Some("promise"), class.clone()),
            ObjectKind::Proxy(_) => (Some("proxy"), String::from("Proxy")),
            ObjectKind::TypedArray(..) => (Some("typedarray"), class.clone()),
            ObjectKind::ArrayBuffer(_) => (Some("arraybuffer"), class.clone()),
            ObjectKind::DataView(_) => (Some("dataview"), class.clone()),
            ObjectKind::WeakRef(_) => (Some("weakref"), class.clone()),
            kind if kind.is_callable() => {
                (None, format!("function {}()", own("name").and_then(|n| n.as_string().map(|n| String::from(&**n))).unwrap_or_default()))
            }
            _ => (None, class.clone()),
        }
    };
    let kind = if o.borrow().kind.is_callable() { "function" } else { "object" };
    let mut remote = json!({"type": kind, "className": class, "description": description});
    if let Some(subtype) = subtype {
        remote["subtype"] = subtype.into();
    }
    remote
}

fn class_name<'s>(a: &mut Scope<'s, '_>, o: JsObject<'s>) -> String {
    if o.borrow().kind.is_callable() {
        return String::from("Function");
    }
    let named = |a: &mut Scope<'s, '_>, o: JsObject<'s>| {
        let proto = o.borrow().proto()?;
        let constructor = proto.borrow().get_own(a.mc, "constructor")?.value()?.as_object()?;
        let name = constructor.borrow().get_own(a.mc, "name")?.value()?;
        name.as_string().map(|n| String::from(&**n)).filter(|n| !n.is_empty())
    };
    named(a, o).unwrap_or_else(|| String::from("Object"))
}

fn plain<'s>(a: &mut Scope<'s, '_>, o: JsObject<'s>, depth: usize) -> Value {
    if depth > 16 {
        return Value::Null;
    }
    let array = matches!(o.borrow().kind, ObjectKind::Array);
    let mut fields = serde_json::Map::new();
    let mut items = Vec::new();
    for key in a.own_property_keys(o).unwrap_or_default() {
        let PropertyKey::String(name) = &key else { continue };
        let Ok(Some(p)) = a.get_own_property(o, key.key()) else { continue };
        let (Slot::Data(v), true) = (p.slot, p.enumerable) else { continue };
        let item = match v.kind() {
            ValueKind::Object(inner) if !inner.borrow().kind.is_callable() => plain(a, inner, depth + 1),
            _ => describe(a, v).get("value").cloned().unwrap_or(Value::Null),
        };
        match array {
            true if name.parse::<usize>().is_ok() => items.push(item),
            true => {}
            false => _ = fields.insert(String::from(&***name), item),
        }
    }
    if array { Value::Array(items) } else { Value::Object(fields) }
}
