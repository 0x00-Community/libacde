#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ErrorKind {
    Error,
    Type,
    Range,
}

#[derive(Debug)]
pub(crate) struct Error {
    pub kind: ErrorKind,
    pub message: String,
    pub status: Option<i32>,
    pub code: Option<String>,
}

impl Error {
    pub(crate) fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into(), status: None, code: None }
    }

    pub(crate) fn failure(message: impl Into<String>, status: Option<i32>, code: impl Into<String>) -> Self {
        Self { kind: ErrorKind::Error, message: message.into(), status, code: Some(code.into()) }
    }
}

impl Error {
    pub(crate) fn fields(&self) -> Vec<(&'static str, super::Value)> {
        let Some(code) = &self.code else { return Vec::new() };
        let status = self.status.map(|status| ("status", super::Value::from(status)));
        status.into_iter().chain([("code", super::Value::String(code.clone()))]).collect()
    }

    pub(crate) fn reply(message: String) -> Self {
        let coded: Option<(String, String)> = serde_json::from_str::<serde_json::Value>(&message)
            .ok()
            .and_then(|value| Some((value.get("code")?.as_str()?.to_owned(), value.get("message")?.as_str()?.to_owned())));
        match coded {
            Some((code, text)) => Self::failure(text, None, code),
            None => Self::failure(message, None, "GenericFailure"),
        }
    }
}

impl From<crate::render::Error> for Error {
    fn from(e: crate::render::Error) -> Self {
        Self::new(ErrorKind::Error, e.to_string())
    }
}
