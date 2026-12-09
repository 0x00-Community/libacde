mod aes;
mod asn1;
mod ec;
mod hash;
mod jwk;
mod kdf;
mod keys;
mod okp;
mod rsa;
mod seal;

use std::cell::RefCell;
use std::sync::{Arc, OnceLock};

use crate::host::binding::{Buffer, Error, ErrorKind, Executor, Input, Later, Store, Value, View};
use crate::host::offload;

use ec::Curve;
use hash::Hash;
use okp::Okp;
use seal::{Key, KeyType, Sealer, Usage, Usages};

const WORKERS: usize = 2;

const MOST_THREADS: usize = 8;

const LINGER: std::time::Duration = std::time::Duration::from_secs(2);

crate::host::realm::realm_local! {
    static SCOPE: RefCell<Option<Arc<str>>> = const { RefCell::new(None) };
    static LANE: RefCell<Option<offload::Lane>> = const { RefCell::new(None) };
    static ENDED: RefCell<Option<offload::Ended>> = const { RefCell::new(None) };
}

pub(crate) fn adopt(partition: Option<Arc<str>>, ended: Option<offload::Ended>) {
    let partition = partition.unwrap_or_else(own_partition);
    SCOPE.with(|s| *s.borrow_mut() = Some(partition));
    ENDED.with(|e| *e.borrow_mut() = ended);
    let left = LANE.with(|l| l.borrow_mut().take());
    drop(left);
}

pub(crate) fn scope() -> Arc<str> {
    SCOPE.with(|s| s.borrow_mut().get_or_insert_with(own_partition).clone())
}

pub(crate) fn clear() {
    SCOPE.with(|s| s.borrow_mut().take());
    let ended = ENDED.with(|e| e.borrow_mut().take());
    drop(ended);
    let left = LANE.with(|l| l.borrow_mut().take());
    drop(left);
}

fn own_partition() -> Arc<str> {
    Arc::from(format!("realm:{:032x}", rand::random::<u128>()))
}

fn here() -> seal::Scope {
    let origin = crate::host::origin::held().map(|held| crate::host::origin::read(&held).origin().clone());
    seal::Scope::new(scope(), origin)
}

fn threads() -> usize {
    std::thread::available_parallelism().map_or(WORKERS * 2, usize::from).clamp(WORKERS * 2, MOST_THREADS)
}

fn lanes() -> &'static Arc<offload::Lanes> {
    static LANES: OnceLock<Arc<offload::Lanes>> = OnceLock::new();
    let limits = offload::Limits { jobs: QUEUED_JOBS, lane_bytes: LANE_BYTES, group_bytes: APP_BYTES };
    LANES.get_or_init(|| Arc::new(offload::Lanes::new("acde-crypto", threads(), WORKERS, limits, LINGER)))
}

fn lane<R>(with: impl FnOnce(&offload::Lane) -> R) -> R {
    let (partition, ended) = (scope(), ENDED.with(|e| e.borrow().clone()));
    LANE.with(|l| with(l.borrow_mut().get_or_insert_with(|| lanes().open(partition, ended))))
}

const QUEUED_JOBS: usize = 1024;

const LANE_BYTES: usize = 256 << 20;

const APP_BYTES: usize = 512 << 20;

fn queued(bytes: usize) -> Result<Arc<dyn Executor>, Failure> {
    lane(|lane| lane.reserve(bytes)).map_err(|full| {
        let told = match full {
            offload::Full::Jobs => format!("This realm already has {QUEUED_JOBS} crypto operations pending"),
            offload::Full::LaneBytes => format!("This realm's pending crypto operations already hold up to {} MiB", LANE_BYTES >> 20),
            offload::Full::GroupBytes => format!("This app's pending crypto operations already hold up to {} MiB", APP_BYTES >> 20),
            offload::Full::Closed => "This realm's crypto has closed".to_owned(),
        };
        Error::failure(told, None, "QuotaExceededError")
    })
}

fn guarded(stop: &offload::Stop, work: impl FnOnce() -> Result<Value, Failure>) -> Result<Value, Failure> {
    if stop.stopped() {
        return Err(operation("The realm that asked for this crypto operation has ended"));
    }
    work()
}

fn weight(input: &Input) -> usize {
    match input {
        Input::Bytes(bytes) => bytes.len(),
        Input::String(text) => text.len(),
        Input::Array(items) => items.iter().map(weight).sum(),
        Input::Object(fields) => fields.iter().map(|(name, value)| name.len() + weight(value)).sum(),
        Input::Undefined | Input::Null | Input::Bool(_) | Input::Number(_) | Input::Other => 0,
    }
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

fn invalid_access(message: impl Into<String>) -> Failure {
    Error::failure(message, None, "InvalidAccessError")
}

fn syntax(message: impl Into<String>) -> Failure {
    Error::failure(message, None, "SyntaxError")
}

fn malformed(message: impl Into<String>) -> Failure {
    Error::new(ErrorKind::Type, message)
}

fn buffer(bytes: Vec<u8>) -> Value {
    Value::Buffer(Buffer::new(Store::Owned(bytes), View::ArrayBuffer))
}

#[derive(Clone, Copy)]
struct Request<'a>(&'a Input, &'a Sealer, &'a offload::Stop);

impl<'a> Request<'a> {
    fn text(&self, name: &str) -> Result<&'a str, Failure> {
        self.0.get(name).and_then(Input::as_str).ok_or_else(|| malformed(format!("crypto: {name} is not a string")))
    }

    fn bytes(&self, name: &str) -> Result<&'a [u8], Failure> {
        self.0.get(name).and_then(Input::bytes).ok_or_else(|| malformed(format!("crypto: {name} is not a buffer")))
    }

    fn optional(&self, name: &str) -> Option<&'a [u8]> {
        self.0.get(name).and_then(Input::bytes)
    }

    fn flag(&self, name: &str) -> Result<bool, Failure> {
        match self.0.get(name) {
            Some(Input::Bool(flag)) => Ok(*flag),
            _ => Err(malformed(format!("crypto: {name} is not a boolean"))),
        }
    }

    fn usages(&self, name: &str) -> Result<Usages, Failure> {
        Usages::read(self.0.get(name))
    }

    fn key(&self, name: &str) -> Result<Key, Failure> {
        Key::open(self.0.get(name), self.1)
    }

    fn sealer(&self) -> &'a Sealer {
        self.1
    }

    fn stop(&self) -> &'a offload::Stop {
        self.2
    }

    fn part(&self, name: &str) -> Result<Request<'a>, Failure> {
        self.0
            .get(name)
            .filter(|part| part.is_object())
            .map(|part| Request(part, self.1, self.2))
            .ok_or_else(|| malformed(format!("crypto: {name} is not an object")))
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

fn cipher(alg: &str, r: &Request, sealed: &Key, encrypt: bool, data: &[u8]) -> Result<Vec<u8>, Failure> {
    let key = sealed.material.as_slice();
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
            let (hash, label) = (sealed.hash()?, r.optional("label").unwrap_or_default());
            if encrypt { rsa::encrypt(&rsa::from_spki(key)?, hash, label, data) } else { rsa::decrypt(&rsa::from_pkcs8(key)?, hash, label, data) }
        }
        _ => Err(not_supported(format!("{alg} cannot encrypt or decrypt"))),
    }
}

fn crypt(r: &Request, encrypt: bool) -> Result<Vec<u8>, Failure> {
    let alg = r.text("alg")?;
    if alg == "AES-KW" {
        return Err(not_supported("AES-KW only wraps and unwraps keys"));
    }
    let key = r.key("key")?;
    key.require(alg, if encrypt { Usage::Encrypt } else { Usage::Decrypt }, keys::role(alg, !encrypt)?)?;
    cipher(alg, r, &key, encrypt, r.bytes("data")?)
}

fn wrap(r: &Request) -> Result<Vec<u8>, Failure> {
    let alg = r.text("alg")?;
    let wrapping = r.key("key")?;
    wrapping.require(alg, Usage::WrapKey, keys::role(alg, false)?)?;
    let target = r.part("export")?;
    let exported = keys::export(&target, &target.key("key")?)?.into_bytes()?;
    cipher(alg, r, &wrapping, true, &exported)
}

fn unwrap(r: &Request) -> Result<Value, Failure> {
    let alg = r.text("alg")?;
    let unwrapping = r.key("key")?;
    unwrapping.require(alg, Usage::UnwrapKey, keys::role(alg, true)?)?;
    let plain = cipher(alg, r, &unwrapping, false, r.bytes("data")?)?;
    keys::import(&r.part("import")?, &plain)
}

fn rsa_scheme(alg: &str, r: &Request) -> Result<rsa::Scheme, Failure> {
    match alg {
        "RSA-PSS" => Ok(rsa::Scheme::Pss(r.count("saltLength")? as usize)),
        _ => Ok(rsa::Scheme::Pkcs1),
    }
}

fn sign(r: &Request) -> Result<Vec<u8>, Failure> {
    let alg = r.text("alg")?;
    let key = r.key("key")?;
    key.require(alg, Usage::Sign, keys::role(alg, true)?)?;
    let (sealed, key, data) = (&key, key.material.as_slice(), r.bytes("data")?);
    match alg {
        "HMAC" => Ok(sealed.hash()?.mac(key, data)),
        "ECDSA" => {
            let curve = sealed.curve()?;
            ec::Private::from_pkcs8(curve, key)?.sign(curve, r.hash()?, data)
        }
        "RSASSA-PKCS1-v1_5" | "RSA-PSS" => rsa::sign(&rsa::from_pkcs8(key)?, rsa_scheme(alg, r)?, sealed.hash()?, data),
        "Ed25519" => Okp::Ed25519.sign(&Okp::Ed25519.read_pkcs8(key)?, data),
        _ => Err(not_supported(format!("{alg} cannot sign"))),
    }
}

fn verify(r: &Request) -> Result<bool, Failure> {
    let alg = r.text("alg")?;
    let key = r.key("key")?;
    key.require(alg, Usage::Verify, keys::role(alg, false)?)?;
    let (sealed, key, data, signature) = (&key, key.material.as_slice(), r.bytes("data")?, r.bytes("signature")?);
    match alg {
        "HMAC" => Ok(sealed.hash()?.mac_matches(key, data, signature)),
        "ECDSA" => {
            let curve = sealed.curve()?;
            ec::verify(curve, &ec::Public::from_spki(curve, key)?, r.hash()?, data, signature)
        }
        "RSASSA-PKCS1-v1_5" | "RSA-PSS" => Ok(rsa::verify(&rsa::from_spki(key)?, rsa_scheme(alg, r)?, sealed.hash()?, data, signature)),
        "Ed25519" => Ok(Okp::Ed25519.verify(&Okp::Ed25519.read_spki(key)?, data, signature)),
        _ => Err(not_supported(format!("{alg} cannot verify"))),
    }
}

fn peer(base: &Key, r: &Request) -> Result<Key, Failure> {
    let alg = base.meta.alg.as_str();
    let peer = r.key("public")?;
    if peer.meta.kind != KeyType::Public {
        return Err(invalid_access("The public member is not a public key"));
    }
    if peer.meta.alg != alg {
        return Err(invalid_access(format!("The public key is not an {alg} key")));
    }
    if peer.meta.params.curve != base.meta.params.curve {
        return Err(invalid_access("The keys are on different curves"));
    }
    Ok(peer)
}

fn derive(r: &Request, usage: Usage) -> Result<Vec<u8>, Failure> {
    let alg = r.text("alg")?;
    let base = r.key("key")?;
    base.require(alg, usage, keys::role(alg, true)?)?;
    let key = base.material.as_slice();
    let length = r.length()?;
    let needed = || length.ok_or_else(|| operation(format!("{alg} needs a length")));
    match alg {
        "HKDF" => kdf::hkdf(r.hash()?, key, r.bytes("salt")?, r.bytes("info")?, needed()?, r.stop()),
        "PBKDF2" => kdf::pbkdf2(r.hash()?, key, r.bytes("salt")?, r.count("iterations")?, needed()?, r.stop()),
        "ECDH" => {
            let curve = base.curve()?;
            let public = peer(&base, r)?;
            let secret = ec::Private::from_pkcs8(curve, key)?.agree(curve, &ec::Public::from_spki(curve, &public.material)?)?;
            first_bits(secret, length)
        }
        "X25519" => {
            let private = Okp::X25519.read_pkcs8(key)?;
            let public = Okp::X25519.read_spki(&peer(&base, r)?.material)?;
            first_bits(Okp::X25519.agree(&private, &public)?, length)
        }
        _ => Err(not_supported(format!("{alg} cannot derive bits"))),
    }
}

fn derive_key(r: &Request) -> Result<Value, Failure> {
    let bits = derive(r, Usage::DeriveKey)?;
    keys::import(&r.part("import")?, &bits)
}

fn run(op: &str, r: &Request) -> Result<Value, Failure> {
    match op {
        "generate" => keys::generate(r),
        "import" => keys::import(r, r.bytes("keyData")?),
        "export" => keys::export(r, &r.key("key")?).map(keys::ExportedKey::into_value),
        "encrypt" => crypt(r, true).map(buffer),
        "decrypt" => crypt(r, false).map(buffer),
        "sign" => sign(r).map(buffer),
        "verify" => verify(r).map(Value::Bool),
        "deriveBits" => derive(r, Usage::DeriveBits).map(buffer),
        "deriveKey" => derive_key(r),
        "wrap" => wrap(r).map(buffer),
        "unwrap" => unwrap(r),
        _ => Err(malformed(format!("crypto: unknown operation {op}"))),
    }
}

crate::host::binding::natives! { pub(crate) CRYPTO:
    "digest" => fn digest_native(args) {
        let name = args.string(0);
        let hash = Hash::named(&name).ok_or_else(|| malformed(format!("digest: unknown algorithm {name}")))?;
        let data = args.bytes(1).ok_or_else(|| malformed("digest: data is not an ArrayBuffer or a view"))?;
        let executor = queued(data.len())?;
        let stop = lane(offload::Lane::stop);
        Ok(Value::Later(Later::on(executor, move || guarded(&stop, || Ok(buffer(hash.digest(&data)))))))
    }
    "run" => fn run_native(args) {
        let op = args.string(0);
        let request = args.input(1);
        let scope = here();
        let executor = queued(weight(&request))?;
        let stop = lane(offload::Lane::stop);
        Ok(Value::Later(Later::on(executor, move || guarded(&stop, || run(&op, &Request(&request, &Sealer::of(&scope), &stop))))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(fields: Vec<(&str, Input)>) -> Input {
        Input::Object(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
    }

    fn call(op: &str, fields: Vec<(&str, Input)>) -> Result<Value, Failure> {
        run(op, &Request(&object(fields), &Sealer::of(&seal::Scope::new(Arc::from("app-test"), None)), &offload::Stop::never()))
    }

    fn copy(input: &Input) -> Input {
        match input {
            Input::Undefined => Input::Undefined,
            Input::Null => Input::Null,
            Input::Bool(flag) => Input::Bool(*flag),
            Input::Number(n) => Input::Number(*n),
            Input::String(text) => Input::String(text.clone()),
            Input::Bytes(bytes) => Input::Bytes(bytes.clone()),
            Input::Array(items) => Input::Array(items.iter().map(copy).collect()),
            Input::Object(fields) => Input::Object(fields.iter().map(|(k, v)| (k.clone(), copy(v))).collect()),
            Input::Other => Input::Other,
        }
    }

    fn text(value: &str) -> Input {
        Input::String(value.to_owned())
    }

    fn bytes(value: &[u8]) -> Input {
        Input::Bytes(value.to_vec())
    }

    fn usages(list: &[&str]) -> Input {
        Input::Array(list.iter().map(|usage| text(usage)).collect())
    }

    fn output(value: Value) -> Vec<u8> {
        match value {
            Value::Buffer(buffer) => buffer.store.as_slice().to_vec(),
            _ => panic!("not a buffer"),
        }
    }

    fn field<'a>(value: &'a Value, name: &str) -> &'a Value {
        let Value::Object(fields) = value else { panic!("not an object") };
        fields.iter().find(|(key, _)| *key == name).map(|(_, value)| value).unwrap_or_else(|| panic!("no {name}"))
    }

    fn handle(created: &Value, alg: &str) -> Input {
        let Value::String(kind) = field(created, "type") else { panic!("no type") };
        let Value::Bool(extractable) = field(created, "extractable") else { panic!("no extractable") };
        let Value::Array(names) = field(created, "usages") else { panic!("no usages") };
        let names = names.iter().map(|name| if let Value::String(name) = name { text(name) } else { panic!("usage") }).collect();
        let Value::Buffer(sealed) = field(created, "sealed") else { panic!("no sealed") };
        object(vec![
            ("sealed", bytes(sealed.store.as_slice())),
            ("type", text(kind)),
            ("extractable", Input::Bool(*extractable)),
            ("alg", text(alg)),
            ("usages", Input::Array(names)),
        ])
    }

    fn bound(created: &Value, alg: &str, param: &str, value: &str) -> Input {
        with(handle(created, alg), param, text(value))
    }

    fn with(mut handle: Input, name: &str, value: Input) -> Input {
        if let Input::Object(fields) = &mut handle {
            fields.retain(|(key, _)| key != name);
            fields.push((name.to_owned(), value));
        }
        handle
    }

    fn code(result: Result<Value, Failure>) -> Option<String> {
        result.err().expect("the operation should fail").code
    }

    fn import_raw(alg: &str, material: &[u8], extractable: bool, wanted: &[&str]) -> Input {
        let created = call(
            "import",
            vec![
                ("alg", text(alg)),
                ("format", text("raw")),
                ("keyData", bytes(material)),
                ("hash", text("SHA-256")),
                ("extractable", Input::Bool(extractable)),
                ("usages", usages(wanted)),
            ],
        )
        .unwrap();
        if alg == "HMAC" { bound(&created, alg, "hash", "SHA-256") } else { handle(&created, alg) }
    }

    fn holds(value: &Value, needle: &[u8]) -> bool {
        match value {
            Value::Buffer(buffer) => buffer.store.as_slice().windows(needle.len()).any(|w| w == needle),
            Value::Object(fields) => fields.iter().any(|(_, value)| holds(value, needle)),
            Value::Array(items) => items.iter().any(|value| holds(value, needle)),
            Value::String(text) => text.as_bytes().windows(needle.len()).any(|w| w == needle),
            Value::Json(json) => json.to_string().as_bytes().windows(needle.len()).any(|w| w == needle),
            _ => false,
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
        let hkdf = import_raw("HKDF", b"k", false, &["deriveBits"]);
        let derive = vec![("alg", text("HKDF")), ("hash", text("SHA-256")), ("key", hkdf), ("salt", bytes(b"")), ("info", bytes(b""))];
        assert_eq!(code(call("deriveBits", derive)).as_deref(), Some("OperationError"));
        let ecdsa = vec![
            ("alg", text("ECDSA")),
            ("curve", text("P-256")),
            ("format", text("raw")),
            ("keyData", bytes(&[4; 65])),
            ("extractable", Input::Bool(true)),
            ("usages", usages(&["verify"])),
        ];
        assert_eq!(code(call("import", ecdsa)).as_deref(), Some("DataError"));
        let wrong = vec![
            ("alg", text("AES-GCM")),
            ("format", text("raw")),
            ("keyData", bytes(&[0; 15])),
            ("extractable", Input::Bool(true)),
            ("usages", usages(&["encrypt"])),
        ];
        assert_eq!(code(call("import", wrong)).as_deref(), Some("DataError"));
        let signing = vec![
            ("alg", text("AES-GCM")),
            ("format", text("raw")),
            ("keyData", bytes(&[0; 16])),
            ("extractable", Input::Bool(true)),
            ("usages", usages(&["sign"])),
        ];
        assert_eq!(code(call("import", signing)).as_deref(), Some("SyntaxError"));
        let unused =
            vec![("alg", text("AES-GCM")), ("format", text("raw")), ("keyData", bytes(&[0; 16])), ("extractable", Input::Bool(true)), ("usages", usages(&[]))];
        assert_eq!(code(call("import", unused)).as_deref(), Some("SyntaxError"));
    }

    #[test]
    fn ecdh_keys_agree_through_sealed_handles() {
        let generate = || {
            call(
                "generate",
                vec![("alg", text("ECDH")), ("curve", text("P-384")), ("extractable", Input::Bool(false)), ("usages", usages(&["deriveBits", "verify"]))],
            )
        };
        assert_eq!(code(generate()).as_deref(), Some("SyntaxError"));
        let generate = || {
            call("generate", vec![("alg", text("ECDH")), ("curve", text("P-384")), ("extractable", Input::Bool(false)), ("usages", usages(&["deriveBits"]))])
                .unwrap()
        };
        let (a, b) = (generate(), generate());
        assert!(matches!(field(field(&a, "publicKey"), "extractable"), Value::Bool(true)));
        assert!(matches!(field(field(&a, "publicKey"), "usages"), Value::Array(list) if list.is_empty()));
        assert!(matches!(field(field(&a, "privateKey"), "extractable"), Value::Bool(false)));
        let derive = |mine: &Value, theirs: &Value| {
            output(
                call(
                    "deriveBits",
                    vec![
                        ("alg", text("ECDH")),
                        ("curve", text("P-384")),
                        ("key", bound(field(mine, "privateKey"), "ECDH", "curve", "P-384")),
                        ("public", bound(field(theirs, "publicKey"), "ECDH", "curve", "P-384")),
                        ("length", Input::Number(100.0)),
                    ],
                )
                .unwrap(),
            )
        };
        let shared = derive(&a, &b);
        assert_eq!(shared, derive(&b, &a));
        assert_eq!(shared.len(), 13);
        assert_eq!(shared[12] & 0x0f, 0);
        let swapped = vec![
            ("alg", text("ECDH")),
            ("curve", text("P-384")),
            ("key", bound(field(&a, "privateKey"), "ECDH", "curve", "P-384")),
            ("public", bound(field(&b, "privateKey"), "ECDH", "curve", "P-384")),
        ];
        assert_eq!(code(call("deriveBits", swapped)).as_deref(), Some("InvalidAccessError"));
    }

    struct Gate(std::sync::Mutex<bool>, std::sync::Condvar);

    impl Gate {
        fn wait(&self) {
            let mut open = self.0.lock().unwrap();
            while !*open {
                open = self.1.wait(open).unwrap();
            }
        }

        fn open(&self) {
            *self.0.lock().unwrap() = true;
            self.1.notify_all();
        }
    }

    fn served_from_another_realm() -> bool {
        let (tx, rx) = std::sync::mpsc::channel();
        let realm = std::thread::spawn(move || {
            assert!(queued(0).unwrap().submit(Box::new(move || _ = tx.send(()))));
            rx.recv_timeout(std::time::Duration::from_secs(5)).is_ok()
        });
        realm.join().unwrap()
    }

    #[test]
    fn one_realms_long_jobs_leave_other_realms_crypto_running() {
        let gate = Arc::new(Gate(std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let held = gate.clone();
        let (filled, leave) = (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
        let busy = std::thread::spawn(move || {
            for _ in 0..WORKERS * 2 {
                let held = held.clone();
                assert!(queued(0).unwrap().submit(Box::new(move || held.wait())));
            }
            _ = filled.0.send(());
            _ = leave.1.recv();
        });
        filled.1.recv().unwrap();
        let served = served_from_another_realm();
        gate.open();
        _ = leave.0.send(());
        busy.join().unwrap();
        assert!(served, "another realm's crypto waited for the first realm's jobs");
    }

    #[test]
    fn exited_realms_leave_their_queued_crypto_behind_and_threads_stay_capped() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (running, most, ran) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (realms, each) = (12, 4);
        for _ in 0..realms {
            let (running, most, ran) = (running.clone(), most.clone(), ran.clone());
            std::thread::spawn(move || {
                for _ in 0..each {
                    let (running, most, ran) = (running.clone(), most.clone(), ran.clone());
                    assert!(queued(0).unwrap().submit(Box::new(move || {
                        most.fetch_max(running.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                        std::thread::sleep(std::time::Duration::from_millis(50));
                        running.fetch_sub(1, Ordering::SeqCst);
                        ran.fetch_add(1, Ordering::SeqCst);
                    })));
                }
            })
            .join()
            .unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(800));
        assert!(most.load(Ordering::SeqCst) <= threads(), "{} crypto jobs ran at once", most.load(Ordering::SeqCst));
        assert!(ran.load(Ordering::SeqCst) < realms * each, "every job of the exited realms still ran");
    }

    fn refused(result: Result<Arc<dyn Executor>, Failure>) -> Option<String> {
        result.err().and_then(|e| e.code)
    }

    fn in_realm<T: Send + 'static>(partition: &'static str, body: impl FnOnce() -> T + Send + 'static) -> T {
        std::thread::spawn(move || {
            adopt(Some(Arc::from(partition)), None);
            body()
        })
        .join()
        .unwrap()
    }

    #[test]
    fn a_realms_pending_crypto_is_capped_in_jobs_and_in_bytes() {
        in_realm("app-queue", || {
            let gate = Arc::new(Gate(std::sync::Mutex::new(false), std::sync::Condvar::new()));
            let (tx, rx) = std::sync::mpsc::channel();
            let block = |executor: Arc<dyn Executor>| {
                let (gate, tx) = (gate.clone(), tx.clone());
                assert!(executor.submit(Box::new(move || {
                    gate.wait();
                    _ = tx.send(());
                })));
            };
            block(queued(LANE_BYTES / 2).unwrap());
            block(queued(LANE_BYTES / 2).unwrap());
            assert_eq!(refused(queued(1)).as_deref(), Some("QuotaExceededError"), "a realm queued past its bytes");
            let mut admitted = 2;
            while admitted <= QUEUED_JOBS {
                let Ok(executor) = queued(0) else { break };
                block(executor);
                admitted += 1;
            }
            assert_eq!(admitted, QUEUED_JOBS, "a realm queued past its jobs");
            gate.open();
            for _ in 0..admitted {
                rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
            }
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while queued(LANE_BYTES).is_err() && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(queued(LANE_BYTES).is_ok(), "finished jobs did not give back their share");
        });
    }

    #[test]
    fn a_lone_job_past_the_budget_is_refused_and_an_apps_realms_share_one_byte_budget() {
        assert_eq!(
            in_realm("app-lone", || refused(queued(LANE_BYTES + 1))).as_deref(),
            Some("QuotaExceededError"),
            "a lone job bigger than the lane's budget on an empty lane"
        );
        let gate = Arc::new(Gate(std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let hold = std::sync::mpsc::channel::<()>();
        let realm = |held: Arc<Gate>, hold: std::sync::mpsc::Sender<()>, leave: std::sync::mpsc::Receiver<()>| {
            std::thread::spawn(move || {
                adopt(Some(Arc::from("app-shared")), None);
                let executor = queued(LANE_BYTES).expect("a realm's whole budget");
                assert!(executor.submit(Box::new(move || held.wait())));
                let next = refused(queued(1));
                _ = hold.send(());
                _ = leave.recv();
                next
            })
        };
        let (leave_first, leave_second) = (std::sync::mpsc::channel::<()>(), std::sync::mpsc::channel::<()>());
        let first = realm(gate.clone(), hold.0.clone(), leave_first.1);
        hold.1.recv().unwrap();
        let second = realm(gate.clone(), hold.0.clone(), leave_second.1);
        hold.1.recv().unwrap();
        assert_eq!(in_realm("app-shared", || refused(queued(1))).as_deref(), Some("QuotaExceededError"), "another realm of the app went past its budget");
        assert!(in_realm("app-other", || queued(LANE_BYTES).is_ok()), "one app's bytes held another app back");
        gate.open();
        _ = (leave_first.0.send(()), leave_second.0.send(()));
        assert_eq!(first.join().unwrap().as_deref(), Some("QuotaExceededError"));
        assert_eq!(second.join().unwrap().as_deref(), Some("QuotaExceededError"));
    }

    #[test]
    fn clearing_a_live_realms_crypto_drops_its_queue_and_stops_its_running_jobs() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        in_realm("app-clear", || {
            let (started, ended) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
            let stop = lane(offload::Lane::stop);
            for _ in 0..6 {
                let (started, ended, stop) = (started.clone(), ended.clone(), stop.clone());
                assert!(queued(0).unwrap().submit(Box::new(move || {
                    started.fetch_add(1, Ordering::SeqCst);
                    while !stop.stopped() {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    ended.fetch_add(1, Ordering::SeqCst);
                })));
            }
            let settled = |count: &AtomicUsize, wanted: usize| {
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while count.load(Ordering::SeqCst) < wanted && std::time::Instant::now() < deadline {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                count.load(Ordering::SeqCst) >= wanted
            };
            assert!(settled(&started, WORKERS));
            clear();
            assert!(settled(&ended, WORKERS), "the running jobs did not stop");
            std::thread::sleep(std::time::Duration::from_millis(100));
            assert_eq!(started.load(Ordering::SeqCst), WORKERS, "queued jobs of a cleared realm ran");
            let (tx, rx) = std::sync::mpsc::channel();
            assert!(queued(0).unwrap().submit(Box::new(move || _ = tx.send(()))));
            assert!(rx.recv_timeout(std::time::Duration::from_secs(5)).is_ok(), "the realm's crypto did not reopen");
        });
    }

    #[test]
    fn a_killed_realms_crypto_stops_before_the_realm_tears_down() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        std::thread::spawn(|| {
            let killed = Arc::new(AtomicBool::new(false));
            let seen = killed.clone();
            adopt(Some(Arc::from("app-killed")), Some(Arc::new(move || seen.load(Ordering::SeqCst))));
            let (started, ended) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
            let stop = lane(offload::Lane::stop);
            for _ in 0..WORKERS {
                let (started, ended, stop) = (started.clone(), ended.clone(), stop.clone());
                assert!(queued(0).unwrap().submit(Box::new(move || {
                    started.fetch_add(1, Ordering::SeqCst);
                    while !stop.stopped() {
                        std::thread::sleep(std::time::Duration::from_millis(1));
                    }
                    ended.fetch_add(1, Ordering::SeqCst);
                })));
            }
            let settled = |count: &AtomicUsize| {
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while count.load(Ordering::SeqCst) < WORKERS && std::time::Instant::now() < deadline {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                count.load(Ordering::SeqCst) == WORKERS
            };
            assert!(settled(&started));
            assert!(guarded(&stop, || Ok(Value::Undefined)).is_ok());
            killed.store(true, Ordering::SeqCst);
            assert!(settled(&ended), "the killed realm's running jobs went on");
            let refused = guarded(&stop, || panic!("a killed realm's queued job ran its work"));
            assert_eq!(refused.err().and_then(|e| e.code).as_deref(), Some("OperationError"));
            clear();
        })
        .join()
        .unwrap();
    }

    #[test]
    fn panicking_jobs_leave_their_realms_crypto_running() {
        let realm = std::thread::spawn(move || {
            let (tx, rx) = std::sync::mpsc::channel();
            for _ in 0..WORKERS * 2 {
                assert!(queued(0).unwrap().submit(Box::new(|| panic!("a crypto job panicked on purpose"))));
            }
            assert!(queued(0).unwrap().submit(Box::new(move || _ = tx.send(()))));
            rx.recv_timeout(std::time::Duration::from_secs(5)).is_ok()
        });
        assert!(realm.join().unwrap(), "the realm's jobs after the panics never ran");
        assert!(served_from_another_realm());
    }

    #[test]
    fn hmac_keys_stop_at_64_kib() {
        let generate = |bits: f64| {
            call(
                "generate",
                vec![
                    ("alg", text("HMAC")),
                    ("hash", text("SHA-256")),
                    ("length", Input::Number(bits)),
                    ("extractable", Input::Bool(true)),
                    ("usages", usages(&["sign"])),
                ],
            )
        };
        assert!(matches!(field(&generate(524_288.0).unwrap(), "length"), Value::Number(n) if *n == 524_288.0));
        assert_eq!(code(generate(524_289.0)).as_deref(), Some("OperationError"));
        assert_eq!(code(generate(f64::from(u32::MAX))).as_deref(), Some("OperationError"));
        let import = |format: &str, key_data: Vec<u8>| {
            call(
                "import",
                vec![
                    ("alg", text("HMAC")),
                    ("format", text(format)),
                    ("keyData", Input::Bytes(key_data)),
                    ("hash", text("SHA-256")),
                    ("extractable", Input::Bool(true)),
                    ("usages", usages(&["sign"])),
                ],
            )
        };
        assert!(import("raw", vec![7; 65536]).is_ok());
        assert_eq!(code(import("raw", vec![7; 65537])).as_deref(), Some("DataError"));
        let jwk = format!(r#"{{"kty":"oct","k":"{}"}}"#, jwk::encode(&[7; 65537]).as_str().unwrap());
        assert_eq!(code(import("jwk", jwk.into_bytes())).as_deref(), Some("DataError"));
    }

    #[test]
    fn a_keys_hash_and_curve_are_the_ones_it_was_made_with() {
        let mac = import_raw("HMAC", b"key", true, &["sign"]);
        let sign = |key: Input, hash: &str| call("sign", vec![("alg", text("HMAC")), ("hash", text(hash)), ("key", key), ("data", bytes(b"m"))]);
        for asked in ["SHA-1", "SHA-512"] {
            assert_eq!(output(sign(copy(&mac), asked).unwrap()), Hash::Sha256.mac(b"key", b"m"), "{asked}");
            assert_eq!(code(sign(with(copy(&mac), "hash", text(asked)), asked)).as_deref(), Some("DataError"), "{asked}");
        }
        let Value::Json(jwk) = call("export", vec![("key", copy(&mac)), ("format", text("jwk")), ("hash", text("SHA-1"))]).unwrap() else {
            panic!("not a jwk")
        };
        assert_eq!(jwk["alg"], "HS256");
        let rsa = "RSASSA-PKCS1-v1_5";
        let pair = call(
            "generate",
            vec![
                ("alg", text(rsa)),
                ("modulusLength", Input::Number(1024.0)),
                ("publicExponent", bytes(&[1, 0, 1])),
                ("hash", text("SHA-256")),
                ("extractable", Input::Bool(true)),
                ("usages", usages(&["sign", "verify"])),
            ],
        )
        .unwrap();
        let (signer, checker) = (bound(field(&pair, "privateKey"), rsa, "hash", "SHA-256"), bound(field(&pair, "publicKey"), rsa, "hash", "SHA-256"));
        let signature = output(call("sign", vec![("alg", text(rsa)), ("hash", text("SHA-1")), ("key", copy(&signer)), ("data", bytes(b"m"))]).unwrap());
        let verify = |hash: &str| {
            call("verify", vec![("alg", text(rsa)), ("hash", text(hash)), ("key", copy(&checker)), ("data", bytes(b"m")), ("signature", bytes(&signature))])
        };
        assert!(matches!(verify("SHA-256").unwrap(), Value::Bool(true)), "the SHA-1 request signed with SHA-1");
        assert!(matches!(verify("SHA-1").unwrap(), Value::Bool(true)));
        let relabelled = with(copy(&signer), "hash", text("SHA-1"));
        assert_eq!(
            code(call("sign", vec![("alg", text(rsa)), ("hash", text("SHA-1")), ("key", relabelled), ("data", bytes(b"m"))])).as_deref(),
            Some("DataError")
        );
        let pair = call(
            "generate",
            vec![("alg", text("ECDSA")), ("curve", text("P-256")), ("extractable", Input::Bool(true)), ("usages", usages(&["sign", "verify"]))],
        )
        .unwrap();
        let signer = bound(field(&pair, "privateKey"), "ECDSA", "curve", "P-256");
        let ecdsa = |key: Input, curve: &str| {
            call("sign", vec![("alg", text("ECDSA")), ("curve", text(curve)), ("hash", text("SHA-256")), ("key", key), ("data", bytes(b"m"))])
        };
        assert_eq!(output(ecdsa(copy(&signer), "P-384").unwrap()).len(), 64);
        assert_eq!(code(ecdsa(with(copy(&signer), "curve", text("P-384")), "P-384")).as_deref(), Some("DataError"));
        let Value::Json(jwk) = call("export", vec![("key", signer), ("format", text("jwk")), ("curve", text("P-521"))]).unwrap() else { panic!("not a jwk") };
        assert_eq!(jwk["crv"], "P-256");
    }

    fn sealer_in(partition: Option<&'static str>, realm: Option<crate::host::origin::Realm>) -> [Sealer; 2] {
        std::thread::spawn(move || {
            adopt(partition.map(Arc::from), None);
            if let Some(realm) = realm {
                crate::host::origin::adopt(realm.held());
            }
            [Sealer::of(&here()), Sealer::of(&here())]
        })
        .join()
        .unwrap()
    }

    fn opens(sealed_by: &Sealer, opened_by: &Sealer) -> bool {
        let import = object(vec![
            ("alg", text("AES-GCM")),
            ("format", text("raw")),
            ("keyData", bytes(&[4; 16])),
            ("extractable", Input::Bool(false)),
            ("usages", usages(&["encrypt"])),
        ]);
        let made = run("import", &Request(&import, sealed_by, &offload::Stop::never())).unwrap();
        let key = handle(&made, "AES-GCM");
        let encrypt = object(vec![("alg", text("AES-GCM")), ("key", key), ("data", bytes(b"x")), ("iv", bytes(&[0; 12])), ("tagLength", Input::Number(128.0))]);
        run("encrypt", &Request(&encrypt, opened_by, &offload::Stop::never())).is_ok()
    }

    #[test]
    fn keys_are_sealed_per_origin_and_per_realm_without_a_partition() {
        use crate::host::origin::Realm;
        let [a, again] = sealer_in(Some("app-a"), Some(Realm::at("https://a.example/x")));
        assert!(opens(&a, &again));
        let [same_origin, _] = sealer_in(Some("app-a"), Some(Realm::at("https://a.example/y")));
        assert!(opens(&a, &same_origin), "two realms of one origin of one app share their keys");
        let [other_origin, _] = sealer_in(Some("app-a"), Some(Realm::at("https://b.example/")));
        assert!(!opens(&a, &other_origin), "another origin in the same app opened the key");
        assert!(!opens(&other_origin, &a));
        let [frame, same_frame] = sealer_in(Some("app-a"), Some(Realm::at("https://a.example/x").frame(None)));
        assert!(opens(&frame, &same_frame), "a frame opens its own keys");
        let [other_frame, _] = sealer_in(Some("app-a"), Some(Realm::at("https://a.example/x").frame(None)));
        assert!(!opens(&frame, &other_frame), "two opaque frames shared a key");
        assert!(!opens(&a, &frame) && !opens(&frame, &a), "an opaque frame shared its parent's key");
        let [window, same_window] = sealer_in(None, Some(Realm::at("http://acde.local/")));
        let [other_window, _] = sealer_in(None, Some(Realm::at("http://acde.local/")));
        assert!(opens(&window, &same_window));
        assert!(!opens(&window, &other_window), "two windows without a partition shared a key");
        let [backend, _] = sealer_in(Some("backend:a"), None);
        let [restarted, _] = sealer_in(Some("backend:a"), None);
        assert!(opens(&backend, &restarted), "an app backend lost its keys between realms");
    }

    #[test]
    fn hmac_signs_and_verifies() {
        let key = import_raw("HMAC", b"key", false, &["sign", "verify"]);
        let base = || vec![("alg", text("HMAC")), ("hash", text("SHA-256")), ("key", copy(&key)), ("data", bytes(b"data"))];
        let tag = output(call("sign", base()).unwrap());
        assert_eq!(tag, Hash::Sha256.mac(b"key", b"data"));
        let mut fields = base();
        fields.push(("signature", bytes(&tag)));
        assert!(matches!(call("verify", fields).unwrap(), Value::Bool(true)));
    }

    #[test]
    fn tampered_metadata_does_not_open_the_key() {
        let key = import_raw("AES-GCM", &[9; 16], false, &["encrypt"]);
        let encrypt = |key: Input| {
            call("encrypt", vec![("alg", text("AES-GCM")), ("key", key), ("data", bytes(b"x")), ("iv", bytes(&[0; 12])), ("tagLength", Input::Number(128.0))])
        };
        assert!(encrypt(copy(&key)).is_ok());
        for tampered in [
            with(copy(&key), "extractable", Input::Bool(true)),
            with(copy(&key), "usages", usages(&["encrypt", "decrypt"])),
            with(copy(&key), "alg", text("AES-CBC")),
            with(copy(&key), "type", text("private")),
        ] {
            assert_eq!(code(encrypt(copy(&tampered))).as_deref(), Some("DataError"));
            assert_eq!(code(call("export", vec![("key", tampered), ("format", text("raw"))])).as_deref(), Some("DataError"));
        }
        let forged = with(copy(&key), "sealed", bytes(&[9; 16]));
        assert_eq!(code(encrypt(forged)).as_deref(), Some("DataError"));
    }

    #[test]
    fn rust_refuses_to_export_or_wrap_a_non_extractable_key() {
        let secret = [5u8; 32];
        let key = import_raw("HMAC", &secret, false, &["sign"]);
        let export = |format: &str| call("export", vec![("key", copy(&key)), ("format", text(format)), ("hash", text("SHA-256"))]);
        assert_eq!(code(export("raw")).as_deref(), Some("InvalidAccessError"));
        assert_eq!(code(export("jwk")).as_deref(), Some("InvalidAccessError"));
        let claimed = with(copy(&key), "extractable", Input::Bool(true));
        assert_eq!(code(call("export", vec![("key", claimed), ("format", text("raw"))])).as_deref(), Some("DataError"));
        let wrapping = import_raw("AES-KW", &[1; 16], false, &["wrapKey"]);
        let wrap = call(
            "wrap",
            vec![("alg", text("AES-KW")), ("key", wrapping), ("export", object(vec![("key", key), ("format", text("raw")), ("hash", text("SHA-256"))]))],
        );
        assert_eq!(code(wrap).as_deref(), Some("InvalidAccessError"));
        let pbkdf2 = import_raw("PBKDF2", b"password", false, &["deriveBits"]);
        assert_eq!(code(call("export", vec![("key", pbkdf2), ("format", text("raw"))])).as_deref(), Some("NotSupportedError"));
    }

    #[test]
    fn operations_need_the_usage_the_algorithm_and_the_key_type() {
        let key = import_raw("AES-GCM", &[3; 16], true, &["encrypt"]);
        let crypt = |op: &str, alg: &str, key: Input| {
            call(op, vec![("alg", text(alg)), ("key", key), ("data", bytes(&[0; 32])), ("iv", bytes(&[0; 16])), ("tagLength", Input::Number(128.0))])
        };
        assert!(crypt("encrypt", "AES-GCM", copy(&key)).is_ok());
        assert_eq!(code(crypt("decrypt", "AES-GCM", copy(&key))).as_deref(), Some("InvalidAccessError"));
        assert_eq!(code(crypt("encrypt", "AES-CBC", copy(&key))).as_deref(), Some("InvalidAccessError"));
        let mac = import_raw("HMAC", b"key", true, &["verify"]);
        assert_eq!(
            code(call("sign", vec![("alg", text("HMAC")), ("hash", text("SHA-256")), ("key", mac), ("data", bytes(b""))])).as_deref(),
            Some("InvalidAccessError")
        );
        let hkdf = import_raw("HKDF", b"k", false, &["deriveKey"]);
        let bits =
            vec![("alg", text("HKDF")), ("hash", text("SHA-256")), ("key", hkdf), ("salt", bytes(b"")), ("info", bytes(b"")), ("length", Input::Number(128.0))];
        assert_eq!(code(call("deriveBits", bits)).as_deref(), Some("InvalidAccessError"));
        let pair = call("generate", vec![("alg", text("Ed25519")), ("extractable", Input::Bool(true)), ("usages", usages(&["sign", "verify"]))]).unwrap();
        let signer = handle(field(&pair, "privateKey"), "Ed25519");
        let verifier = handle(field(&pair, "publicKey"), "Ed25519");
        let signed = vec![("alg", text("Ed25519")), ("key", copy(&signer)), ("data", bytes(b"m"))];
        let signature = output(call("sign", signed).unwrap());
        assert!(matches!(
            call("verify", vec![("alg", text("Ed25519")), ("key", verifier), ("data", bytes(b"m")), ("signature", bytes(&signature))]).unwrap(),
            Value::Bool(true)
        ));
        let wrong = vec![("alg", text("Ed25519")), ("key", signer), ("data", bytes(b"m")), ("signature", bytes(&signature))];
        assert_eq!(code(call("verify", wrong)).as_deref(), Some("InvalidAccessError"));
        let kw = import_raw("AES-KW", &[1; 16], true, &["wrapKey", "unwrapKey"]);
        assert_eq!(code(crypt("encrypt", "AES-KW", kw)).as_deref(), Some("NotSupportedError"));
    }

    #[test]
    fn derived_keys_come_back_sealed() {
        let base = import_raw("HKDF", b"input keying material", false, &["deriveKey", "deriveBits"]);
        let derive = |op: &str, extra: Vec<(&str, Input)>| {
            let mut fields = vec![
                ("alg", text("HKDF")),
                ("hash", text("SHA-256")),
                ("key", copy(&base)),
                ("salt", bytes(b"s")),
                ("info", bytes(b"i")),
                ("length", Input::Number(256.0)),
            ];
            fields.extend(extra);
            call(op, fields)
        };
        let material = output(derive("deriveBits", Vec::new()).unwrap());
        let target = |extractable: bool| {
            object(vec![
                ("alg", text("AES-GCM")),
                ("format", text("raw")),
                ("extractable", Input::Bool(extractable)),
                ("usages", usages(&["encrypt", "decrypt"])),
            ])
        };
        let derived = derive("deriveKey", vec![("import", target(false))]).unwrap();
        assert!(!holds(&derived, &material));
        assert!(matches!(field(&derived, "length"), Value::Number(n) if *n == 256.0));
        let derived = handle(&derived, "AES-GCM");
        assert_eq!(code(call("export", vec![("key", copy(&derived)), ("format", text("raw"))])).as_deref(), Some("InvalidAccessError"));
        let iv = bytes(&[0; 12]);
        let sealed = output(
            call(
                "encrypt",
                vec![("alg", text("AES-GCM")), ("key", derived), ("data", bytes(b"plain")), ("iv", copy(&iv)), ("tagLength", Input::Number(128.0))],
            )
            .unwrap(),
        );
        assert_eq!(sealed, aes::gcm_encrypt(&material, &[0; 12], b"", 128, b"plain").unwrap());
        let bits_only = import_raw("HKDF", b"input keying material", false, &["deriveBits"]);
        let refused = vec![
            ("alg", text("HKDF")),
            ("hash", text("SHA-256")),
            ("key", bits_only),
            ("salt", bytes(b"s")),
            ("info", bytes(b"i")),
            ("length", Input::Number(256.0)),
            ("import", target(true)),
        ];
        assert_eq!(code(call("deriveKey", refused)).as_deref(), Some("InvalidAccessError"));
    }

    #[test]
    fn unwrapped_keys_come_back_sealed_in_raw_and_jwk_formats() {
        let material = [0x42u8; 32];
        let wrapping = import_raw("AES-GCM", &[7; 16], false, &["wrapKey", "unwrapKey"]);
        let gcm = |key: Input, extra: Vec<(&'static str, Input)>| {
            let mut fields = vec![("alg", text("AES-GCM")), ("key", key), ("iv", bytes(&[0; 12])), ("tagLength", Input::Number(128.0))];
            fields.extend(extra);
            fields
        };
        let inner = import_raw("HMAC", &material, true, &["sign", "verify"]);
        let wrapped = |format: &str| {
            let target = object(vec![("key", copy(&inner)), ("format", text(format)), ("hash", text("SHA-256"))]);
            output(call("wrap", gcm(copy(&wrapping), vec![("export", target)])).unwrap())
        };
        let jwk_text = aes::gcm_decrypt(&[7; 16], &[0; 12], b"", 128, &wrapped("jwk")).unwrap();
        let json = String::from_utf8(jwk_text).unwrap();
        assert!(json.starts_with(r#"{"alg":"HS256","ext":true,"k":""#), "{json}");
        assert!(json.ends_with(r#"","key_ops":["sign","verify"],"kty":"oct"}"#), "{json}");
        let unwrap_with = |format: &str, usages_wanted: &[&str], extractable: bool| {
            let target = object(vec![
                ("alg", text("HMAC")),
                ("format", text(format)),
                ("hash", text("SHA-256")),
                ("extractable", Input::Bool(extractable)),
                ("usages", usages(usages_wanted)),
            ]);
            call("unwrap", gcm(copy(&wrapping), vec![("data", bytes(&wrapped(format))), ("import", target)]))
        };
        for format in ["raw", "jwk"] {
            let unwrapped = unwrap_with(format, &["sign"], false).unwrap();
            assert!(!holds(&unwrapped, &material), "{format}");
            assert!(!holds(&unwrapped, jwk::encode(&material).as_str().unwrap().as_bytes()), "{format}");
            let key = bound(&unwrapped, "HMAC", "hash", "SHA-256");
            let tag = output(call("sign", vec![("alg", text("HMAC")), ("hash", text("SHA-256")), ("key", copy(&key)), ("data", bytes(b"m"))]).unwrap());
            assert_eq!(tag, Hash::Sha256.mac(&material, b"m"));
            assert_eq!(code(call("export", vec![("key", key), ("format", text("raw"))])).as_deref(), Some("InvalidAccessError"));
        }
        assert_eq!(code(unwrap_with("jwk", &["encrypt"], false)).as_deref(), Some("SyntaxError"));
        let garbage = output(call("encrypt", gcm(import_raw("AES-GCM", &[7; 16], false, &["encrypt"]), vec![("data", bytes(b"{not json"))])).unwrap());
        let target = object(vec![
            ("alg", text("HMAC")),
            ("format", text("jwk")),
            ("hash", text("SHA-256")),
            ("extractable", Input::Bool(false)),
            ("usages", usages(&["encrypt"])),
        ]);
        let unparsed = call("unwrap", gcm(copy(&wrapping), vec![("data", bytes(&garbage)), ("import", target)]));
        assert_eq!(code(unparsed).as_deref(), Some("DataError"));
        assert!(unwrap_with("jwk", &["verify"], true).is_ok());
        let wrap_only = import_raw("AES-GCM", &[7; 16], false, &["wrapKey"]);
        let refused = call("unwrap", gcm(wrap_only, vec![("data", bytes(&wrapped("raw"))), ("import", object(vec![]))]));
        assert_eq!(code(refused).as_deref(), Some("InvalidAccessError"));
        let kw = import_raw("AES-KW", &[1; 16], false, &["wrapKey", "unwrapKey"]);
        let target = object(vec![("key", copy(&inner)), ("format", text("raw")), ("hash", text("SHA-256"))]);
        let wrapped_kw = output(call("wrap", vec![("alg", text("AES-KW")), ("key", copy(&kw)), ("export", target)]).unwrap());
        let import = object(vec![
            ("alg", text("HMAC")),
            ("format", text("raw")),
            ("hash", text("SHA-256")),
            ("extractable", Input::Bool(false)),
            ("usages", usages(&["sign"])),
        ]);
        let unwrapped = call("unwrap", vec![("alg", text("AES-KW")), ("key", kw), ("data", bytes(&wrapped_kw)), ("import", import)]).unwrap();
        assert!(!holds(&unwrapped, &material));
    }

    #[test]
    fn jwk_imports_check_the_members_in_rust() {
        let import = |jwk: &str, extractable: bool, wanted: &[&str]| {
            call(
                "import",
                vec![
                    ("alg", text("AES-GCM")),
                    ("format", text("jwk")),
                    ("keyData", bytes(jwk.as_bytes())),
                    ("extractable", Input::Bool(extractable)),
                    ("usages", usages(wanted)),
                ],
            )
        };
        let k = "AAAAAAAAAAAAAAAAAAAAAA";
        assert!(import(&format!(r#"{{"kty":"oct","k":"{k}","alg":"A128GCM"}}"#), true, &["encrypt"]).is_ok());
        assert_eq!(code(import(&format!(r#"{{"kty":"oct","k":"{k}","alg":"A256GCM"}}"#), true, &["encrypt"])).as_deref(), Some("DataError"));
        assert_eq!(code(import(&format!(r#"{{"kty":"oct","k":"{k}","ext":false}}"#), true, &["encrypt"])).as_deref(), Some("DataError"));
        assert_eq!(code(import(&format!(r#"{{"kty":"oct","k":"{k}","key_ops":["decrypt"]}}"#), true, &["encrypt"])).as_deref(), Some("DataError"));
        assert_eq!(code(import(&format!(r#"{{"kty":"oct","k":"{k}","use":"sig"}}"#), true, &["encrypt"])).as_deref(), Some("DataError"));
        assert_eq!(code(import(&format!(r#"{{"kty":"EC","k":"{k}"}}"#), true, &["encrypt"])).as_deref(), Some("DataError"));
        let pair = call(
            "generate",
            vec![("alg", text("ECDSA")), ("curve", text("P-256")), ("extractable", Input::Bool(true)), ("usages", usages(&["sign", "verify"]))],
        )
        .unwrap();
        let private = bound(field(&pair, "privateKey"), "ECDSA", "curve", "P-256");
        let Value::Json(exported) = call("export", vec![("key", private), ("format", text("jwk")), ("curve", text("P-256"))]).unwrap() else {
            panic!("not a jwk")
        };
        assert_eq!(exported["key_ops"], serde_json::json!(["sign"]));
        let again = |usages_wanted: &[&str]| {
            call(
                "import",
                vec![
                    ("alg", text("ECDSA")),
                    ("curve", text("P-256")),
                    ("format", text("jwk")),
                    ("keyData", bytes(exported.to_string().as_bytes())),
                    ("extractable", Input::Bool(true)),
                    ("usages", usages(usages_wanted)),
                ],
            )
        };
        assert!(matches!(field(&again(&["sign"]).unwrap(), "type"), Value::String(kind) if kind == "private"));
        assert_eq!(code(again(&["verify"])).as_deref(), Some("SyntaxError"));
    }
}
