use hmac::{Hmac, KeyInit, Mac};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hash {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

macro_rules! with_hash {
    ($hash:expr, $d:ident => $body:expr) => {
        with_hash!($hash, sha1, sha2, $d => $body)
    };
    ($hash:expr, $sha1:ident, $sha2:ident, $d:ident => $body:expr) => {
        match $hash {
            Hash::Sha1 => {
                type $d = $sha1::Sha1;
                $body
            }
            Hash::Sha256 => {
                type $d = $sha2::Sha256;
                $body
            }
            Hash::Sha384 => {
                type $d = $sha2::Sha384;
                $body
            }
            Hash::Sha512 => {
                type $d = $sha2::Sha512;
                $body
            }
        }
    };
}
pub(crate) use with_hash;

impl Hash {
    pub fn named(name: &str) -> Option<Hash> {
        match name {
            "SHA-1" => Some(Hash::Sha1),
            "SHA-256" => Some(Hash::Sha256),
            "SHA-384" => Some(Hash::Sha384),
            "SHA-512" => Some(Hash::Sha512),
            _ => None,
        }
    }

    pub fn size(self) -> usize {
        match self {
            Hash::Sha1 => 20,
            Hash::Sha256 => 32,
            Hash::Sha384 => 48,
            Hash::Sha512 => 64,
        }
    }

    pub fn digest(self, data: &[u8]) -> Vec<u8> {
        use sha2::Digest as _;
        with_hash!(self, D => D::digest(data).to_vec())
    }

    pub fn mac(self, key: &[u8], data: &[u8]) -> Vec<u8> {
        with_hash!(self, D => {
            let mut mac = <Hmac<D> as KeyInit>::new_from_slice(key).expect("HMAC takes a key of any length");
            mac.update(data);
            mac.finalize().into_bytes().to_vec()
        })
    }

    pub fn mac_matches(self, key: &[u8], data: &[u8], tag: &[u8]) -> bool {
        with_hash!(self, D => {
            let mut mac = <Hmac<D> as KeyInit>::new_from_slice(key).expect("HMAC takes a key of any length");
            mac.update(data);
            mac.verify_slice(tag).is_ok()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Hash;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn digests_match_the_fips_vectors() {
        let abc = b"abc";
        assert_eq!(hex(&Hash::Sha1.digest(abc)), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex(&Hash::Sha256.digest(abc)), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(hex(&Hash::Sha384.digest(abc)), "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7");
        assert_eq!(
            hex(&Hash::Sha512.digest(abc)),
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
        assert_eq!(hex(&Hash::Sha256.digest(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    }

    #[test]
    fn only_normalized_names_are_known() {
        assert_eq!(Hash::named("SHA-256"), Some(Hash::Sha256));
        assert_eq!(Hash::named("sha-256"), None);
        assert_eq!(Hash::named("MD5"), None);
    }

    #[test]
    fn hmac_matches_rfc_4231_case_2() {
        let mac = Hash::Sha256.mac(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(hex(&mac), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
        assert!(Hash::Sha256.mac_matches(b"Jefe", b"what do ya want for nothing?", &mac));
        assert!(!Hash::Sha256.mac_matches(b"Jefe", b"what do ya want for nothing?", &mac[..31]));
    }
}
