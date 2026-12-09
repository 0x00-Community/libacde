use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use super::ec::Curve;
use super::hash::Hash;
use super::{Failure, aes, data, invalid_access, malformed};
use crate::host::binding::{Input, Value};
use crate::host::origin::Origin;

const VERSION: u8 = 2;
const NONCE_SIZE: usize = 12;
const TAG_BITS: u32 = 128;
const SEAL_KEY_SIZE: usize = 32;
const AAD_LABEL: &[u8] = b"acde webcrypto sealed key v2";
const SCOPE_LABEL: &[u8] = b"acde webcrypto seal scope v2";
const SEAL_KEY_FILE: &str = "webcrypto-seal.key";

type SealKey = [u8; SEAL_KEY_SIZE];

pub struct Sealer {
    key: SealKey,
}

impl Sealer {
    pub fn of(scope: &Scope) -> Sealer {
        Sealer { key: scoped(seal_key(), scope) }
    }
}

#[derive(Clone, Debug)]
pub struct Scope {
    partition: Arc<str>,
    origin: Option<Origin>,
}

impl Scope {
    pub fn new(partition: Arc<str>, origin: Option<Origin>) -> Scope {
        Scope { partition, origin }
    }
}

fn process_nonce() -> &'static [u8; 16] {
    static NONCE: OnceLock<[u8; 16]> = OnceLock::new();
    NONCE.get_or_init(|| {
        let mut nonce = [0u8; 16];
        rand::Rng::fill_bytes(&mut rand::rng(), &mut nonce);
        nonce
    })
}

fn scoped(master: &SealKey, scope: &Scope) -> SealKey {
    let mut info = SCOPE_LABEL.to_vec();
    let mut counted = |bytes: &[u8]| {
        info.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
        info.extend_from_slice(bytes);
    };
    counted(scope.partition.as_bytes());
    match &scope.origin {
        None => counted(&[0]),
        Some(Origin::Tuple(origin)) => counted(&[&[1u8][..], origin.as_bytes()].concat()),
        Some(Origin::Opaque(id)) => counted(&[&[2u8][..], process_nonce(), &id.to_be_bytes()].concat()),
    }
    let mut key = [0u8; SEAL_KEY_SIZE];
    hkdf::Hkdf::<sha2::Sha256>::new(None, master).expand(&info, &mut key).expect("HKDF-SHA256 expands to 32 bytes");
    key
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyType {
    Secret,
    Public,
    Private,
}

impl KeyType {
    fn named(name: &str) -> Option<KeyType> {
        match name {
            "secret" => Some(KeyType::Secret),
            "public" => Some(KeyType::Public),
            "private" => Some(KeyType::Private),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            KeyType::Secret => "secret",
            KeyType::Public => "public",
            KeyType::Private => "private",
        }
    }

    fn tag(self) -> u8 {
        match self {
            KeyType::Secret => 0,
            KeyType::Public => 1,
            KeyType::Private => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Usage {
    Encrypt,
    Decrypt,
    Sign,
    Verify,
    DeriveKey,
    DeriveBits,
    WrapKey,
    UnwrapKey,
    EncapsulateKey,
    EncapsulateBits,
    DecapsulateKey,
    DecapsulateBits,
}

const USAGE_NAMES: [(Usage, &str); 12] = [
    (Usage::Encrypt, "encrypt"),
    (Usage::Decrypt, "decrypt"),
    (Usage::Sign, "sign"),
    (Usage::Verify, "verify"),
    (Usage::DeriveKey, "deriveKey"),
    (Usage::DeriveBits, "deriveBits"),
    (Usage::WrapKey, "wrapKey"),
    (Usage::UnwrapKey, "unwrapKey"),
    (Usage::EncapsulateKey, "encapsulateKey"),
    (Usage::EncapsulateBits, "encapsulateBits"),
    (Usage::DecapsulateKey, "decapsulateKey"),
    (Usage::DecapsulateBits, "decapsulateBits"),
];

impl Usage {
    fn named(name: &str) -> Option<Usage> {
        USAGE_NAMES.iter().find(|(_, known)| *known == name).map(|(usage, _)| *usage)
    }

    pub fn name(self) -> &'static str {
        USAGE_NAMES[self as usize].1
    }

    fn bit(self) -> u16 {
        1 << self as u16
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usages(u16);

impl Usages {
    pub const NONE: Usages = Usages(0);

    pub fn of(list: &[Usage]) -> Usages {
        Usages(list.iter().fold(0, |bits, usage| bits | usage.bit()))
    }

    pub fn read(input: Option<&Input>) -> Result<Usages, Failure> {
        let Some(Input::Array(items)) = input else { return Err(malformed("crypto: usages is not a list")) };
        items.iter().try_fold(Usages::NONE, |set, item| {
            let usage = item.as_str().and_then(Usage::named).ok_or_else(|| malformed("crypto: usages has an unknown usage"))?;
            Ok(Usages(set.0 | usage.bit()))
        })
    }

    pub fn has(self, usage: Usage) -> bool {
        self.0 & usage.bit() != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn within(self, allowed: Usages) -> bool {
        self.0 & !allowed.0 == 0
    }

    pub fn or(self, other: Usages) -> Usages {
        Usages(self.0 | other.0)
    }

    pub fn and(self, other: Usages) -> Usages {
        Usages(self.0 & other.0)
    }

    pub fn names(self) -> Vec<&'static str> {
        USAGE_NAMES.iter().filter(|(usage, _)| self.has(*usage)).map(|(_, name)| *name).collect()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Params {
    pub hash: Option<Hash>,
    pub curve: Option<Curve>,
}

impl Params {
    fn tags(self) -> [u8; 2] {
        let hash = match self.hash {
            None => 0,
            Some(Hash::Sha1) => 1,
            Some(Hash::Sha256) => 2,
            Some(Hash::Sha384) => 3,
            Some(Hash::Sha512) => 4,
        };
        let curve = match self.curve {
            None => 0,
            Some(Curve::P256) => 1,
            Some(Curve::P384) => 2,
            Some(Curve::P521) => 3,
        };
        [hash, curve]
    }

    fn read(input: &Input) -> Result<Params, Failure> {
        let named = |name: &str| match input.get(name) {
            None | Some(Input::Undefined) => Ok(None),
            Some(given) => given.as_str().map(Some).ok_or_else(|| malformed(format!("crypto: the key {name} is not a string"))),
        };
        let hash = named("hash")?.map(|name| Hash::named(name).ok_or_else(|| malformed("crypto: the key hash is not known"))).transpose()?;
        let curve = named("curve")?.map(|name| Curve::named(name).ok_or_else(|| malformed("crypto: the key curve is not known"))).transpose()?;
        Ok(Params { hash, curve })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Meta {
    pub kind: KeyType,
    pub extractable: bool,
    pub alg: String,
    pub usages: Usages,
    pub params: Params,
}

impl Meta {
    fn aad(&self, label: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(label.len() + 8 + self.alg.len());
        out.extend_from_slice(label);
        out.push(self.kind.tag());
        out.push(u8::from(self.extractable));
        out.extend_from_slice(&(self.alg.len() as u32).to_be_bytes());
        out.extend_from_slice(self.alg.as_bytes());
        out.extend_from_slice(&self.usages.0.to_be_bytes());
        out.extend_from_slice(&self.params.tags());
        out
    }

    fn read(input: &Input) -> Result<Meta, Failure> {
        let kind = input.get("type").and_then(Input::as_str).and_then(KeyType::named).ok_or_else(|| malformed("crypto: the key type is not valid"))?;
        let extractable = match input.get("extractable") {
            Some(Input::Bool(extractable)) => *extractable,
            _ => return Err(malformed("crypto: the key extractable flag is not a boolean")),
        };
        let alg = input.get("alg").and_then(Input::as_str).ok_or_else(|| malformed("crypto: the key algorithm is not a string"))?;
        Ok(Meta { kind, extractable, alg: alg.to_owned(), usages: Usages::read(input.get("usages"))?, params: Params::read(input)? })
    }
}

pub struct Key {
    pub meta: Meta,
    pub material: Vec<u8>,
}

impl Key {
    pub fn open(input: Option<&Input>, sealer: &Sealer) -> Result<Key, Failure> {
        let input = input.filter(|input| input.is_object()).ok_or_else(|| malformed("crypto: the key is not a sealed key"))?;
        let meta = Meta::read(input)?;
        let sealed = input.get("sealed").and_then(Input::bytes).ok_or_else(|| malformed("crypto: the sealed key is not a buffer"))?;
        let material = unseal(sealer, &meta, sealed)?;
        Ok(Key { meta, material })
    }

    pub fn require(&self, alg: &str, usage: Usage, kind: KeyType) -> Result<(), Failure> {
        if self.meta.alg != alg {
            return Err(invalid_access(format!("The key is not a {alg} key")));
        }
        if !self.meta.usages.has(usage) {
            return Err(invalid_access(format!("The key does not support the '{}' operation", usage.name())));
        }
        self.require_type(kind)
    }

    pub fn hash(&self) -> Result<Hash, Failure> {
        self.meta.params.hash.ok_or_else(|| data(format!("The {} key has no hash", self.meta.alg)))
    }

    pub fn curve(&self) -> Result<Curve, Failure> {
        self.meta.params.curve.ok_or_else(|| data(format!("The {} key has no curve", self.meta.alg)))
    }

    pub fn require_type(&self, kind: KeyType) -> Result<(), Failure> {
        if self.meta.kind != kind {
            return Err(invalid_access(format!("The key is not a {} key", kind.name())));
        }
        Ok(())
    }

    pub fn sealed(self, sealer: &Sealer, extra: Vec<(&'static str, Value)>) -> Result<Value, Failure> {
        let sealed = seal(sealer, &self.meta, &self.material)?;
        let usages = self.meta.usages.names().into_iter().map(Value::from).collect();
        let mut fields = vec![
            ("type", Value::from(self.meta.kind.name())),
            ("extractable", Value::Bool(self.meta.extractable)),
            ("usages", Value::Array(usages)),
            ("sealed", Value::from(sealed)),
        ];
        fields.extend(extra);
        Ok(Value::Object(fields))
    }
}

pub fn seal(sealer: &Sealer, meta: &Meta, material: &[u8]) -> Result<Vec<u8>, Failure> {
    let mut nonce = [0u8; NONCE_SIZE];
    rand::Rng::fill_bytes(&mut rand::rng(), &mut nonce);
    let body = aes::gcm_encrypt(&sealer.key, &nonce, &meta.aad(AAD_LABEL), TAG_BITS, material)?;
    let mut out = Vec::with_capacity(1 + NONCE_SIZE + body.len());
    out.push(VERSION);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&body);
    Ok(out)
}

fn unseal(sealer: &Sealer, meta: &Meta, sealed: &[u8]) -> Result<Vec<u8>, Failure> {
    let not_sealed_here = || data("The key was not sealed by this runtime or its metadata was changed");
    let Some((&VERSION, rest)) = sealed.split_first() else { return Err(not_sealed_here()) };
    if rest.len() < NONCE_SIZE + TAG_BITS as usize / 8 {
        return Err(not_sealed_here());
    }
    let (nonce, body) = rest.split_at(NONCE_SIZE);
    aes::gcm_decrypt(&sealer.key, nonce, &meta.aad(AAD_LABEL), TAG_BITS, body).map_err(|_| not_sealed_here())
}

fn seal_key() -> &'static SealKey {
    static KEY: OnceLock<SealKey> = OnceLock::new();
    KEY.get_or_init(process_seal_key)
}

fn process_seal_key() -> SealKey {
    if cfg!(test) {
        return random_seal_key();
    }
    let Some(path) = seal_key_file() else {
        log::warn!("crypto: no data folder for the key seal; stored CryptoKeys will not survive a restart");
        return random_seal_key();
    };
    load_or_create(&path).unwrap_or_else(|e| {
        log::warn!("crypto: cannot use the key seal at {} ({e}); stored CryptoKeys will not survive a restart", path.display());
        random_seal_key()
    })
}

fn seal_key_file() -> Option<PathBuf> {
    let absolute = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
    let data = absolute("XDG_DATA_HOME").or_else(|| Some(std::env::home_dir()?.join(".local").join("share")))?;
    Some(data.join("acde").join(SEAL_KEY_FILE))
}

fn random_seal_key() -> SealKey {
    let mut key = [0u8; SEAL_KEY_SIZE];
    rand::Rng::fill_bytes(&mut rand::rng(), &mut key);
    key
}

fn read_seal_key(path: &Path) -> std::io::Result<SealKey> {
    let mut file = std::fs::File::open(path)?;
    keep_private(&file)?;
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut file, &mut bytes)?;
    SealKey::try_from(bytes.as_slice()).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "the key seal file is not 32 bytes long"))
}

#[cfg(unix)]
fn keep_private(file: &std::fs::File) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = file.metadata()?.permissions().mode();
    if mode & 0o077 == 0 {
        return Ok(());
    }
    file.set_permissions(std::fs::Permissions::from_mode(mode & 0o700))
}

#[cfg(not(unix))]
fn keep_private(_: &std::fs::File) -> std::io::Result<()> {
    Ok(())
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn load_or_create(path: &Path) -> std::io::Result<SealKey> {
    match read_seal_key(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        read => return read,
    }
    let dir = path.parent().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "the key seal file has no folder"))?;
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)?;
    let key = random_seal_key();
    let mut unique = [0u8; 8];
    rand::Rng::fill_bytes(&mut rand::rng(), &mut unique);
    let temp = dir.join(format!(".{SEAL_KEY_FILE}.{}.{:016x}", std::process::id(), u64::from_ne_bytes(unique)));
    let linked = write_private(&temp, &key).and_then(|()| std::fs::hard_link(&temp, path));
    _ = std::fs::remove_file(&temp);
    match linked {
        Ok(()) => Ok(key),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => read_seal_key(path),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::testing::TempDir;

    fn meta() -> Meta {
        Meta {
            kind: KeyType::Secret,
            extractable: false,
            alg: "AES-GCM".into(),
            usages: Usages::of(&[Usage::Encrypt, Usage::Decrypt]),
            params: Params::default(),
        }
    }

    fn sealer(partition: &str, origin: Option<Origin>) -> Sealer {
        Sealer::of(&Scope::new(Arc::from(partition), origin))
    }

    fn app(name: &str) -> Sealer {
        sealer(name, Some(Origin::home()))
    }

    #[test]
    fn sealed_material_opens_only_with_the_same_metadata() {
        let sealer = app("app-a");
        let material = [7u8; 16];
        let sealed = seal(&sealer, &meta(), &material).unwrap();
        assert_eq!(sealed[0], VERSION);
        assert!(!sealed.windows(material.len()).any(|w| w == material));
        assert_eq!(unseal(&sealer, &meta(), &sealed).unwrap(), material);
        let tampered = [
            Meta { extractable: true, ..meta() },
            Meta { kind: KeyType::Private, ..meta() },
            Meta { alg: "AES-CBC".into(), ..meta() },
            Meta { usages: Usages::of(&[Usage::Encrypt]), ..meta() },
            Meta { usages: Usages::of(&[Usage::Encrypt, Usage::Decrypt, Usage::WrapKey]), ..meta() },
            Meta { params: Params { hash: Some(Hash::Sha256), curve: None }, ..meta() },
            Meta { params: Params { hash: None, curve: Some(Curve::P256) }, ..meta() },
        ];
        for changed in tampered {
            assert_eq!(unseal(&sealer, &changed, &sealed).err().unwrap().code.as_deref(), Some("DataError"), "{changed:?}");
        }
        let mut flipped = sealed.clone();
        *flipped.last_mut().unwrap() ^= 1;
        assert!(unseal(&sealer, &meta(), &flipped).is_err());
        assert!(unseal(&sealer, &meta(), &material).is_err());
        assert!(unseal(&sealer, &meta(), &[]).is_err());
    }

    #[test]
    fn a_key_sealed_for_one_app_opens_in_no_other() {
        let material = [7u8; 16];
        let sealed = seal(&app("app-a"), &meta(), &material).unwrap();
        assert_eq!(unseal(&app("app-a"), &meta(), &sealed).unwrap(), material);
        for other in ["app-b", "app-a ", ""] {
            assert!(unseal(&app(other), &meta(), &sealed).is_err(), "{other:?} opened app-a's key");
        }
    }

    #[test]
    fn a_partition_and_an_origin_cannot_be_shifted_into_each_other() {
        let material = [7u8; 16];
        let sealed = seal(&sealer("app-a", Some(Origin::Tuple("https://b.example".into()))), &meta(), &material).unwrap();
        for (partition, origin) in [("app-ah", Some(Origin::Tuple("ttps://b.example".into()))), ("app-a", None), ("app-a", Some(Origin::Opaque(1)))] {
            assert!(unseal(&sealer(partition, origin.clone()), &meta(), &sealed).is_err(), "{partition} {origin:?}");
        }
        let opaque = seal(&sealer("app-a", Some(Origin::Opaque(1))), &meta(), &material).unwrap();
        assert_eq!(unseal(&sealer("app-a", Some(Origin::Opaque(1))), &meta(), &opaque).unwrap(), material);
        assert!(unseal(&sealer("app-a", Some(Origin::Opaque(2))), &meta(), &opaque).is_err());
    }

    #[test]
    fn a_key_sealed_with_the_unscoped_master_key_opens_nowhere() {
        let material = [7u8; 16];
        let mut nonce = [0u8; NONCE_SIZE];
        rand::Rng::fill_bytes(&mut rand::rng(), &mut nonce);
        let body = aes::gcm_encrypt(seal_key(), &nonce, &meta().aad(b"acde webcrypto sealed key v1"), TAG_BITS, &material).unwrap();
        let old = [&[1u8][..], &nonce, &body].concat();
        for scope in ["app-a", "app-b", ""] {
            assert!(unseal(&app(scope), &meta(), &old).is_err(), "{scope:?}");
        }
        let mut scoped = seal(&app("app-a"), &meta(), &material).unwrap();
        scoped[0] = 1;
        for scope in ["app-a", "app-b", ""] {
            assert!(unseal(&app(scope), &meta(), &scoped).is_err(), "{scope:?}");
        }
    }

    #[test]
    fn the_seal_key_file_is_created_once_private_and_then_reused() {
        let dir = TempDir::new("crypto-seal");
        let path = dir.0.join("nested").join(SEAL_KEY_FILE);
        let first = load_or_create(&path).unwrap();
        assert_eq!(load_or_create(&path).unwrap(), first);
        assert_eq!(std::fs::read(&path).unwrap(), first);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert_eq!(std::fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        std::fs::write(&path, b"short").unwrap();
        assert!(load_or_create(&path).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn an_existing_seal_key_file_is_made_private_when_it_is_read() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("crypto-seal-mode");
        let path = dir.0.join(SEAL_KEY_FILE);
        std::fs::write(&path, [3u8; SEAL_KEY_SIZE]).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(load_or_create(&path).unwrap(), [3u8; SEAL_KEY_SIZE]);
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn racing_creators_agree_on_one_seal_key() {
        let dir = TempDir::new("crypto-seal-race");
        let path = dir.0.join(SEAL_KEY_FILE);
        let keys: Vec<SealKey> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..8).map(|_| scope.spawn(|| load_or_create(&path).unwrap())).collect();
            workers.into_iter().map(|worker| worker.join().unwrap()).collect()
        });
        assert!(keys.iter().all(|key| *key == keys[0]));
    }
}
