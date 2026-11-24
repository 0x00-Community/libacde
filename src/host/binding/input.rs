#![allow(dead_code)]

pub(crate) enum Input {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Bytes(Vec<u8>),
    Array(Vec<Input>),
    Object(Vec<(String, Input)>),
    Other,
}

pub(crate) const DEPTH: usize = 16;

impl Input {
    pub(crate) fn get(&self, name: &str) -> Option<&Input> {
        match self {
            Self::Object(fields) => fields.iter().find(|(key, _)| key == name).map(|(_, value)| value),
            _ => None,
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s),
            _ => None,
        }
    }

    pub(crate) fn bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Bytes(b) => Some(b),
            _ => None,
        }
    }

    pub(crate) fn is_true(&self) -> bool {
        matches!(self, Self::Bool(true))
    }

    pub(crate) fn is_object(&self) -> bool {
        matches!(self, Self::Object(_))
    }

    pub(crate) fn items(&self) -> &[Input] {
        match self {
            Self::Array(items) => items,
            _ => &[],
        }
    }

    pub(crate) fn text(&self) -> String {
        match self {
            Self::Undefined => "undefined".into(),
            Self::Null => "null".into(),
            Self::Bool(b) => b.to_string(),
            Self::Number(n) if n.fract() == 0.0 && n.abs() < 1e21 => format!("{n:.0}"),
            Self::Number(n) => n.to_string(),
            Self::String(s) => s.clone(),
            Self::Bytes(_) | Self::Object(_) | Self::Other => "[object Object]".into(),
            Self::Array(items) => {
                items.iter().map(|item| if matches!(item, Self::Null | Self::Undefined) { String::new() } else { item.text() }).collect::<Vec<_>>().join(",")
            }
        }
    }
}
