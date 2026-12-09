use crate::render::NONE;

pub enum Value {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Utf16(Vec<u16>),
    Buffer(super::Buffer),
    Array(Vec<Value>),
    Object(Vec<(&'static str, Value)>),
    Fields(Vec<(String, Value)>),
    Json(serde_json::Value),
    Later(super::Later),
    Natives(&'static super::Table, super::Values),
}

pub struct Id(pub u32);

pub struct Ids(pub Vec<u32>);

pub struct Floats(pub Vec<f64>);

impl Value {
    pub fn json_or_undefined(value: serde_json::Value) -> Self {
        if value.is_null() { Self::Undefined } else { Self::Json(value) }
    }
}

impl From<super::Input> for Value {
    fn from(input: super::Input) -> Self {
        use super::Input;
        match input {
            Input::Undefined | Input::Other => Self::Undefined,
            Input::Null => Self::Null,
            Input::Bool(b) => Self::Bool(b),
            Input::Number(n) => Self::Number(n),
            Input::String(s) => Self::String(s),
            Input::Bytes(bytes) => bytes.into(),
            Input::Array(items) => Self::Array(items.into_iter().map(Self::from).collect()),
            Input::Object(fields) => Self::Fields(fields.into_iter().map(|(name, item)| (name, Self::from(item))).collect()),
        }
    }
}

impl From<()> for Value {
    fn from((): ()) -> Self {
        Self::Undefined
    }
}

impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Self::Bool(b)
    }
}

macro_rules! numbers {
    ($($t:ty),*) => {$(
        impl From<$t> for Value {
            fn from(n: $t) -> Self {
                Self::Number(n as f64)
            }
        }
    )*};
}

numbers!(u8, u16, u32, i32, i64, u64, usize, f32, f64);

impl From<String> for Value {
    fn from(s: String) -> Self {
        Self::String(s)
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Self::String(s.to_owned())
    }
}

impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(v: Option<T>) -> Self {
        v.map_or(Self::Null, Into::into)
    }
}

impl From<Vec<String>> for Value {
    fn from(list: Vec<String>) -> Self {
        Self::Array(list.into_iter().map(Self::String).collect())
    }
}

impl From<[String; 3]> for Value {
    fn from(list: [String; 3]) -> Self {
        Vec::from(list).into()
    }
}

impl From<Vec<u8>> for Value {
    fn from(bytes: Vec<u8>) -> Self {
        Self::Buffer(super::Buffer::bytes(bytes))
    }
}

impl From<crate::render::Encoded> for Value {
    fn from(encoded: crate::render::Encoded) -> Self {
        Self::Object(vec![("type", encoded.mime.into()), ("bytes", encoded.bytes.into())])
    }
}

impl From<super::Buffer> for Value {
    fn from(buffer: super::Buffer) -> Self {
        Self::Buffer(buffer)
    }
}

impl From<Id> for Value {
    fn from(Id(id): Id) -> Self {
        Self::Number(if id == NONE { -1.0 } else { f64::from(id) })
    }
}

impl From<Ids> for Value {
    fn from(Ids(ids): Ids) -> Self {
        Self::Buffer(super::Buffer::elements(ids))
    }
}

impl From<Floats> for Value {
    fn from(Floats(list): Floats) -> Self {
        Self::Buffer(super::Buffer::elements(list))
    }
}

impl From<crate::render::TextMetrics> for Value {
    fn from(m: crate::render::TextMetrics) -> Self {
        let parts = [m.actual_bounding_box_left, m.actual_bounding_box_right, m.actual_bounding_box_ascent, m.actual_bounding_box_descent];
        Floats([m.width].into_iter().chain(parts).chain([m.font_bounding_box_ascent, m.font_bounding_box_descent]).collect()).into()
    }
}

impl From<(crate::render::NodeType, crate::render::Ns, bool, String, u32)> for Value {
    fn from((kind, ns, flag, name, root): (crate::render::NodeType, crate::render::Ns, bool, String, u32)) -> Self {
        Self::Array(vec![(kind as i32).into(), (ns as i32).into(), flag.into(), name.into(), Id(root).into()])
    }
}

impl From<crate::render::Viewport> for Value {
    fn from(v: crate::render::Viewport) -> Self {
        Self::Object(vec![("width", v.width.into()), ("height", v.height.into()), ("scale", v.scale.into())])
    }
}

impl From<crate::render::Metrics> for Value {
    fn from(m: crate::render::Metrics) -> Self {
        Self::Object(vec![
            ("offsetLeft", m.offset_left.into()),
            ("offsetTop", m.offset_top.into()),
            ("offsetWidth", m.offset_width.into()),
            ("offsetHeight", m.offset_height.into()),
            ("offsetParent", Id(m.offset_parent.unwrap_or(NONE)).into()),
            ("clientLeft", m.client_left.into()),
            ("clientTop", m.client_top.into()),
            ("clientWidth", m.client_width.into()),
            ("clientHeight", m.client_height.into()),
            ("scrollLeft", m.scroll_left.into()),
            ("scrollTop", m.scroll_top.into()),
            ("scrollWidth", m.scroll_width.into()),
            ("scrollHeight", m.scroll_height.into()),
        ])
    }
}

impl From<crate::render::FrameTake> for Value {
    fn from(f: crate::render::FrameTake) -> Self {
        Self::Object(vec![
            ("scrolled", Ids(f.scrolled).into()),
            ("loaded", Ids(f.loaded).into()),
            ("animation", f.animation.into()),
            ("regions", f.regions.map(|r| Floats(r.into_iter().flatten().collect())).into()),
        ])
    }
}

impl From<crate::render::AnimationEvents> for Value {
    fn from(a: crate::render::AnimationEvents) -> Self {
        let events = a
            .events
            .into_iter()
            .map(|e| {
                Self::Object(vec![
                    ("type", e.kind.into()),
                    ("transition", e.transition.into()),
                    ("target", e.target.into()),
                    ("name", e.name.into()),
                    ("elapsedTime", e.elapsed.into()),
                    ("pseudoElement", e.pseudo.into()),
                ])
            })
            .collect();
        Self::Object(vec![("animating", a.animating.into()), ("events", Self::Array(events))])
    }
}

impl From<crate::render::CaretPosition> for Value {
    fn from(c: crate::render::CaretPosition) -> Self {
        Self::Object(vec![("node", Id(c.node).into()), ("offset", c.offset.into())])
    }
}

impl From<crate::render::Timing> for Value {
    fn from(t: crate::render::Timing) -> Self {
        Self::Object(vec![("count", t.count.into()), ("totalMs", t.total_ms.into()), ("maxMs", t.max_ms.into())])
    }
}

impl From<crate::render::Stats> for Value {
    fn from(s: crate::render::Stats) -> Self {
        Self::Object(vec![
            ("resolve", s.resolve.into()),
            ("frame", s.frame.into()),
            ("frameLocked", s.frame_locked.into()),
            ("resolveMs", s.resolve_ms.into()),
            ("paintMs", s.paint_ms.into()),
            ("damageMs", s.damage_ms.into()),
            ("layersMs", s.layers_ms.into()),
            ("fragmentsRecorded", s.fragments_recorded.into()),
            ("fragmentsReused", s.fragments_reused.into()),
            ("animating", s.animating.into()),
            ("nodes", s.nodes.into()),
            ("images", s.images.into()),
            ("imageBytes", s.image_bytes.into()),
            ("mallocBytes", s.malloc_bytes.into()),
        ])
    }
}

impl From<crate::render::Capture> for Value {
    fn from(c: crate::render::Capture) -> Self {
        Self::Object(vec![
            ("x", c.x.into()),
            ("y", c.y.into()),
            ("width", c.width.into()),
            ("height", c.height.into()),
            ("pixelWidth", c.pixel_width.into()),
            ("pixelHeight", c.pixel_height.into()),
            ("scale", c.scale.into()),
            ("picture", crate::host::dom::keep_picture(c.scene).into()),
        ])
    }
}
