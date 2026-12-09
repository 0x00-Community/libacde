use std::collections::BTreeMap;

use base64::Engine;
use base64::alphabet::URL_SAFE;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig, URL_SAFE_NO_PAD};
use serde_json::Value as Json;

use super::seal::Usages;
use super::{Failure, data, malformed};

const LENIENT_URL_SAFE: GeneralPurpose =
    GeneralPurpose::new(&URL_SAFE, GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::RequireNone).with_decode_allow_trailing_bits(true));

const TEXT_MEMBERS: [&str; 15] = ["alg", "crv", "d", "dp", "dq", "e", "k", "kty", "n", "p", "q", "qi", "use", "x", "y"];

#[derive(Debug, Default)]
pub struct Jwk {
    text: BTreeMap<&'static str, String>,
    ext: Option<bool>,
    key_ops: Option<Vec<String>>,
    has_other_primes: bool,
}

pub enum Use {
    Signature,
    Encryption,
}

impl Use {
    fn name(self) -> &'static str {
        match self {
            Use::Signature => "sig",
            Use::Encryption => "enc",
        }
    }
}

fn js_string(value: &Json) -> String {
    match value {
        Json::String(text) => text.clone(),
        Json::Null => "null".into(),
        Json::Bool(flag) => flag.to_string(),
        Json::Number(number) => number.to_string(),
        Json::Array(items) => items.iter().map(|item| if item.is_null() { String::new() } else { js_string(item) }).collect::<Vec<_>>().join(","),
        Json::Object(_) => "[object Object]".into(),
    }
}

fn js_truthy(value: &Json) -> bool {
    match value {
        Json::Null => false,
        Json::Bool(flag) => *flag,
        Json::Number(number) => number.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Json::String(text) => !text.is_empty(),
        Json::Array(_) | Json::Object(_) => true,
    }
}

impl Jwk {
    pub fn parse(bytes: &[u8]) -> Result<Jwk, Failure> {
        let text = String::from_utf8_lossy(bytes);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let parsed: Json = serde_json::from_str(text).map_err(|_| data("The key is not a JSON Web Key"))?;
        let jwk = Jwk::from_dictionary(&parsed)?;
        if jwk.member_text("kty").is_none() {
            return Err(data("The JSON Web Key has no kty member"));
        }
        Ok(jwk)
    }

    fn from_dictionary(value: &Json) -> Result<Jwk, Failure> {
        let members = match value {
            Json::Null => return Ok(Jwk::default()),
            Json::Object(members) => members,
            Json::Array(_) => return Ok(Jwk::default()),
            _ => return Err(malformed("JsonWebKey is not an object")),
        };
        let mut jwk = Jwk::default();
        for name in TEXT_MEMBERS {
            if let Some(value) = members.get(name) {
                jwk.text.insert(name, js_string(value));
            }
        }
        jwk.ext = members.get("ext").map(js_truthy);
        if let Some(ops) = members.get("key_ops") {
            let Json::Array(items) = ops else { return Err(malformed("JsonWebKey: member 'key_ops' cannot be converted to a sequence")) };
            jwk.key_ops = Some(items.iter().map(js_string).collect());
        }
        if let Some(others) = members.get("oth") {
            let Json::Array(items) = others else { return Err(malformed("JsonWebKey: member 'oth' cannot be converted to a sequence")) };
            if items.iter().any(|item| !matches!(item, Json::Object(_) | Json::Array(_) | Json::Null)) {
                return Err(malformed("RsaOtherPrimesInfo is not an object"));
            }
            jwk.has_other_primes = true;
        }
        Ok(jwk)
    }

    pub fn member_text(&self, name: &str) -> Option<&str> {
        self.text.get(name).map(String::as_str)
    }

    pub fn has(&self, name: &str) -> bool {
        self.text.contains_key(name)
    }

    pub fn has_other_primes(&self) -> bool {
        self.has_other_primes
    }

    pub fn member(&self, name: &str) -> Result<Vec<u8>, Failure> {
        let text = self.member_text(name).ok_or_else(|| data(format!("The JWK has no {name} member")))?;
        LENIENT_URL_SAFE.decode(text).map_err(|_| data(format!("The JWK member {name} is not valid base64url")))
    }

    pub fn require_kty(&self, kty: &str) -> Result<(), Failure> {
        if self.member_text("kty") != Some(kty) {
            return Err(data(format!("The JWK kty member must be \"{kty}\"")));
        }
        Ok(())
    }

    pub fn require_use(&self, wanted: Use, usages: Usages) -> Result<(), Failure> {
        let wanted = wanted.name();
        match self.member_text("use") {
            Some(given) if !usages.is_empty() && given != wanted => Err(data(format!("The JWK use member must be \"{wanted}\""))),
            _ => Ok(()),
        }
    }

    pub fn require_ops(&self, usages: Usages, extractable: bool) -> Result<(), Failure> {
        if let Some(ops) = &self.key_ops {
            let mut seen = std::collections::HashSet::new();
            if !ops.iter().all(|op| seen.insert(op.as_str())) {
                return Err(data("The JWK key_ops member has duplicate entries"));
            }
            if let Some(missing) = usages.names().into_iter().find(|usage| !ops.iter().any(|op| op == usage)) {
                return Err(data(format!("The JWK key_ops member does not allow {missing}")));
            }
        }
        if self.ext == Some(false) && extractable {
            return Err(data("The JWK is not extractable"));
        }
        Ok(())
    }
}

pub fn encode(bytes: &[u8]) -> Json {
    Json::String(URL_SAFE_NO_PAD.encode(bytes))
}

pub struct Exported(BTreeMap<&'static str, Json>);

impl Exported {
    pub fn new(kty: &str) -> Exported {
        Exported(BTreeMap::from([("kty", Json::String(kty.into()))]))
    }

    pub fn text(mut self, name: &'static str, value: &str) -> Exported {
        self.0.insert(name, Json::String(value.into()));
        self
    }

    pub fn bytes(mut self, name: &'static str, value: &[u8]) -> Exported {
        self.0.insert(name, encode(value));
        self
    }

    pub fn finish(mut self, usages: Usages, extractable: bool) -> Json {
        self.0.insert("key_ops", Json::Array(usages.names().into_iter().map(|usage| Json::String(usage.into())).collect()));
        self.0.insert("ext", Json::Bool(extractable));
        Json::Object(self.0.into_iter().map(|(name, value)| (name.to_owned(), value)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::crypto::seal::Usage;

    #[test]
    fn parsing_follows_the_web_idl_dictionary_conversion() {
        let jwk = Jwk::parse(b"\xef\xbb\xbf{\"kty\":\"oct\",\"k\":1234,\"ext\":0,\"key_ops\":[\"sign\"],\"use\":null}").unwrap();
        assert_eq!(jwk.member("k").unwrap(), LENIENT_URL_SAFE.decode("1234").unwrap());
        assert_eq!(jwk.member_text("use"), Some("null"));
        assert!(jwk.require_ops(Usages::of(&[Usage::Sign]), true).is_err());
        assert!(jwk.require_ops(Usages::of(&[Usage::Verify]), false).is_err());
        assert!(jwk.require_ops(Usages::of(&[Usage::Sign]), false).is_ok());
        assert_eq!(Jwk::parse(b"not json").err().unwrap().code.as_deref(), Some("DataError"));
        assert_eq!(Jwk::parse(b"{}").err().unwrap().code.as_deref(), Some("DataError"));
        assert_eq!(Jwk::parse(b"[]").err().unwrap().code.as_deref(), Some("DataError"));
        assert!(Jwk::parse(b"7").err().unwrap().code.is_none());
        assert!(Jwk::parse(b"{\"kty\":\"oct\",\"key_ops\":\"sign\"}").err().unwrap().code.is_none());
        let duplicated = Jwk::parse(b"{\"kty\":\"oct\",\"key_ops\":[\"sign\",\"sign\"]}").unwrap();
        assert!(duplicated.require_ops(Usages::NONE, false).is_err());
        assert!(Jwk::parse(b"{\"kty\":\"oct\",\"k\":\"a\"}").unwrap().member("k").is_err());
        assert!(Jwk::parse(b"{\"kty\":\"oct\",\"k\":\"AA==\"}").unwrap().member("k").is_err());
    }

    #[test]
    fn exports_serialize_like_json_stringify_of_the_sorted_members() {
        let json = Exported::new("oct").bytes("k", &[0xfb, 0xff]).text("alg", "HS256").finish(Usages::of(&[Usage::Verify, Usage::Sign]), true);
        assert_eq!(serde_json::to_string(&json).unwrap(), r#"{"alg":"HS256","ext":true,"k":"-_8","key_ops":["sign","verify"],"kty":"oct"}"#);
    }
}
