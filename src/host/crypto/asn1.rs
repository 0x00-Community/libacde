use der::asn1::{Any, AnyRef, BitString, ObjectIdentifier, OctetString, OctetStringRef};
use der::{Decode, Encode};
use pkcs8::{PrivateKeyInfoOwned, PrivateKeyInfoRef};
use spki::{AlgorithmIdentifierOwned, SubjectPublicKeyInfoOwned, SubjectPublicKeyInfoRef};

use super::{Failure, data, operation};

pub const RSA_ENCRYPTION: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");
pub const EC_PUBLIC_KEY: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.2.1");
pub const SECP256R1: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.3.1.7");
pub const SECP384R1: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.132.0.34");
pub const SECP521R1: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.132.0.35");
pub const X25519: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.101.110");
pub const ED25519: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.101.112");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Params {
    Absent,
    Null,
    Oid(ObjectIdentifier),
    Other,
}

impl Params {
    fn read(parameters: Option<AnyRef<'_>>) -> Params {
        match parameters {
            None => Params::Absent,
            Some(any) if any.is_null() => Params::Null,
            Some(any) => any.decode_as::<ObjectIdentifier>().map_or(Params::Other, Params::Oid),
        }
    }
}

pub struct Spki<'a> {
    pub oid: ObjectIdentifier,
    pub params: Params,
    pub key: &'a [u8],
}

pub fn read_spki(der: &[u8]) -> Result<Spki<'_>, Failure> {
    let info = SubjectPublicKeyInfoRef::from_der(der).map_err(|_| data("The key is not a DER SubjectPublicKeyInfo"))?;
    let key = info.subject_public_key.as_bytes().ok_or_else(|| data("The subjectPublicKey has unused bits"))?;
    Ok(Spki { oid: info.algorithm.oid, params: Params::read(info.algorithm.parameters), key })
}

pub struct Pkcs8<'a> {
    pub oid: ObjectIdentifier,
    pub params: Params,
    pub key: &'a [u8],
    pub public: Option<&'a [u8]>,
}

pub fn read_pkcs8(der: &[u8]) -> Result<Pkcs8<'_>, Failure> {
    let info = PrivateKeyInfoRef::from_der(der).map_err(|_| data("The key is not a DER PrivateKeyInfo"))?;
    let public = match info.public_key {
        Some(bits) => Some(bits.as_bytes().ok_or_else(|| data("The publicKey has unused bits"))?),
        None => None,
    };
    Ok(Pkcs8 { oid: info.algorithm.oid, params: Params::read(info.algorithm.parameters), key: info.private_key.as_bytes(), public })
}

fn algorithm(oid: ObjectIdentifier, params: Params) -> Result<AlgorithmIdentifierOwned, Failure> {
    let parameters = match params {
        Params::Absent => None,
        Params::Null => Some(Any::null()),
        Params::Oid(curve) => Some(Any::encode_from(&curve).map_err(|_| operation("The curve could not be encoded"))?),
        Params::Other => return Err(operation("Unknown algorithm parameters cannot be encoded")),
    };
    Ok(AlgorithmIdentifierOwned { oid, parameters })
}

pub fn write_spki(oid: ObjectIdentifier, params: Params, key: &[u8]) -> Result<Vec<u8>, Failure> {
    let failed = |_| operation("The public key could not be encoded");
    let subject_public_key = BitString::from_bytes(key).map_err(failed)?;
    SubjectPublicKeyInfoOwned { algorithm: algorithm(oid, params)?, subject_public_key }.to_der().map_err(failed)
}

pub fn write_pkcs8(oid: ObjectIdentifier, params: Params, key: &[u8]) -> Result<Vec<u8>, Failure> {
    let failed = |_| operation("The private key could not be encoded");
    let private_key = OctetString::new(key).map_err(failed)?;
    PrivateKeyInfoOwned::new(algorithm(oid, params)?, private_key).to_der().map_err(failed)
}

pub fn octet_string(der: &[u8]) -> Result<&[u8], Failure> {
    <&OctetStringRef>::from_der(der).map(|s| s.as_bytes()).map_err(|_| data("The private key is not a DER OCTET STRING"))
}

pub fn write_octet_string(bytes: &[u8]) -> Result<Vec<u8>, Failure> {
    OctetStringRef::new(bytes).and_then(|s| s.to_der()).map_err(|_| operation("The private key could not be encoded"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spki_round_trips_with_each_kind_of_parameter() {
        for params in [Params::Absent, Params::Null, Params::Oid(SECP256R1)] {
            let der = write_spki(EC_PUBLIC_KEY, params, &[4, 1, 2]).unwrap();
            let read = read_spki(&der).unwrap();
            assert_eq!((read.oid, read.params, read.key), (EC_PUBLIC_KEY, params, &[4u8, 1, 2][..]));
        }
        let mut trailing = write_spki(ED25519, Params::Absent, &[1; 32]).unwrap();
        trailing.push(0);
        assert!(read_spki(&trailing).is_err());
    }

    #[test]
    fn pkcs8_round_trips() {
        let inner = write_octet_string(&[9; 32]).unwrap();
        let der = write_pkcs8(ED25519, Params::Absent, &inner).unwrap();
        assert_eq!(der.len(), 48);
        let read = read_pkcs8(&der).unwrap();
        assert_eq!((read.oid, read.params), (ED25519, Params::Absent));
        assert_eq!(octet_string(read.key).unwrap(), &[9u8; 32][..]);
    }
}
