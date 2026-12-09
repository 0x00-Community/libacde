use der::Decode;
use rsa::pkcs1::{RsaPrivateKeyRef, RsaPublicKeyRef, Version};
use rsa::pkcs8::{EncodePrivateKey, EncodePublicKey};
use rsa::traits::{PrivateKeyParts, PublicKeyParts};
use rsa::{BoxedUint, Oaep, Pkcs1v15Sign, PrivateKey, Pss, PublicKey};

use super::asn1::{self, RSA_ENCRYPTION};
use super::hash::{Hash, with_hash};
use super::{Failure, data, operation};

const SMALLEST: usize = 256;
const LARGEST: usize = 16384;
const GENERATED: std::ops::RangeInclusive<usize> = 1024..=8192;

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

fn uint(bytes: &[u8], bits: u32) -> Result<BoxedUint, Failure> {
    let bytes = trimmed(bytes);
    if bytes.is_empty() {
        return Err(data("An RSA key component is zero"));
    }
    BoxedUint::from_be_slice(bytes, bits).map_err(|_| data("An RSA key component is larger than the modulus"))
}

fn width(n: &[u8]) -> Result<u32, Failure> {
    let n = trimmed(n);
    if n.is_empty() {
        return Err(data("The RSA modulus is zero"));
    }
    u32::try_from(n.len() * 8).map_err(|_| data("The RSA modulus is too large"))
}

fn public_key(n: &[u8], e: &[u8]) -> Result<PublicKey, Failure> {
    let bits = width(n)?;
    let n = uint(n, bits)?;
    let e = uint(e, width(e)?)?;
    PublicKey::new_with_size_limits(n, e, SMALLEST..=LARGEST).map_err(|_| data("The RSA public key is not valid"))
}

fn private_key(n: &[u8], e: &[u8], d: &[u8], p: &[u8], q: &[u8]) -> Result<PrivateKey, Failure> {
    let bits = width(n)?;
    let modulus = uint(n, bits)?;
    if (modulus.bit_width_vartime() as usize) < SMALLEST || (modulus.bit_width_vartime() as usize) > LARGEST {
        return Err(data("The RSA modulus has an unsupported size"));
    }
    let exponent = uint(e, width(e)?)?;
    let primes = vec![uint(p, bits)?, uint(q, bits)?];
    PrivateKey::from_components(modulus, exponent, uint(d, bits)?, primes).map_err(|_| data("The RSA private key is not valid"))
}

fn crt_matches(key: &PrivateKey, dp: &[u8], dq: &[u8], qi: &[u8]) -> bool {
    let expected = |value: Option<&BoxedUint>| value.map(|v| v.to_be_bytes_trimmed_vartime());
    let coefficient = key.crt_coefficient().map(|v| v.to_be_bytes_trimmed_vartime());
    expected(key.dp()).as_deref() == Some(trimmed(dp)) && expected(key.dq()).as_deref() == Some(trimmed(dq)) && coefficient.as_deref() == Some(trimmed(qi))
}

pub fn generate(bits: u32, exponent: &[u8]) -> Result<(Vec<u8>, Vec<u8>), Failure> {
    let exponent = match trimmed(exponent) {
        [3] => 3u64,
        [1, 0, 1] => 65537,
        _ => return Err(operation("The RSA public exponent must be 3 or 65537")),
    };
    let bits = bits as usize;
    if !GENERATED.contains(&bits) || !bits.is_multiple_of(8) {
        return Err(operation("The RSA modulus length must be a multiple of 8 bits from 1024 to 8192"));
    }
    let exponent = BoxedUint::from(exponent);
    let key = PrivateKey::new_with_exp(&mut rand::rng(), bits, exponent).map_err(|_| operation("The RSA key could not be generated"))?;
    Ok((spki(key.as_public_key())?, pkcs8(&key)?))
}

pub fn spki(key: &PublicKey) -> Result<Vec<u8>, Failure> {
    key.to_public_key_der().map(|der| der.into_vec()).map_err(|_| operation("The RSA public key could not be encoded"))
}

pub fn pkcs8(key: &PrivateKey) -> Result<Vec<u8>, Failure> {
    key.to_pkcs8_der().map(|der| der.as_bytes().to_vec()).map_err(|_| operation("The RSA private key could not be encoded"))
}

pub fn from_spki(der: &[u8]) -> Result<PublicKey, Failure> {
    let spki = asn1::read_spki(der)?;
    if spki.oid != RSA_ENCRYPTION {
        return Err(data("The key is not an rsaEncryption key"));
    }
    let key = RsaPublicKeyRef::from_der(spki.key).map_err(|_| data("The key is not a DER RSAPublicKey"))?;
    public_key(key.modulus.as_bytes(), key.public_exponent.as_bytes())
}

pub fn from_pkcs8(der: &[u8]) -> Result<PrivateKey, Failure> {
    let info = asn1::read_pkcs8(der)?;
    if info.oid != RSA_ENCRYPTION {
        return Err(data("The key is not an rsaEncryption key"));
    }
    let key = RsaPrivateKeyRef::from_der(info.key).map_err(|_| data("The key is not a DER RSAPrivateKey"))?;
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
    Components { n: key.n_bytes().into_vec(), e: key.e_bytes().into_vec(), private: None }
}

pub fn private_components(key: &PrivateKey) -> Result<Components, Failure> {
    let missing = || operation("The RSA private key has no CRT values");
    let [p, q] = key.primes() else {
        return Err(operation("Multi-prime RSA keys are not supported"));
    };
    let bytes = |v: &BoxedUint| v.to_be_bytes_trimmed_vartime().into_vec();
    let private = [
        bytes(key.d()),
        bytes(p.as_ref()),
        bytes(q.as_ref()),
        bytes(key.dp().ok_or_else(missing)?),
        bytes(key.dq().ok_or_else(missing)?),
        bytes(&key.crt_coefficient().ok_or_else(missing)?),
    ];
    Ok(Components { n: key.n_bytes().into_vec(), e: key.e_bytes().into_vec(), private: Some(private) })
}

pub fn modulus_length(key: &PublicKey) -> u32 {
    key.n().as_ref().bit_width_vartime()
}

fn salt_fits(scheme: Scheme, hash: Hash, modulus_bits: u32) -> bool {
    let Scheme::Pss(salt) = scheme else { return true };
    let room = (modulus_bits as usize).saturating_sub(1).div_ceil(8);
    salt.checked_add(hash.size() + 2).is_some_and(|needed| needed <= room)
}

pub fn sign(key: &PrivateKey, scheme: Scheme, hash: Hash, message: &[u8]) -> Result<Vec<u8>, Failure> {
    if !salt_fits(scheme, hash, key.n().as_ref().bit_width_vartime()) {
        return Err(operation("The RSA-PSS salt length is too long for this key and hash"));
    }
    let hashed = hash.digest(message);
    let failed = |_| operation("The RSA signature could not be computed");
    with_hash!(hash, D => match scheme {
        Scheme::Pkcs1 => key.sign_with_rng(&mut rand::rng(), Pkcs1v15Sign::new::<D>(), &hashed).map_err(failed),
        Scheme::Pss(salt) => key.sign_with_rng(&mut rand::rng(), Pss::<D>::new_with_salt(salt), &hashed).map_err(failed),
    })
}

pub fn verify(key: &PublicKey, scheme: Scheme, hash: Hash, message: &[u8], signature: &[u8]) -> bool {
    if !salt_fits(scheme, hash, modulus_length(key)) {
        return false;
    }
    let hashed = hash.digest(message);
    with_hash!(hash, D => match scheme {
        Scheme::Pkcs1 => key.verify(Pkcs1v15Sign::new::<D>(), &hashed, signature).is_ok(),
        Scheme::Pss(salt) => key.verify(Pss::<D>::new_with_salt(salt), &hashed, signature).is_ok(),
    })
}

pub fn encrypt(key: &PublicKey, hash: Hash, label: &[u8], message: &[u8]) -> Result<Vec<u8>, Failure> {
    with_hash!(hash, D => key.encrypt(&mut rand::rng(), Oaep::<D>::new_with_label(label.to_vec()), message))
        .map_err(|_| operation("The data is too long for RSA-OAEP with this key"))
}

pub fn decrypt(key: &PrivateKey, hash: Hash, label: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, Failure> {
    with_hash!(hash, D => key.decrypt_blinded(&mut rand::rng(), Oaep::<D>::new_with_label(label.to_vec()), ciphertext))
        .map_err(|_| operation("The RSA-OAEP ciphertext could not be decrypted"))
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
        assert!(encrypt(&public, Hash::Sha512, b"", &[0; 128]).is_err());
    }

    fn within(seconds: u64, run: impl FnOnce() -> Result<(Vec<u8>, Vec<u8>), Failure> + Send + 'static) -> Option<Option<String>> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || _ = tx.send(run().err().map(|e| e.code.unwrap_or_default())));
        rx.recv_timeout(std::time::Duration::from_secs(seconds)).ok()
    }

    #[test]
    fn generation_takes_only_the_public_exponents_3_and_65537() {
        assert_eq!(within(60, || generate(1024, &[3])), Some(None));
        assert_eq!(within(60, || generate(1024, &[0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1])), Some(None));
        for exponent in [&[5][..], &[17], &[1, 0, 0, 0, 1], &[1], &[2], &[1, 0, 0]] {
            let given = exponent.to_vec();
            assert_eq!(within(10, move || generate(1024, &given)), Some(Some("OperationError".to_owned())), "{exponent:?}");
        }
    }

    #[test]
    fn pss_salts_stop_at_the_encoded_message_room() {
        let private = key();
        let public = private.to_public_key();
        let most = 128 - 32 - 2;
        let signature = sign(&private, Scheme::Pss(most), Hash::Sha256, b"m").unwrap();
        assert!(verify(&public, Scheme::Pss(most), Hash::Sha256, b"m", &signature));
        assert!(!verify(&public, Scheme::Pss(most + 1), Hash::Sha256, b"m", &signature));
        assert!(!verify(&public, Scheme::Pss(u32::MAX as usize), Hash::Sha256, b"m", &signature));
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for salt in [most + 1, u32::MAX as usize] {
                _ = tx.send(sign(&private, Scheme::Pss(salt), Hash::Sha256, b"m").err().and_then(|e| e.code));
            }
        });
        for salt in [most + 1, u32::MAX as usize] {
            let refused = rx.recv_timeout(std::time::Duration::from_millis(250));
            assert_eq!(refused, Ok(Some("OperationError".to_owned())), "salt {salt}");
        }
    }

    #[test]
    fn generation_stops_at_chromes_largest_modulus() {
        for bits in [8200, 16384] {
            assert_eq!(within(5, move || generate(bits, &[1, 0, 1])), Some(Some("OperationError".to_owned())), "{bits}");
        }
        assert_eq!(within(5, || generate(1020, &[1, 0, 1])), Some(Some("OperationError".to_owned())));
    }

    #[test]
    fn foreign_keys_are_rejected() {
        let ec = asn1::write_spki(asn1::EC_PUBLIC_KEY, asn1::Params::Oid(asn1::SECP256R1), &[4; 65]).unwrap();
        assert!(from_spki(&ec).is_err());
        assert!(generate(1024, &[]).is_err());
        assert!(generate(1000, &[1, 0, 1]).is_err());
    }
}
