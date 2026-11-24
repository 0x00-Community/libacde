use std::cell::RefCell;

use j8::Rest;
use j8::frame::{Error, ErrorKind, Scope, Value};

use crate::host::dom::natives::{Floats, Id, Ids, ns, pinned, quads};
use crate::render::{Dom, NONE};

thread_local! {
    static DOC: RefCell<Option<(crate::render::Document, Dom)>> = const { RefCell::new(None) };
}

pub(super) fn create(width: u32, height: u32, scale: f32, resources: Vec<crate::render::Resource>, dark: bool) -> Result<(), String> {
    crate::host::dom::adopt_resources(resources.clone());
    super::modules::set_resources(resources.clone());
    let name = super::with_start(|start| start.name.clone());
    let options = crate::render::Options { base_url: Some("http://acde.local/".into()), resources: Some(resources), dark, name, ..Default::default() };
    let document = crate::render::Document::new(width, height, scale, &options).map_err(|e| format!("createDocument: {e}"))?;
    let dom = document.dom();
    DOC.with(|d| *d.borrow_mut() = Some((document, dom)));
    Ok(())
}

pub(super) fn render_handle() -> Option<crate::render::RenderHandle> {
    DOC.with(|d| d.borrow().as_ref().map(|(document, _)| document.handle()))
}

pub(super) fn with_dom<R>(f: impl FnOnce(&Dom) -> R) -> Option<R> {
    DOC.with(|d| d.borrow().as_ref().map(|(_, dom)| f(dom)))
}

pub(super) fn clear() {
    let doc = DOC.with(|d| d.borrow_mut().take());
    drop(doc);
}

fn arg<'s>(args: &Rest<'s>, i: i32) -> Value<'s> {
    usize::try_from(i).ok().and_then(|i| args.0.get(i).copied()).unwrap_or(Value::Undefined)
}

fn settled<T>(a: &mut Scope<'_, '_>, result: Result<T, Error>) -> Option<T> {
    result.inspect_err(|_| _ = a.take_exception()).ok()
}

fn f<'s>(scope: &mut Scope<'s, '_>, args: &Rest<'s>, i: i32) -> f64 {
    let value = scope.to_number(arg(args, i));
    settled(scope, value).unwrap_or(f64::NAN)
}

fn id<'s>(scope: &mut Scope<'s, '_>, args: &Rest<'s>, i: i32) -> u32 {
    let n = f(scope, args, i);
    if n >= 0.0 && n < f64::from(NONE) { n as u32 } else { NONE }
}

fn arg_bool<'s>(scope: &mut Scope<'s, '_>, args: &Rest<'s>, i: i32) -> bool {
    scope.to_boolean(arg(args, i))
}

fn arg_u32<'s>(scope: &mut Scope<'s, '_>, args: &Rest<'s>, i: i32) -> u32 {
    let n = f(scope, args, i);
    if n.is_finite() && n >= 0.0 { n as u32 } else { 0 }
}

fn arg_string<'s>(scope: &mut Scope<'s, '_>, args: &Rest<'s>, i: i32) -> String {
    let value = arg(args, i);
    if value == Value::Undefined {
        return String::new();
    }
    let text = scope.to_string(value);
    settled(scope, text).map(|s| String::from(&**s)).unwrap_or_default()
}

fn with_bytes<'s, R>(scope: &mut Scope<'s, '_>, args: &Rest<'s>, i: i32, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
    let bytes = <j8::Bytes as j8::FromJs>::from_js(scope, arg(args, i));
    settled(scope, bytes).map(move |bytes| f(&bytes.0))
}

fn strings<'s>(scope: &mut Scope<'s, '_>, args: &Rest<'s>, i: i32) -> Option<Vec<String>> {
    let list = <Vec<String> as j8::FromJs>::from_js(scope, arg(args, i));
    settled(scope, list)
}

macro_rules! text {
    ($name:ident = $scope:ident, $args:ident, $i:expr) => {
        let $name = arg_string($scope, &$args, $i);
    };
}

pub(super) trait Out<'s> {
    fn out(self, a: &mut Scope<'s, '_>) -> Result<Value<'s>, Error>;
}

fn json<'s>(a: &mut Scope<'s, '_>, value: serde_json::Value) -> Result<Value<'s>, Error> {
    j8::IntoJs::into_js(j8::Json(value), a)
}

fn typed<'s>(a: &mut Scope<'s, '_>, kind: &str, items: Vec<Value<'s>>) -> Result<Value<'s>, Error> {
    let global: Value<'s> = a.context.global.into();
    let ctor = a.get_named(global, kind)?;
    let from = a.get_named(ctor, "from")?;
    let list = a.array(items);
    a.call(from, ctor, &[list.into()])
}

macro_rules! plain {
    ($($t:ty),*) => {$(
        impl<'s> Out<'s> for $t {
            fn out(self, a: &mut Scope<'s, '_>) -> Result<Value<'s>, Error> {
                j8::IntoJs::into_js(self, a)
            }
        }
    )*};
}

plain!((), bool, String, Vec<String>);

macro_rules! numbers {
    ($($t:ty),*) => {$(
        impl<'s> Out<'s> for $t {
            fn out(self, _: &mut Scope<'s, '_>) -> Result<Value<'s>, Error> {
                Ok(Value::Number(self as f64))
            }
        }
    )*};
}

numbers!(u8, u16, u32, i32, usize, f64);

impl<'s, T: Out<'s>> Out<'s> for Option<T> {
    fn out(self, a: &mut Scope<'s, '_>) -> Result<Value<'s>, Error> {
        self.map_or(Ok(Value::Null), |v| v.out(a))
    }
}

impl<'s> Out<'s> for Id {
    fn out(self, _: &mut Scope<'s, '_>) -> Result<Value<'s>, Error> {
        Ok(if self.0 == NONE { -1.0 } else { f64::from(self.0) }.into())
    }
}

impl<'s> Out<'s> for Ids {
    fn out(self, a: &mut Scope<'s, '_>) -> Result<Value<'s>, Error> {
        typed(a, "Uint32Array", self.0.into_iter().map(|n| f64::from(n).into()).collect())
    }
}

impl<'s> Out<'s> for Floats {
    fn out(self, a: &mut Scope<'s, '_>) -> Result<Value<'s>, Error> {
        typed(a, "Float64Array", self.0.into_iter().map(Value::from).collect())
    }
}

impl<'s> Out<'s> for Vec<u8> {
    fn out(self, a: &mut Scope<'s, '_>) -> Result<Value<'s>, Error> {
        j8::IntoJs::into_js(j8::Bytes(self), a)
    }
}

impl<'s> Out<'s> for [String; 3] {
    fn out(self, a: &mut Scope<'s, '_>) -> Result<Value<'s>, Error> {
        Vec::from(self).out(a)
    }
}

impl<'s> Out<'s> for (crate::render::NodeType, crate::render::Ns, bool, String) {
    fn out(self, a: &mut Scope<'s, '_>) -> Result<Value<'s>, Error> {
        json(a, serde_json::json!([self.0 as i32, self.1 as i32, self.2, self.3]))
    }
}

impl<'s> Out<'s> for crate::render::Viewport {
    fn out(self, a: &mut Scope<'s, '_>) -> Result<Value<'s>, Error> {
        json(a, serde_json::json!({"width": self.width, "height": self.height, "scale": self.scale}))
    }
}

impl<'s> Out<'s> for crate::render::Metrics {
    fn out(self, a: &mut Scope<'s, '_>) -> Result<Value<'s>, Error> {
        let parent = self.offset_parent.map_or(-1.0, f64::from);
        json(
            a,
            serde_json::json!({
                "offsetLeft": self.offset_left, "offsetTop": self.offset_top, "offsetWidth": self.offset_width,
                "offsetHeight": self.offset_height, "offsetParent": parent, "clientLeft": self.client_left,
                "clientTop": self.client_top, "clientWidth": self.client_width, "clientHeight": self.client_height,
                "scrollLeft": self.scroll_left, "scrollTop": self.scroll_top, "scrollWidth": self.scroll_width,
                "scrollHeight": self.scroll_height,
            }),
        )
    }
}

impl<'s> Out<'s> for crate::render::FrameTake {
    fn out(self, a: &mut Scope<'s, '_>) -> Result<Value<'s>, Error> {
        let (scrolled, loaded, animation) = (Ids(self.scrolled).out(a)?, Ids(self.loaded).out(a)?, self.animation.out(a)?);
        let o = a.object();
        a.set_named(o.into(), "scrolled", scrolled)?;
        a.set_named(o.into(), "loaded", loaded)?;
        a.set_named(o.into(), "animation", animation)?;
        Ok(o.into())
    }
}

impl<'s> Out<'s> for crate::render::AnimationEvents {
    fn out(self, a: &mut Scope<'s, '_>) -> Result<Value<'s>, Error> {
        let events: Vec<serde_json::Value> = self
            .events
            .into_iter()
            .map(|e| {
                serde_json::json!({"type": e.kind, "transition": e.transition, "target": e.target, "name": e.name,
                    "elapsedTime": e.elapsed, "pseudoElement": e.pseudo})
            })
            .collect();
        json(a, serde_json::json!({"animating": self.animating, "events": events}))
    }
}

impl<'s> Out<'s> for crate::render::CaretPosition {
    fn out(self, a: &mut Scope<'s, '_>) -> Result<Value<'s>, Error> {
        let node = if self.node == NONE { -1.0 } else { f64::from(self.node) };
        json(a, serde_json::json!({"node": node, "offset": self.offset as f64}))
    }
}

impl<'s> Out<'s> for crate::render::Stats {
    fn out(self, a: &mut Scope<'s, '_>) -> Result<Value<'s>, Error> {
        json(
            a,
            serde_json::json!({
                "resolve": timing(self.resolve), "frame": timing(self.frame), "frameLocked": timing(self.frame_locked),
                "resolveMs": self.resolve_ms, "paintMs": self.paint_ms, "damageMs": self.damage_ms, "layersMs": self.layers_ms,
                "fragmentsRecorded": self.fragments_recorded as f64, "fragmentsReused": self.fragments_reused as f64,
                "animating": self.animating, "nodes": self.nodes as f64, "images": self.images as f64,
                "imageBytes": self.image_bytes, "mallocBytes": self.malloc_bytes,
            }),
        )
    }
}

fn timing(t: crate::render::Timing) -> serde_json::Value {
    serde_json::json!({"count": t.count as f64, "totalMs": t.total_ms, "maxMs": t.max_ms})
}

impl<'s> Out<'s> for crate::render::Capture {
    fn out(self, a: &mut Scope<'s, '_>) -> Result<Value<'s>, Error> {
        Err(a.throw(ErrorKind::Type, &format!("capture of {}x{} is not available on j8 yet", self.pixel_width, self.pixel_height)))
    }
}

macro_rules! natives {
    ($($name:literal => fn $f:ident($scope:ident, $args:ident, $dom:ident) $body:block)*) => {
        pub(super) struct DomNatives;

        #[j8::object("dom")]
        impl DomNatives {
            $(
                #[js(name = $name)]
                #[allow(unused_variables, clippy::redundant_closure_call)]
                fn $f<'scope>($scope: &mut Scope<'scope, '_>, $args: Rest<'scope>) -> Result<Value<'scope>, Error> {
                    let result = DOC.with(|d| {
                        let d = d.borrow();
                        let (_, $dom) = d.as_ref()?;
                        let result: Result<_, crate::render::Error> = (|| $body)();
                        Some(result.map_err(|e| e.to_string()).map(|value| value.out($scope)))
                    });
                    match result {
                        Some(Ok(value)) => value,
                        Some(Err(e)) => Err($scope.throw(ErrorKind::Error, &e)),
                        None => Err($scope.throw(ErrorKind::Error, "InvalidStateError: no document")),
                    }
                }
            )*
        }
    };
}

crate::host::dom::natives::dom_natives!(natives {
    "wantAnimationEvents" => fn want_animation_events(scope, args, dom) {
        dom.wake_on_animation_events(super::surface::frame_waker())
    }
    "setLoader" => fn set_loader(scope, args, dom) { Ok(()) }
    "loaded" => fn loaded(scope, args, dom) { Ok(()) }
});
