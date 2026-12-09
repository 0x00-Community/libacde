use rand_core_prev::OsRng;
use rsa::pkcs1::der::Decode;
use rsa::pkcs1::{RsaPrivateKey as RsaPrivateKeyDer, RsaPublicKey as RsaPublicKeyDer, Version};
use rsa::pkcs8::{EncodePrivateKey, EncodePublicKey};
use rsa::traits::{PrivateKeyParts, PublicKeyParts};
use rsa::{BigUint, Oaep, Pkcs1v15Sign, Pss, RsaPrivateKey as PrivateKey, RsaPublicKey as PublicKey};

use super::asn1::{self, RSA_ENCRYPTION};
use super::hash::{Hash, with_hash};
use super::{Failure, data, operation};

const SMALLEST: usize = 256;
const LARGEST: usize = 16384;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    Pkcs1,
    Pss(usize),
}

pub struct Components {
    pub n: Vec<u8>,
    pub e: Vec<u8>,
    pub private: Option<[Vec<u8>; 6]>,
}

fn trimmed(bytes: &[u8]) -> &[u8] {
    let start = bytes.iter().position(|b| *b != 0).unwrap_or(bytes.len());
    &bytes[start..]
}

fn uint(bytes: &[u8]) -> Result<BigUint, Failure> {
    let bytes = trimmed(bytes);
    if bytes.is_empty() {
        return Err(data("An RSA key component is zero"));
    }
    Ok(BigUint::from_bytes_be(bytes))
}

fn modulus(n: &[u8]) -> Result<BigUint, Failure> {
    let modulus = uint(n)?;
    if !(SMALLEST..=LARGEST).contains(&(modulus.bits() as usize)) {
        return Err(data("The RSA modulus has an unsupported size"));
    }
    Ok(modulus)
}

fn public_key(n: &[u8], e: &[u8]) -> Result<PublicKey, Failure> {
    PublicKey::new_with_max_size(modulus(n)?, uint(e)?, LARGEST).map_err(|_| data("The RSA public key is not valid"))
}

fn private_key(n: &[u8], e: &[u8], d: &[u8], p: &[u8], q: &[u8]) -> Result<PrivateKey, Failure> {
    PrivateKey::from_components(modulus(n)?, uint(e)?, uint(d)?, vec![uint(p)?, uint(q)?]).map_err(|_| data("The RSA private key is not valid"))
}

fn crt_matches(key: &PrivateKey, dp: &[u8], dq: &[u8], qi: &[u8]) -> bool {
    let bytes = |value: Option<&BigUint>| value.map(BigUint::to_bytes_be);
    bytes(key.dp()).as_deref() == Some(trimmed(dp))
        && bytes(key.dq()).as_deref() == Some(trimmed(dq))
        && bytes(key.crt_coefficient().as_ref()).as_deref() == Some(trimmed(qi))
}

pub fn generate(bits: u32, exponent: &[u8]) -> Result<(Vec<u8>, Vec<u8>), Failure> {
    let exponent = trimmed(exponent);
    if exponent.is_empty() || exponent.len() > 8 {
        return Err(operation("The RSA public exponent is not supported"));
    }
    let bits = bits as usize;
    if !(1024..=LARGEST).contains(&bits) || bits % 8 != 0 {
        return Err(operation("The RSA modulus length is not supported"));
    }
    let exponent = BigUint::from_bytes_be(exponent);
    let key = PrivateKey::new_with_exp(&mut OsRng, bits, &exponent).map_err(|_| operation("The RSA key could not be generated"))?;
    Ok((spki(&key.to_public_key())?, pkcs8(&key)?))
}

pub fn spki(key: &PublicKey) -> Result<Vec<u8>, Failure> {
    key.to_public_key_der().map(|der| der.as_bytes().to_vec()).map_err(|_| operation("The RSA public key could not be encoded"))
}

pub fn pkcs8(key: &PrivateKey) -> Result<Vec<u8>, Failure> {
    key.to_pkcs8_der().map(|der| der.as_bytes().to_vec()).map_err(|_| operation("The RSA private key could not be encoded"))
}

pub fn from_spki(der: &[u8]) -> Result<PublicKey, Failure> {
    let spki = asn1::read_spki(der)?;
    if spki.oid != RSA_ENCRYPTION {
        return Err(data("The key is not an rsaEncryption key"));
    }
    let key = RsaPublicKeyDer::from_der(spki.key).map_err(|_| data("The key is not a DER RSAPublicKey"))?;
    public_key(key.modulus.as_bytes(), key.public_exponent.as_bytes())
}

pub fn from_pkcs8(der: &[u8]) -> Result<PrivateKey, Failure> {
    let info = asn1::read_pkcs8(der)?;
    if info.oid != RSA_ENCRYPTION {
        return Err(data("The key is not an rsaEncryption key"));
    }
    let key = RsaPrivateKeyDer::from_der(info.key).map_err(|_| data("The key is not a DER RSAPrivateKey"))?;
    if key.version() != Version::TwoPrime {
        return Err(data("Multi-prime RSA keys are not supported"));
    }
    let private =
        private_key(key.modulus.as_bytes(), key.public_exponent.as_bytes(), key.private_exponent.as_bytes(), key.prime1.as_bytes(), key.prime2.as_bytes())?;
    if !crt_matches(&private, key.exponent1.as_bytes(), key.exponent2.as_bytes(), key.coefficient.as_bytes()) {
        return Err(data("The RSA CRT values do not match the key"));
    }
    Ok(private)
}

pub fn from_public_components(n: &[u8], e: &[u8]) -> Result<PublicKey, Failure> {
    public_key(n, e)
}

pub fn from_private_components(n: &[u8], e: &[u8], private: [&[u8]; 6]) -> Result<PrivateKey, Failure> {
    let [d, p, q, dp, dq, qi] = private;
    let key = private_key(n, e, d, p, q)?;
    if !crt_matches(&key, dp, dq, qi) {
        return Err(data("The RSA CRT values do not match the key"));
    }
    Ok(key)
}

pub fn public_components(key: &PublicKey) -> Components {
    Components { n: key.n().to_bytes_be(), e: key.e().to_bytes_be(), private: None }
}

pub fn private_components(key: &PrivateKey) -> Result<Components, Failure> {
    let missing = || operation("The RSA private key has no CRT values");
    let [p, q] = key.primes() else {
        return Err(operation("Multi-prime RSA keys are not supported"));
    };
    let private = [
        key.d().to_bytes_be(),
        p.to_bytes_be(),
        q.to_bytes_be(),
        key.dp().ok_or_else(missing)?.to_bytes_be(),
        key.dq().ok_or_else(missing)?.to_bytes_be(),
        key.crt_coefficient().ok_or_else(missing)?.to_bytes_be(),
    ];
    Ok(Components { n: key.n().to_bytes_be(), e: key.e().to_bytes_be(), private: Some(private) })
}

pub fn modulus_length(key: &PublicKey) -> u32 {
    key.n().bits() as u32
}

fn prehashed(hash: Hash, message: &[u8]) -> Vec<u8> {
    use sha2_prev::Digest as _;
    with_hash!(hash, sha1_prev, sha2_prev, D => D::digest(message).to_vec())
}

pub fn sign(key: &PrivateKey, scheme: Scheme, hash: Hash, message: &[u8]) -> Result<Vec<u8>, Failure> {
    let hashed = prehashed(hash, message);
    let failed = |_| operation("The RSA signature could not be computed");
    with_hash!(hash, sha1_prev, sha2_prev, D => match scheme {
        Scheme::Pkcs1 => key.sign_with_rng(&mut OsRng, Pkcs1v15Sign::new::<D>(), &hashed).map_err(failed),
        Scheme::Pss(salt) => key.sign_with_rng(&mut OsRng, Pss::new_with_salt::<D>(salt), &hashed).map_err(failed),
    })
}

pub fn verify(key: &PublicKey, scheme: Scheme, hash: Hash, message: &[u8], signature: &[u8]) -> bool {
    let hashed = prehashed(hash, message);
    with_hash!(hash, sha1_prev, sha2_prev, D => match scheme {
        Scheme::Pkcs1 => key.verify(Pkcs1v15Sign::new::<D>(), &hashed, signature).is_ok(),
        Scheme::Pss(salt) => key.verify(Pss::new_with_salt::<D>(salt), &hashed, signature).is_ok(),
    })
}

fn oaep(hash: Hash, label: &[u8]) -> Result<Oaep, Failure> {
    let label = std::str::from_utf8(label).map_err(|_| operation("RSA-OAEP labels that are not UTF-8 text are not supported"))?;
    Ok(with_hash!(hash, sha1_prev, sha2_prev, D => Oaep::new_with_label::<D, _>(label)))
}

pub fn encrypt(key: &PublicKey, hash: Hash, label: &[u8], message: &[u8]) -> Result<Vec<u8>, Failure> {
    key.encrypt(&mut OsRng, oaep(hash, label)?, message).map_err(|_| operation("The data is too long for RSA-OAEP with this key"))
}

pub fn decrypt(key: &PrivateKey, hash: Hash, label: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, Failure> {
    key.decrypt_blinded(&mut OsRng, oaep(hash, label)?, ciphertext).map_err(|_| operation("The RSA-OAEP ciphertext could not be decrypted"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> PrivateKey {
        from_pkcs8(&generate(1024, &[1, 0, 1]).unwrap().1).unwrap()
    }

    #[test]
    fn generated_keys_round_trip_through_every_format() {
        let (public_der, private_der) = generate(1024, &[1, 0, 1]).unwrap();
        let private = from_pkcs8(&private_der).unwrap();
        let public = from_spki(&public_der).unwrap();
        assert_eq!(pkcs8(&private).unwrap(), private_der);
        assert_eq!(spki(&public).unwrap(), public_der);
        assert_eq!(modulus_length(&public), 1024);
        assert_eq!(public_components(&public).e, vec![1, 0, 1]);
        let parts = private_components(&private).unwrap();
        let [d, p, q, dp, dq, qi] = parts.private.as_ref().unwrap();
        let rebuilt = from_private_components(&parts.n, &parts.e, [d, p, q, dp, dq, qi]).unwrap();
        assert_eq!(pkcs8(&rebuilt).unwrap(), private_der);
        let mut wrong = qi.clone();
        wrong[0] ^= 1;
        assert!(from_private_components(&parts.n, &parts.e, [d, p, q, dp, dq, &wrong]).is_err());
    }

    #[test]
    fn signatures_and_oaep_work_for_each_scheme() {
        let private = key();
        let public = private.to_public_key();
        for scheme in [Scheme::Pkcs1, Scheme::Pss(32), Scheme::Pss(0)] {
            let signature = sign(&private, scheme, Hash::Sha256, b"message").unwrap();
            assert!(verify(&public, scheme, Hash::Sha256, b"message", &signature));
            assert!(!verify(&public, scheme, Hash::Sha256, b"massage", &signature));
            assert!(!verify(&public, scheme, Hash::Sha1, b"message", &signature));
        }
        let ciphertext = encrypt(&public, Hash::Sha1, b"label", b"secret").unwrap();
        assert_eq!(decrypt(&private, Hash::Sha1, b"label", &ciphertext).unwrap(), b"secret");
        assert!(decrypt(&private, Hash::Sha1, b"other", &ciphertext).is_err());
        assert!(encrypt(&public, Hash::Sha1, &[0xff], b"secret").is_err());
        assert!(encrypt(&public, Hash::Sha512, b"", &[0; 128]).is_err());
    }

    #[test]
    fn foreign_keys_are_rejected() {
        let ec = asn1::write_spki(asn1::EC_PUBLIC_KEY, asn1::Params::Oid(asn1::SECP256R1), &[4; 65]).unwrap();
        assert!(from_spki(&ec).is_err());
        assert!(generate(1024, &[]).is_err());
        assert!(generate(1000, &[1, 0, 1]).is_err());
    }
}
