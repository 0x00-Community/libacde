use serde_json::Value as Json;

use super::ec;
use super::hash::Hash;
use super::jwk::{Exported, Jwk, Use};
use super::okp::{self, Okp};
use super::rsa;
use super::seal::{Key, KeyType, Meta, Params, Usage, Usages};
use super::{Failure, Request, buffer, data, invalid_access, malformed, not_supported, operation, random_bits, syntax, truncate};
use crate::host::binding::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Raw,
    Spki,
    Pkcs8,
    Jwk,
}

impl Format {
    fn named(name: &str) -> Result<Format, Failure> {
        match name {
            "raw" => Ok(Format::Raw),
            "spki" => Ok(Format::Spki),
            "pkcs8" => Ok(Format::Pkcs8),
            "jwk" => Ok(Format::Jwk),
            _ => Err(malformed(format!("crypto: {name} is not a key format"))),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Format::Raw => "raw",
            Format::Spki => "spki",
            Format::Pkcs8 => "pkcs8",
            Format::Jwk => "jwk",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    Aes(&'static str),
    Hmac,
    Kdf,
    Ec,
    Okp,
    Rsa,
}

struct Spec {
    family: Family,
    secret: Usages,
    public: Usages,
    private: Usages,
}

fn spec(alg: &str) -> Result<Spec, Failure> {
    use Usage::*;
    let secret = |family, usages: &[Usage]| Spec { family, secret: Usages::of(usages), public: Usages::NONE, private: Usages::NONE };
    let pair = |family, public: &[Usage], private: &[Usage]| Spec { family, secret: Usages::NONE, public: Usages::of(public), private: Usages::of(private) };
    let cipher = [Encrypt, Decrypt, WrapKey, UnwrapKey];
    Ok(match alg {
        "AES-CTR" => secret(Family::Aes("CTR"), &cipher),
        "AES-CBC" => secret(Family::Aes("CBC"), &cipher),
        "AES-GCM" => secret(Family::Aes("GCM"), &cipher),
        "AES-KW" => secret(Family::Aes("KW"), &[WrapKey, UnwrapKey]),
        "HMAC" => secret(Family::Hmac, &[Sign, Verify]),
        "HKDF" | "PBKDF2" => secret(Family::Kdf, &[DeriveKey, DeriveBits]),
        "ECDSA" => pair(Family::Ec, &[Verify], &[Sign]),
        "ECDH" => pair(Family::Ec, &[], &[DeriveKey, DeriveBits]),
        "Ed25519" => pair(Family::Okp, &[Verify], &[Sign]),
        "X25519" => pair(Family::Okp, &[], &[DeriveKey, DeriveBits]),
        "RSASSA-PKCS1-v1_5" | "RSA-PSS" => pair(Family::Rsa, &[Verify], &[Sign]),
        "RSA-OAEP" => pair(Family::Rsa, &[Encrypt, WrapKey], &[Decrypt, UnwrapKey]),
        _ => return Err(not_supported(format!("{alg} is not a supported algorithm"))),
    })
}

fn params(family: Family, r: &Request) -> Result<Params, Failure> {
    Ok(match family {
        Family::Hmac | Family::Rsa => Params { hash: Some(r.hash()?), curve: None },
        Family::Ec => Params { hash: None, curve: Some(r.curve()?) },
        Family::Aes(_) | Family::Kdf | Family::Okp => Params::default(),
    })
}

pub fn role(alg: &str, private_side: bool) -> Result<KeyType, Failure> {
    Ok(match spec(alg)?.family {
        Family::Aes(_) | Family::Hmac | Family::Kdf => KeyType::Secret,
        _ if private_side => KeyType::Private,
        _ => KeyType::Public,
    })
}

fn only(usages: Usages, allowed: Usages) -> Result<(), Failure> {
    if usages.within(allowed) { Ok(()) } else { Err(syntax("Cannot create a key using the specified key usages")) }
}

fn not_empty(usages: Usages) -> Result<(), Failure> {
    if usages.is_empty() { Err(syntax("Usages cannot be empty when creating a key")) } else { Ok(()) }
}

fn block_bits(hash: Hash) -> u32 {
    match hash {
        Hash::Sha1 | Hash::Sha256 => 512,
        Hash::Sha384 | Hash::Sha512 => 1024,
    }
}

fn hmac_jwk_alg(hash: Hash) -> &'static str {
    match hash {
        Hash::Sha1 => "HS1",
        Hash::Sha256 => "HS256",
        Hash::Sha384 => "HS384",
        Hash::Sha512 => "HS512",
    }
}

fn rsa_jwk_alg(alg: &str, hash: Hash) -> &'static str {
    let names = match alg {
        "RSASSA-PKCS1-v1_5" => ["RS1", "RS256", "RS384", "RS512"],
        "RSA-PSS" => ["PS1", "PS256", "PS384", "PS512"],
        _ => ["RSA-OAEP", "RSA-OAEP-256", "RSA-OAEP-384", "RSA-OAEP-512"],
    };
    names[[Hash::Sha1, Hash::Sha256, Hash::Sha384, Hash::Sha512].iter().position(|h| *h == hash).unwrap_or(0)]
}

fn aes_bits(bytes: &[u8]) -> Result<u32, Failure> {
    match bytes.len() * 8 {
        bits @ (128 | 192 | 256) => Ok(bits as u32),
        _ => Err(data("AES key data must be 128, 192 or 256 bits")),
    }
}

struct Created {
    kind: KeyType,
    material: Vec<u8>,
    extra: Vec<(&'static str, Value)>,
}

impl Created {
    fn new(kind: KeyType, material: Vec<u8>) -> Created {
        Created { kind, material, extra: Vec::new() }
    }

    fn with(mut self, name: &'static str, value: Value) -> Created {
        self.extra.push((name, value));
        self
    }
}

struct Wanted<'a> {
    alg: &'a str,
    spec: Spec,
    format: Format,
    extractable: bool,
    usages: Usages,
    jwk: Option<Jwk>,
}

impl Wanted<'_> {
    fn unsupported(&self) -> Failure {
        not_supported(format!("{} keys cannot be imported in the {} format", self.alg, self.format.name()))
    }

    fn asymmetric_usages(&self, private: bool) -> Result<(), Failure> {
        only(self.usages, if private { self.spec.private } else { self.spec.public })
    }

    fn parsed_jwk(&self) -> Result<&Jwk, Failure> {
        self.jwk.as_ref().ok_or_else(|| malformed("crypto: the JWK was not parsed"))
    }

    fn secret_jwk(&self, kty: &str) -> Result<&Jwk, Failure> {
        let jwk = self.parsed_jwk()?;
        jwk.require_kty(kty)?;
        Ok(jwk)
    }

    fn asymmetric_jwk(&self, kty: &str) -> Result<&Jwk, Failure> {
        let jwk = self.parsed_jwk()?;
        self.asymmetric_usages(jwk.has("d"))?;
        jwk.require_kty(kty)?;
        Ok(jwk)
    }
}

pub fn import(r: &Request, key_data: &[u8]) -> Result<Value, Failure> {
    let alg = r.text("alg")?;
    let format = Format::named(r.text("format")?)?;
    let jwk = if format == Format::Jwk { Some(Jwk::parse(key_data)?) } else { None };
    let wanted = Wanted { alg, spec: spec(alg)?, format, extractable: r.flag("extractable")?, usages: r.usages("usages")?, jwk };
    let created = match wanted.spec.family {
        Family::Aes(suffix) => import_aes(&wanted, suffix, key_data)?,
        Family::Hmac => import_hmac(r, &wanted, key_data)?,
        Family::Kdf => import_kdf(&wanted, key_data)?,
        Family::Ec => import_ec(r, &wanted, key_data)?,
        Family::Okp => import_okp(&wanted, key_data)?,
        Family::Rsa => import_rsa(r, &wanted, key_data)?,
    };
    if created.kind != KeyType::Public {
        not_empty(wanted.usages)?;
    }
    let meta = Meta { kind: created.kind, extractable: wanted.extractable, alg: alg.to_owned(), usages: wanted.usages, params: params(wanted.spec.family, r)? };
    Key { meta, material: created.material }.sealed(r.sealer(), created.extra)
}

fn import_aes(wanted: &Wanted, suffix: &str, key_data: &[u8]) -> Result<Created, Failure> {
    only(wanted.usages, wanted.spec.secret)?;
    let bytes = match wanted.format {
        Format::Raw => {
            aes_bits(key_data)?;
            key_data.to_vec()
        }
        Format::Jwk => {
            let jwk = wanted.secret_jwk("oct")?;
            let bytes = jwk.member("k")?;
            let bits = aes_bits(&bytes)?;
            let alg = format!("A{bits}{suffix}");
            if jwk.member_text("alg").is_some_and(|given| given != alg) {
                return Err(data(format!("The JWK alg member must be {alg}")));
            }
            jwk.require_use(Use::Encryption, wanted.usages)?;
            jwk.require_ops(wanted.usages, wanted.extractable)?;
            bytes
        }
        _ => return Err(wanted.unsupported()),
    };
    let bits = bytes.len() as u32 * 8;
    Ok(Created::new(KeyType::Secret, bytes).with("length", Value::from(bits)))
}

const HMAC_BYTES: usize = 65536;

fn import_hmac(r: &Request, wanted: &Wanted, key_data: &[u8]) -> Result<Created, Failure> {
    let length = r.length()?;
    if length == Some(0) {
        return Err(data("HMAC key length must not be zero"));
    }
    only(wanted.usages, wanted.spec.secret)?;
    let hash = r.hash()?;
    let bytes = match wanted.format {
        Format::Raw => key_data.to_vec(),
        Format::Jwk => {
            let jwk = wanted.secret_jwk("oct")?;
            let bytes = jwk.member("k")?;
            let alg = hmac_jwk_alg(hash);
            if jwk.member_text("alg").is_some_and(|given| given != alg) {
                return Err(data(format!("The JWK alg member must be {alg}")));
            }
            jwk.require_use(Use::Signature, wanted.usages)?;
            jwk.require_ops(wanted.usages, wanted.extractable)?;
            bytes
        }
        _ => return Err(wanted.unsupported()),
    };
    if bytes.len() > HMAC_BYTES {
        return Err(data(format!("HMAC key data is longer than {HMAC_BYTES} bytes")));
    }
    let available = u32::try_from(bytes.len() * 8).map_err(|_| data("HMAC key data is too long"))?;
    if available == 0 {
        return Err(data("HMAC key data must not be empty"));
    }
    let bits = match length {
        Some(wanted) if wanted > available || wanted <= available - 8 => return Err(data("HMAC key length does not match the key data")),
        Some(wanted) => wanted,
        None => available,
    };
    Ok(Created::new(KeyType::Secret, truncate(bytes, bits)).with("length", Value::from(bits)))
}

fn import_kdf(wanted: &Wanted, key_data: &[u8]) -> Result<Created, Failure> {
    if wanted.format != Format::Raw {
        return Err(not_supported(format!("{} keys can only be imported in the raw format", wanted.alg)));
    }
    only(wanted.usages, wanted.spec.secret)?;
    if wanted.extractable {
        return Err(syntax(format!("{} keys cannot be extractable", wanted.alg)));
    }
    Ok(Created::new(KeyType::Secret, key_data.to_vec()))
}

fn import_ec(r: &Request, wanted: &Wanted, key_data: &[u8]) -> Result<Created, Failure> {
    let curve = r.curve()?;
    let curve_name = r.text("curve")?;
    Ok(match wanted.format {
        Format::Spki => {
            wanted.asymmetric_usages(false)?;
            Created::new(KeyType::Public, ec::Public::from_spki(curve, key_data)?.spki(curve)?)
        }
        Format::Raw => {
            wanted.asymmetric_usages(false)?;
            Created::new(KeyType::Public, ec::Public::from_point(curve, key_data)?.spki(curve)?)
        }
        Format::Pkcs8 => {
            wanted.asymmetric_usages(true)?;
            Created::new(KeyType::Private, ec::Private::from_pkcs8(curve, key_data)?.pkcs8(curve)?)
        }
        Format::Jwk => {
            let jwk = wanted.asymmetric_jwk("EC")?;
            jwk.require_use(if wanted.alg == "ECDSA" { Use::Signature } else { Use::Encryption }, wanted.usages)?;
            jwk.require_ops(wanted.usages, wanted.extractable)?;
            if jwk.member_text("crv") != Some(curve_name) {
                return Err(data(format!("The JWK crv member must be {curve_name}")));
            }
            if wanted.alg == "ECDSA"
                && let Some(given) = jwk.member_text("alg")
            {
                let named = match given {
                    "ES256" => Some("P-256"),
                    "ES384" => Some("P-384"),
                    "ES512" => Some("P-521"),
                    _ => None,
                };
                if named != Some(curve_name) {
                    return Err(data(format!("The JWK alg member does not match the curve {curve_name}")));
                }
            }
            let (x, y) = (jwk.member("x")?, jwk.member("y")?);
            let d = if jwk.has("d") { Some(jwk.member("d")?) } else { None };
            if x.len() != curve.size() || y.len() != curve.size() {
                return Err(data("The JWK coordinates have the wrong length for the curve"));
            }
            let public = ec::Public::from_point(curve, &[&[4u8][..], &x, &y].concat())?;
            match d {
                Some(d) => {
                    let private = ec::Private::from_scalar(curve, &d)?;
                    if private.point != public.0 {
                        return Err(data("The JWK x and y do not belong to d"));
                    }
                    Created::new(KeyType::Private, private.pkcs8(curve)?)
                }
                None => Created::new(KeyType::Public, public.spki(curve)?),
            }
        }
    })
}

fn okp_of(alg: &str) -> Result<Okp, Failure> {
    Okp::named(alg).ok_or_else(|| not_supported(format!("{alg} is not an OKP algorithm")))
}

fn import_okp(wanted: &Wanted, key_data: &[u8]) -> Result<Created, Failure> {
    let okp = okp_of(wanted.alg)?;
    Ok(match wanted.format {
        Format::Spki => {
            wanted.asymmetric_usages(false)?;
            Created::new(KeyType::Public, okp.spki(&okp.read_spki(key_data)?)?)
        }
        Format::Raw => {
            wanted.asymmetric_usages(false)?;
            Created::new(KeyType::Public, okp.spki(&okp.raw_public(key_data)?)?)
        }
        Format::Pkcs8 => {
            wanted.asymmetric_usages(true)?;
            Created::new(KeyType::Private, okp.pkcs8(&okp.read_pkcs8(key_data)?)?)
        }
        Format::Jwk => {
            let jwk = wanted.asymmetric_jwk("OKP")?;
            if jwk.member_text("crv") != Some(wanted.alg) {
                return Err(data(format!("The JWK crv member must be {}", wanted.alg)));
            }
            if okp == Okp::Ed25519 && jwk.member_text("alg").is_some_and(|given| given != "Ed25519" && given != "EdDSA") {
                return Err(data("The JWK alg member must be Ed25519 or EdDSA"));
            }
            jwk.require_use(if okp == Okp::Ed25519 { Use::Signature } else { Use::Encryption }, wanted.usages)?;
            jwk.require_ops(wanted.usages, wanted.extractable)?;
            let x = jwk.member("x")?;
            let d = if jwk.has("d") { Some(jwk.member("d")?) } else { None };
            let public = okp.raw_public(&x)?;
            match d {
                Some(d) => {
                    let private = <[u8; okp::SIZE]>::try_from(d.as_slice()).map_err(|_| data("The JWK d member must be 32 bytes"))?;
                    if okp.public_of(&private) != public {
                        return Err(data("The JWK x does not belong to d"));
                    }
                    Created::new(KeyType::Private, okp.pkcs8(&private)?)
                }
                None => Created::new(KeyType::Public, okp.spki(&public)?),
            }
        }
    })
}

fn minimal(bytes: &[u8]) -> Vec<u8> {
    match bytes.iter().position(|b| *b != 0) {
        Some(start) => bytes[start..].to_vec(),
        None => vec![0],
    }
}

fn import_rsa(r: &Request, wanted: &Wanted, key_data: &[u8]) -> Result<Created, Failure> {
    let hash = r.hash()?;
    let (private, public) = match wanted.format {
        Format::Spki => {
            wanted.asymmetric_usages(false)?;
            (None, rsa::from_spki(key_data)?)
        }
        Format::Pkcs8 => {
            wanted.asymmetric_usages(true)?;
            let key = rsa::from_pkcs8(key_data)?;
            let public = key.to_public_key();
            (Some(key), public)
        }
        Format::Jwk => {
            let jwk = wanted.asymmetric_jwk("RSA")?;
            jwk.require_use(if wanted.alg == "RSA-OAEP" { Use::Encryption } else { Use::Signature }, wanted.usages)?;
            jwk.require_ops(wanted.usages, wanted.extractable)?;
            if let Some(given) = jwk.member_text("alg") {
                let named = [Hash::Sha1, Hash::Sha256, Hash::Sha384, Hash::Sha512].into_iter().find(|h| rsa_jwk_alg(wanted.alg, *h) == given);
                match named {
                    None => return Err(data(format!("The JWK alg member {given} is not valid for {}", wanted.alg))),
                    Some(named) if named != hash => return Err(data("The JWK alg member does not match the hash")),
                    Some(_) => {}
                }
            }
            let (n, e) = (jwk.member("n")?, jwk.member("e")?);
            if jwk.has("d") {
                if jwk.has_other_primes() {
                    return Err(data("RSA keys with more than two primes are not supported"));
                }
                let mut members: [Vec<u8>; 6] = Default::default();
                for (slot, name) in members.iter_mut().zip(["d", "p", "q", "dp", "dq", "qi"]) {
                    *slot = jwk.member(name)?;
                }
                let key = rsa::from_private_components(&n, &e, members.each_ref().map(Vec::as_slice))?;
                let public = key.to_public_key();
                (Some(key), public)
            } else {
                (None, rsa::from_public_components(&n, &e)?)
            }
        }
        Format::Raw => return Err(wanted.unsupported()),
    };
    let created = match &private {
        Some(key) => Created::new(KeyType::Private, rsa::pkcs8(key)?),
        None => Created::new(KeyType::Public, rsa::spki(&public)?),
    };
    Ok(created
        .with("modulusLength", Value::from(rsa::modulus_length(&public)))
        .with("publicExponent", Value::from(minimal(&rsa::public_components(&public).e))))
}

pub fn generate(r: &Request) -> Result<Value, Failure> {
    let alg = r.text("alg")?;
    let (extractable, usages) = (r.flag("extractable")?, r.usages("usages")?);
    let spec = spec(alg)?;
    let both = spec.public.or(spec.private);
    match spec.family {
        Family::Aes(_) => {
            only(usages, spec.secret)?;
            let length = r.count("length")?;
            if ![128, 192, 256].contains(&length) {
                return Err(operation("AES key length must be 128, 192 or 256 bits"));
            }
            secret_key(r, alg, Params::default(), extractable, usages, random_bits(length), length)
        }
        Family::Hmac => {
            only(usages, spec.secret)?;
            let hash = r.hash()?;
            let length = r.length()?.unwrap_or_else(|| block_bits(hash));
            if length == 0 {
                return Err(operation("HMAC key length must not be zero"));
            }
            if length as usize > HMAC_BYTES * 8 {
                return Err(operation(format!("HMAC keys are at most {} bits", HMAC_BYTES * 8)));
            }
            secret_key(r, alg, Params { hash: Some(hash), curve: None }, extractable, usages, random_bits(length), length)
        }
        Family::Kdf => Err(not_supported(format!("{alg} cannot generate keys"))),
        Family::Ec => {
            only(usages, both)?;
            let curve = r.curve()?;
            let key = ec::Private::generate(curve);
            let params = Params { hash: None, curve: Some(curve) };
            key_pair(r, alg, params, extractable, usages, ec::Public(key.point.clone()).spki(curve)?, key.pkcs8(curve)?)
        }
        Family::Okp => {
            only(usages, both)?;
            let okp = okp_of(alg)?;
            let private = okp.generate();
            key_pair(r, alg, Params::default(), extractable, usages, okp.spki(&okp.public_of(&private))?, okp.pkcs8(&private)?)
        }
        Family::Rsa => {
            only(usages, both)?;
            let params = Params { hash: Some(r.hash()?), curve: None };
            let (public, private) = rsa::generate(r.count("modulusLength")?, r.bytes("publicExponent")?)?;
            key_pair(r, alg, params, extractable, usages, public, private)
        }
    }
}

fn secret_key(r: &Request, alg: &str, params: Params, extractable: bool, usages: Usages, material: Vec<u8>, length: u32) -> Result<Value, Failure> {
    not_empty(usages)?;
    let meta = Meta { kind: KeyType::Secret, extractable, alg: alg.to_owned(), usages, params };
    Key { meta, material }.sealed(r.sealer(), vec![("length", Value::from(length))])
}

fn key_pair(r: &Request, alg: &str, params: Params, extractable: bool, usages: Usages, public: Vec<u8>, private: Vec<u8>) -> Result<Value, Failure> {
    let spec = spec(alg)?;
    let private_usages = usages.and(spec.private);
    not_empty(private_usages)?;
    let meta = |kind, extractable, usages| Meta { kind, extractable, alg: alg.to_owned(), usages, params };
    let public = Key { meta: meta(KeyType::Public, true, usages.and(spec.public)), material: public }.sealed(r.sealer(), Vec::new())?;
    let private = Key { meta: meta(KeyType::Private, extractable, private_usages), material: private }.sealed(r.sealer(), Vec::new())?;
    Ok(Value::Object(vec![("publicKey", public), ("privateKey", private)]))
}

pub enum ExportedKey {
    Bytes(Vec<u8>),
    Jwk(Json),
}

impl ExportedKey {
    pub fn into_value(self) -> Value {
        match self {
            ExportedKey::Bytes(bytes) => buffer(bytes),
            ExportedKey::Jwk(jwk) => Value::Json(jwk),
        }
    }

    pub fn into_bytes(self) -> Result<Vec<u8>, Failure> {
        match self {
            ExportedKey::Bytes(bytes) => Ok(bytes),
            ExportedKey::Jwk(jwk) => serde_json::to_vec(&jwk).map_err(|_| operation("The JWK could not be serialized")),
        }
    }
}

pub fn export(r: &Request, key: &Key) -> Result<ExportedKey, Failure> {
    let format = Format::named(r.text("format")?)?;
    let alg = key.meta.alg.as_str();
    let spec = spec(alg)?;
    if spec.family == Family::Kdf {
        return Err(not_supported(format!("{alg} keys cannot be exported")));
    }
    if !key.meta.extractable {
        return Err(invalid_access("The key is not extractable"));
    }
    let material = key.material.as_slice();
    let jwk = |exported: Exported| Ok(ExportedKey::Jwk(exported.finish(key.meta.usages, key.meta.extractable)));
    let private = key.meta.kind == KeyType::Private;
    match (spec.family, format) {
        (Family::Aes(_) | Family::Hmac, Format::Raw) => Ok(ExportedKey::Bytes(material.to_vec())),
        (Family::Aes(suffix), Format::Jwk) => jwk(Exported::new("oct").bytes("k", material).text("alg", &format!("A{}{suffix}", material.len() * 8))),
        (Family::Hmac, Format::Jwk) => jwk(Exported::new("oct").bytes("k", material).text("alg", hmac_jwk_alg(key.hash()?))),
        (Family::Ec | Family::Okp | Family::Rsa, Format::Spki) => {
            key.require_type(KeyType::Public)?;
            Ok(ExportedKey::Bytes(material.to_vec()))
        }
        (Family::Ec | Family::Okp | Family::Rsa, Format::Pkcs8) => {
            key.require_type(KeyType::Private)?;
            Ok(ExportedKey::Bytes(material.to_vec()))
        }
        (Family::Ec, Format::Raw) => {
            key.require_type(KeyType::Public)?;
            Ok(ExportedKey::Bytes(ec::Public::from_spki(key.curve()?, material)?.0))
        }
        (Family::Okp, Format::Raw) => {
            key.require_type(KeyType::Public)?;
            Ok(ExportedKey::Bytes(okp_of(alg)?.read_spki(material)?.to_vec()))
        }
        (Family::Ec, Format::Jwk) => {
            let curve = key.curve()?;
            let (point, scalar) = if private {
                let key = ec::Private::from_pkcs8(curve, material)?;
                (key.point, Some(key.scalar))
            } else {
                (ec::Public::from_spki(curve, material)?.0, None)
            };
            let public = ec::Public(point);
            let (x, y) = public.coordinates(curve);
            let exported = Exported::new("EC").text("crv", curve.name()).bytes("x", x).bytes("y", y);
            jwk(match scalar {
                Some(d) => exported.bytes("d", &d),
                None => exported,
            })
        }
        (Family::Okp, Format::Jwk) => {
            let okp = okp_of(alg)?;
            let (public, secret) = if private {
                let secret = okp.read_pkcs8(material)?;
                (okp.public_of(&secret), Some(secret))
            } else {
                (okp.read_spki(material)?, None)
            };
            let mut exported = Exported::new("OKP").text("crv", alg).bytes("x", &public);
            if okp == Okp::Ed25519 {
                exported = exported.text("alg", "Ed25519");
            }
            jwk(match secret {
                Some(d) => exported.bytes("d", &d),
                None => exported,
            })
        }
        (Family::Rsa, Format::Jwk) => {
            let parts = if private { rsa::private_components(&rsa::from_pkcs8(material)?)? } else { rsa::public_components(&rsa::from_spki(material)?) };
            let mut exported = Exported::new("RSA").text("alg", rsa_jwk_alg(alg, key.hash()?)).bytes("n", &parts.n).bytes("e", &parts.e);
            if let Some(members) = parts.private {
                for (name, value) in ["d", "p", "q", "dp", "dq", "qi"].into_iter().zip(members) {
                    exported = exported.bytes(name, &value);
                }
            }
            jwk(exported)
        }
        _ => Err(not_supported(format!("{alg} keys cannot be exported in the {} format", format.name()))),
    }
}
