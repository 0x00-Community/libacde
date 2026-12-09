use der::asn1::ObjectIdentifier;

use super::asn1::{self, ED25519, Params, X25519};
use super::{Failure, data, operation};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Okp {
    Ed25519,
    X25519,
}

pub const SIZE: usize = 32;

impl Okp {
    pub fn named(name: &str) -> Option<Okp> {
        match name {
            "Ed25519" => Some(Okp::Ed25519),
            "X25519" => Some(Okp::X25519),
            _ => None,
        }
    }

    fn oid(self) -> ObjectIdentifier {
        match self {
            Okp::Ed25519 => ED25519,
            Okp::X25519 => X25519,
        }
    }

    pub fn public_of(self, private: &[u8; SIZE]) -> [u8; SIZE] {
        match self {
            Okp::Ed25519 => ed25519_dalek::SigningKey::from_bytes(private).verifying_key().to_bytes(),
            Okp::X25519 => x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from(*private)).to_bytes(),
        }
    }

    pub fn generate(self) -> [u8; SIZE] {
        let mut seed = [0u8; SIZE];
        rand::Rng::fill_bytes(&mut rand::rng(), &mut seed);
        seed
    }

    pub fn spki(self, public: &[u8]) -> Result<Vec<u8>, Failure> {
        asn1::write_spki(self.oid(), Params::Absent, public)
    }

    pub fn pkcs8(self, private: &[u8; SIZE]) -> Result<Vec<u8>, Failure> {
        asn1::write_pkcs8(self.oid(), Params::Absent, &asn1::write_octet_string(private)?)
    }

    pub fn raw_public(self, bytes: &[u8]) -> Result<[u8; SIZE], Failure> {
        <[u8; SIZE]>::try_from(bytes).map_err(|_| data("The public key must be 32 bytes"))
    }

    pub fn read_spki(self, der: &[u8]) -> Result<[u8; SIZE], Failure> {
        let spki = asn1::read_spki(der)?;
        if spki.oid != self.oid() {
            return Err(data("The key is for a different algorithm"));
        }
        if spki.params != Params::Absent {
            return Err(data("The algorithm identifier must not have parameters"));
        }
        self.raw_public(spki.key)
    }

    pub fn read_pkcs8(self, der: &[u8]) -> Result<[u8; SIZE], Failure> {
        let info = asn1::read_pkcs8(der)?;
        if info.oid != self.oid() {
            return Err(data("The key is for a different algorithm"));
        }
        if info.params != Params::Absent {
            return Err(data("The algorithm identifier must not have parameters"));
        }
        let private = <[u8; SIZE]>::try_from(asn1::octet_string(info.key)?).map_err(|_| data("The private key must be 32 bytes"))?;
        if let Some(public) = info.public
            && public != self.public_of(&private)
        {
            return Err(data("The public key does not belong to the private key"));
        }
        Ok(private)
    }

    pub fn sign(self, private: &[u8; SIZE], message: &[u8]) -> Result<Vec<u8>, Failure> {
        if self != Okp::Ed25519 {
            return Err(operation("Only Ed25519 keys sign"));
        }
        use ed25519_dalek::Signer as _;
        Ok(ed25519_dalek::SigningKey::from_bytes(private).sign(message).to_bytes().to_vec())
    }

    pub fn verify(self, public: &[u8; SIZE], message: &[u8], signature: &[u8]) -> bool {
        let Ok(key) = ed25519_dalek::VerifyingKey::from_bytes(public) else { return false };
        let Ok(signature) = ed25519_dalek::Signature::from_slice(signature) else { return false };
        self == Okp::Ed25519 && key.verify_strict(message, &signature).is_ok()
    }

    pub fn agree(self, private: &[u8; SIZE], public: &[u8; SIZE]) -> Result<Vec<u8>, Failure> {
        if self != Okp::X25519 {
            return Err(operation("Only X25519 keys agree on a secret"));
        }
        let shared = x25519_dalek::StaticSecret::from(*private).diffie_hellman(&x25519_dalek::PublicKey::from(*public));
        if !shared.was_contributory() {
            return Err(operation("The X25519 shared secret is all zero"));
        }
        Ok(shared.as_bytes().to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn ed25519_matches_rfc_8032_test_1() {
        let private: [u8; 32] = unhex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").try_into().unwrap();
        let public = Okp::Ed25519.public_of(&private);
        assert_eq!(public.to_vec(), unhex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"));
        let signature = Okp::Ed25519.sign(&private, b"").unwrap();
        let expected = "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b";
        assert_eq!(signature, unhex(expected));
        assert!(Okp::Ed25519.verify(&public, b"", &signature));
        assert!(!Okp::Ed25519.verify(&public, b"x", &signature));
        let pkcs8 = Okp::Ed25519.pkcs8(&private).unwrap();
        assert_eq!(Okp::Ed25519.read_pkcs8(&pkcs8).unwrap(), private);
        assert!(Okp::X25519.read_pkcs8(&pkcs8).is_err());
        assert_eq!(Okp::Ed25519.read_spki(&Okp::Ed25519.spki(&public).unwrap()).unwrap(), public);
    }

    #[test]
    fn x25519_matches_rfc_7748() {
        let alice: [u8; 32] = unhex("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a").try_into().unwrap();
        let bob: [u8; 32] = unhex("5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb").try_into().unwrap();
        let shared = Okp::X25519.agree(&alice, &Okp::X25519.public_of(&bob)).unwrap();
        assert_eq!(shared, unhex("4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742"));
        assert!(Okp::X25519.agree(&alice, &[0u8; 32]).is_err());
    }
}
