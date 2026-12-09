mod aes;
mod asn1;
mod ec;
mod hash;
mod kdf;
mod okp;
mod rsa;

use std::sync::{Arc, OnceLock};

use crate::host::binding::{Buffer, Error, ErrorKind, Executor, Input, Later, Store, Value, View};
use crate::host::offload;

use ec::Curve;
use hash::Hash;
use okp::Okp;

const WORKERS: usize = 2;

fn workers() -> Arc<dyn Executor> {
    static POOL: OnceLock<Arc<offload::Pool>> = OnceLock::new();
    POOL.get_or_init(|| Arc::new(offload::Pool::new("acde-crypto", WORKERS))).clone()
}

pub type Failure = Error;

pub fn data(message: impl Into<String>) -> Failure {
    Error::failure(message, None, "DataError")
}

pub fn operation(message: impl Into<String>) -> Failure {
    Error::failure(message, None, "OperationError")
}

fn not_supported(message: impl Into<String>) -> Failure {
    Error::failure(message, None, "NotSupportedError")
}

fn malformed(message: impl Into<String>) -> Failure {
    Error::new(ErrorKind::Type, message)
}

fn buffer(bytes: Vec<u8>) -> Value {
    Value::Buffer(Buffer::new(Store::Owned(bytes), View::ArrayBuffer))
}

struct Request(Input);

impl Request {
    fn text(&self, name: &str) -> Result<&str, Failure> {
        self.0.get(name).and_then(Input::as_str).ok_or_else(|| malformed(format!("crypto: {name} is not a string")))
    }

    fn bytes(&self, name: &str) -> Result<&[u8], Failure> {
        self.0.get(name).and_then(Input::bytes).ok_or_else(|| malformed(format!("crypto: {name} is not a buffer")))
    }

    fn optional(&self, name: &str) -> Option<&[u8]> {
        self.0.get(name).and_then(Input::bytes)
    }

    fn member(&self, name: &str) -> Result<&[u8], Failure> {
        self.optional(name).ok_or_else(|| data(format!("The JWK has no {name} member")))
    }

    fn number(&self, name: &str) -> Option<f64> {
        match self.0.get(name) {
            Some(Input::Number(n)) => Some(*n),
            _ => None,
        }
    }

    fn count(&self, name: &str) -> Result<u32, Failure> {
        self.number(name)
            .filter(|n| n.fract() == 0.0 && *n >= 0.0 && *n <= f64::from(u32::MAX))
            .map(|n| n as u32)
            .ok_or_else(|| malformed(format!("crypto: {name} is not a count")))
    }

    fn length(&self) -> Result<Option<u32>, Failure> {
        match self.number("length") {
            None => Ok(None),
            Some(_) => self.count("length").map(Some),
        }
    }

    fn hash(&self) -> Result<Hash, Failure> {
        let name = self.text("hash")?;
        Hash::named(name).ok_or_else(|| not_supported(format!("{name} is not a supported hash")))
    }

    fn curve(&self) -> Result<Curve, Failure> {
        let name = self.text("curve")?;
        Curve::named(name).ok_or_else(|| not_supported(format!("{name} is not a supported curve")))
    }

    fn private(&self) -> Result<bool, Failure> {
        Ok(self.text("type")? == "private")
    }
}

fn okp(alg: &str) -> Result<Okp, Failure> {
    Okp::named(alg).ok_or_else(|| not_supported(format!("{alg} is not an OKP algorithm")))
}

fn random_bits(bits: u32) -> Vec<u8> {
    let mut out = vec![0u8; bits.div_ceil(8) as usize];
    rand::Rng::fill_bytes(&mut rand::rng(), &mut out);
    truncate(out, bits)
}

fn truncate(mut bytes: Vec<u8>, bits: u32) -> Vec<u8> {
    bytes.truncate(bits.div_ceil(8) as usize);
    let spare = (8 - bits % 8) % 8;
    if let Some(last) = bytes.last_mut() {
        *last &= 0xffu8 << spare;
    }
    bytes
}

fn first_bits(secret: Vec<u8>, length: Option<u32>) -> Result<Vec<u8>, Failure> {
    let Some(bits) = length else { return Ok(secret) };
    if bits as usize > secret.len() * 8 {
        return Err(operation("The requested length is longer than the shared secret"));
    }
    Ok(truncate(secret, bits))
}

fn pair(public: Vec<u8>, private: Vec<u8>) -> Value {
    Value::Object(vec![("public", Value::from(public)), ("private", Value::from(private))])
}

fn imported(kind: &str, key: Vec<u8>) -> Vec<(&'static str, Value)> {
    vec![("type", Value::String(kind.into())), ("key", Value::from(key))]
}

fn generate(alg: &str, r: &Request) -> Result<Value, Failure> {
    match alg {
        "AES-CBC" | "AES-CTR" | "AES-GCM" | "AES-KW" | "HMAC" => Ok(Value::from(random_bits(r.count("length")?))),
        "RSASSA-PKCS1-v1_5" | "RSA-PSS" | "RSA-OAEP" => {
            let (public, private) = rsa::generate(r.count("modulusLength")?, r.bytes("publicExponent")?)?;
            Ok(pair(public, private))
        }
        "ECDSA" | "ECDH" => {
            let curve = r.curve()?;
            let key = ec::Private::generate(curve);
            Ok(pair(ec::Public(key.point.clone()).spki(curve)?, key.pkcs8(curve)?))
        }
        "Ed25519" | "X25519" => {
            let okp = okp(alg)?;
            let private = okp.generate();
            Ok(pair(okp.spki(&okp.public_of(&private))?, okp.pkcs8(&private)?))
        }
        _ => Err(not_supported(format!("{alg} cannot generate keys"))),
    }
}

fn import_rsa(r: &Request) -> Result<Value, Failure> {
    let (private, public) = match r.text("format")? {
        "spki" => (None, rsa::from_spki(r.bytes("keyData")?)?),
        "pkcs8" => {
            let key = rsa::from_pkcs8(r.bytes("keyData")?)?;
            let public = key.to_public_key();
            (Some(key), public)
        }
        "jwk" => {
            let (n, e) = (r.member("n")?, r.member("e")?);
            if r.optional("d").is_some() {
                let names = ["d", "p", "q", "dp", "dq", "qi"];
                let mut members: [&[u8]; 6] = [&[]; 6];
                for (slot, name) in members.iter_mut().zip(names) {
                    *slot = r.member(name)?;
                }
                let key = rsa::from_private_components(n, e, members)?;
                let public = key.to_public_key();
                (Some(key), public)
            } else {
                (None, rsa::from_public_components(n, e)?)
            }
        }
        format => return Err(not_supported(format!("RSA keys cannot be imported from {format}"))),
    };
    let mut fields = match &private {
        Some(key) => imported("private", rsa::pkcs8(key)?),
        None => imported("public", rsa::spki(&public)?),
    };
    fields.push(("modulusLength", Value::from(rsa::modulus_length(&public))));
    fields.push(("publicExponent", Value::from(rsa::public_components(&public).e)));
    Ok(Value::Object(fields))
}

fn import_ec(r: &Request) -> Result<Value, Failure> {
    let curve = r.curve()?;
    let fields = match r.text("format")? {
        "spki" => imported("public", ec::Public::from_spki(curve, r.bytes("keyData")?)?.spki(curve)?),
        "raw" => imported("public", ec::Public::from_point(curve, r.bytes("keyData")?)?.spki(curve)?),
        "pkcs8" => imported("private", ec::Private::from_pkcs8(curve, r.bytes("keyData")?)?.pkcs8(curve)?),
        "jwk" => {
            let (x, y) = (r.member("x")?, r.member("y")?);
            if x.len() != curve.size() || y.len() != curve.size() {
                return Err(data("The JWK coordinates have the wrong length for the curve"));
            }
            let public = ec::Public::from_point(curve, &[&[4u8][..], x, y].concat())?;
            match r.optional("d") {
                Some(d) => {
                    let private = ec::Private::from_scalar(curve, d)?;
                    if private.point != public.0 {
                        return Err(data("The JWK x and y do not belong to d"));
                    }
                    imported("private", private.pkcs8(curve)?)
                }
                None => imported("public", public.spki(curve)?),
            }
        }
        format => return Err(not_supported(format!("EC keys cannot be imported from {format}"))),
    };
    Ok(Value::Object(fields))
}

fn import_okp(alg: &str, r: &Request) -> Result<Value, Failure> {
    let okp = okp(alg)?;
    let fields = match r.text("format")? {
        "spki" => imported("public", okp.spki(&okp.read_spki(r.bytes("keyData")?)?)?),
        "raw" => imported("public", okp.spki(&okp.raw_public(r.bytes("keyData")?)?)?),
        "pkcs8" => imported("private", okp.pkcs8(&okp.read_pkcs8(r.bytes("keyData")?)?)?),
        "jwk" => {
            let public = okp.raw_public(r.member("x")?)?;
            match r.optional("d") {
                Some(d) => {
                    let private = <[u8; okp::SIZE]>::try_from(d).map_err(|_| data("The JWK d member must be 32 bytes"))?;
                    if okp.public_of(&private) != public {
                        return Err(data("The JWK x does not belong to d"));
                    }
                    imported("private", okp.pkcs8(&private)?)
                }
                None => imported("public", okp.spki(&public)?),
            }
        }
        format => return Err(not_supported(format!("{alg} keys cannot be imported from {format}"))),
    };
    Ok(Value::Object(fields))
}

fn import(alg: &str, r: &Request) -> Result<Value, Failure> {
    match alg {
        "RSASSA-PKCS1-v1_5" | "RSA-PSS" | "RSA-OAEP" => import_rsa(r),
        "ECDSA" | "ECDH" => import_ec(r),
        "Ed25519" | "X25519" => import_okp(alg, r),
        _ => Err(not_supported(format!("{alg} keys are not imported natively"))),
    }
}

fn export(alg: &str, r: &Request) -> Result<Value, Failure> {
    let (format, key, private) = (r.text("format")?, r.bytes("key")?, r.private()?);
    match (alg, format) {
        ("ECDSA" | "ECDH", "raw") if !private => Ok(buffer(ec::Public::from_spki(r.curve()?, key)?.0)),
        ("ECDSA" | "ECDH", "jwk") => {
            let curve = r.curve()?;
            let (point, scalar) = if private {
                let key = ec::Private::from_pkcs8(curve, key)?;
                (key.point, Some(key.scalar))
            } else {
                (ec::Public::from_spki(curve, key)?.0, None)
            };
            let public = ec::Public(point);
            let (x, y) = public.coordinates(curve);
            let mut fields = vec![("x", Value::from(x.to_vec())), ("y", Value::from(y.to_vec()))];
            fields.extend(scalar.map(|d| ("d", Value::from(d))));
            Ok(Value::Object(fields))
        }
        ("Ed25519" | "X25519", "raw") if !private => Ok(buffer(okp(alg)?.read_spki(key)?.to_vec())),
        ("Ed25519" | "X25519", "jwk") => {
            let okp = okp(alg)?;
            let (public, secret) = if private {
                let secret = okp.read_pkcs8(key)?;
                (okp.public_of(&secret), Some(secret))
            } else {
                (okp.read_spki(key)?, None)
            };
            let mut fields = vec![("x", Value::from(public.to_vec()))];
            fields.extend(secret.map(|d| ("d", Value::from(d.to_vec()))));
            Ok(Value::Object(fields))
        }
        ("RSASSA-PKCS1-v1_5" | "RSA-PSS" | "RSA-OAEP", "jwk") => {
            let parts = if private { rsa::private_components(&rsa::from_pkcs8(key)?)? } else { rsa::public_components(&rsa::from_spki(key)?) };
            let mut fields = vec![("n", Value::from(parts.n)), ("e", Value::from(parts.e))];
            if let Some(members) = parts.private {
                fields.extend(["d", "p", "q", "dp", "dq", "qi"].into_iter().zip(members.map(Value::from)));
            }
            Ok(Value::Object(fields))
        }
        _ => Err(not_supported(format!("{alg} keys cannot be exported natively as {format}"))),
    }
}

fn cipher(alg: &str, r: &Request, encrypt: bool) -> Result<Vec<u8>, Failure> {
    let (key, data) = (r.bytes("key")?, r.bytes("data")?);
    match alg {
        "AES-CBC" if encrypt => aes::cbc_encrypt(key, r.bytes("iv")?, data),
        "AES-CBC" => aes::cbc_decrypt(key, r.bytes("iv")?, data),
        "AES-CTR" => aes::ctr(key, r.bytes("counter")?, r.count("length")?, data),
        "AES-GCM" => {
            let (iv, aad, tag) = (r.bytes("iv")?, r.optional("additionalData").unwrap_or_default(), r.count("tagLength")?);
            if encrypt { aes::gcm_encrypt(key, iv, aad, tag, data) } else { aes::gcm_decrypt(key, iv, aad, tag, data) }
        }
        "AES-KW" if encrypt => aes::kw_wrap(key, data),
        "AES-KW" => aes::kw_unwrap(key, data),
        "RSA-OAEP" => {
            let (hash, label) = (r.hash()?, r.optional("label").unwrap_or_default());
            if encrypt { rsa::encrypt(&rsa::from_spki(key)?, hash, label, data) } else { rsa::decrypt(&rsa::from_pkcs8(key)?, hash, label, data) }
        }
        _ => Err(not_supported(format!("{alg} cannot encrypt or decrypt"))),
    }
}

fn rsa_scheme(alg: &str, r: &Request) -> Result<rsa::Scheme, Failure> {
    match alg {
        "RSA-PSS" => Ok(rsa::Scheme::Pss(r.count("saltLength")? as usize)),
        _ => Ok(rsa::Scheme::Pkcs1),
    }
}

fn sign(alg: &str, r: &Request) -> Result<Vec<u8>, Failure> {
    let (key, data) = (r.bytes("key")?, r.bytes("data")?);
    match alg {
        "HMAC" => Ok(r.hash()?.mac(key, data)),
        "ECDSA" => {
            let curve = r.curve()?;
            ec::Private::from_pkcs8(curve, key)?.sign(curve, r.hash()?, data)
        }
        "RSASSA-PKCS1-v1_5" | "RSA-PSS" => rsa::sign(&rsa::from_pkcs8(key)?, rsa_scheme(alg, r)?, r.hash()?, data),
        "Ed25519" => Okp::Ed25519.sign(&Okp::Ed25519.read_pkcs8(key)?, data),
        _ => Err(not_supported(format!("{alg} cannot sign"))),
    }
}

fn verify(alg: &str, r: &Request) -> Result<bool, Failure> {
    let (key, data, signature) = (r.bytes("key")?, r.bytes("data")?, r.bytes("signature")?);
    match alg {
        "HMAC" => Ok(r.hash()?.mac_matches(key, data, signature)),
        "ECDSA" => {
            let curve = r.curve()?;
            ec::verify(curve, &ec::Public::from_spki(curve, key)?, r.hash()?, data, signature)
        }
        "RSASSA-PKCS1-v1_5" | "RSA-PSS" => Ok(rsa::verify(&rsa::from_spki(key)?, rsa_scheme(alg, r)?, r.hash()?, data, signature)),
        "Ed25519" => Ok(Okp::Ed25519.verify(&Okp::Ed25519.read_spki(key)?, data, signature)),
        _ => Err(not_supported(format!("{alg} cannot verify"))),
    }
}

fn derive(alg: &str, r: &Request) -> Result<Vec<u8>, Failure> {
    let key = r.bytes("key")?;
    let length = r.length()?;
    let needed = || length.ok_or_else(|| operation(format!("{alg} needs a length")));
    match alg {
        "HKDF" => kdf::hkdf(r.hash()?, key, r.bytes("salt")?, r.bytes("info")?, needed()?),
        "PBKDF2" => kdf::pbkdf2(r.hash()?, key, r.bytes("salt")?, r.count("iterations")?, needed()?),
        "ECDH" => {
            let curve = r.curve()?;
            let secret = ec::Private::from_pkcs8(curve, key)?.agree(curve, &ec::Public::from_spki(curve, r.bytes("public")?)?)?;
            first_bits(secret, length)
        }
        "X25519" => {
            let private = Okp::X25519.read_pkcs8(key)?;
            let public = Okp::X25519.read_spki(r.bytes("public")?)?;
            first_bits(Okp::X25519.agree(&private, &public)?, length)
        }
        _ => Err(not_supported(format!("{alg} cannot derive bits"))),
    }
}

fn run(op: &str, r: &Request) -> Result<Value, Failure> {
    let alg = r.text("alg")?;
    match op {
        "generate" => generate(alg, r),
        "import" => import(alg, r),
        "export" => export(alg, r),
        "encrypt" => cipher(alg, r, true).map(buffer),
        "decrypt" => cipher(alg, r, false).map(buffer),
        "sign" => sign(alg, r).map(buffer),
        "verify" => verify(alg, r).map(Value::Bool),
        "derive" => derive(alg, r).map(buffer),
        _ => Err(malformed(format!("crypto: unknown operation {op}"))),
    }
}

crate::host::binding::natives! { pub(crate) CRYPTO:
    "digest" => fn digest_native(args) {
        let name = args.string(0);
        let hash = Hash::named(&name).ok_or_else(|| malformed(format!("digest: unknown algorithm {name}")))?;
        let data = args.bytes(1).ok_or_else(|| malformed("digest: data is not an ArrayBuffer or a view"))?;
        Ok(Value::Later(Later::on(workers(), move || Ok(buffer(hash.digest(&data))))))
    }
    "run" => fn run_native(args) {
        let op = args.string(0);
        let request = Request(args.input(1));
        Ok(Value::Later(Later::on(workers(), move || run(&op, &request))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(fields: Vec<(&str, Input)>) -> Request {
        Request(Input::Object(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()))
    }

    fn text(value: &str) -> Input {
        Input::String(value.to_owned())
    }

    fn bytes(value: &[u8]) -> Input {
        Input::Bytes(value.to_vec())
    }

    fn output(value: Value) -> Vec<u8> {
        match value {
            Value::Buffer(buffer) => buffer.store.as_slice().to_vec(),
            _ => panic!("not a buffer"),
        }
    }

    fn field(value: &Value, name: &str) -> Vec<u8> {
        let Value::Object(fields) = value else { panic!("not an object") };
        match fields.iter().find(|(key, _)| *key == name) {
            Some((_, Value::Buffer(buffer))) => buffer.store.as_slice().to_vec(),
            _ => panic!("no {name}"),
        }
    }

    #[test]
    fn trailing_bits_are_cleared() {
        assert_eq!(truncate(vec![0xff, 0xff, 0xff], 12), vec![0xff, 0xf0]);
        assert_eq!(truncate(vec![0xff, 0xff], 16), vec![0xff, 0xff]);
        assert_eq!(random_bits(7).len(), 1);
        assert_eq!(random_bits(7)[0] & 1, 0);
        assert!(first_bits(vec![1; 32], Some(257)).is_err());
        assert_eq!(first_bits(vec![0xff; 32], None).unwrap().len(), 32);
    }

    #[test]
    fn failures_carry_their_dom_exception_name() {
        let r = request(vec![("alg", text("HKDF")), ("hash", text("SHA-256")), ("key", bytes(b"k")), ("salt", bytes(b"")), ("info", bytes(b""))]);
        let error = run("derive", &r).err().unwrap();
        assert_eq!(error.code.as_deref(), Some("OperationError"));
        let r = request(vec![("alg", text("ECDSA")), ("curve", text("P-256")), ("format", text("raw")), ("keyData", bytes(&[4; 65]))]);
        assert_eq!(run("import", &r).err().unwrap().code.as_deref(), Some("DataError"));
    }

    #[test]
    fn ecdh_keys_agree_through_the_request_protocol() {
        let generate = |alg: &str| run("generate", &request(vec![("alg", text(alg)), ("curve", text("P-384"))])).unwrap();
        let (a, b) = (generate("ECDH"), generate("ECDH"));
        let derive = |mine: &Value, theirs: &Value| {
            output(
                run(
                    "derive",
                    &request(vec![
                        ("alg", text("ECDH")),
                        ("curve", text("P-384")),
                        ("key", bytes(&field(mine, "private"))),
                        ("public", bytes(&field(theirs, "public"))),
                        ("length", Input::Number(100.0)),
                    ]),
                )
                .unwrap(),
            )
        };
        let shared = derive(&a, &b);
        assert_eq!(shared, derive(&b, &a));
        assert_eq!(shared.len(), 13);
        assert_eq!(shared[12] & 0x0f, 0);
    }

    #[test]
    fn hmac_signs_and_verifies() {
        let base = || vec![("alg", text("HMAC")), ("hash", text("SHA-256")), ("key", bytes(b"key")), ("data", bytes(b"data"))];
        let tag = output(run("sign", &request(base())).unwrap());
        let mut fields = base();
        fields.push(("signature", bytes(&tag)));
        assert!(matches!(run("verify", &request(fields)).unwrap(), Value::Bool(true)));
    }
}
