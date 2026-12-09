use der::{Decode, Encode};
use sec1::{EcParameters, EcPrivateKey};

use super::asn1::{self, EC_PUBLIC_KEY, Params, SECP256R1, SECP384R1, SECP521R1};
use super::hash::Hash;
use super::{Failure, data, operation};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    P256,
    P384,
    P521,
}

macro_rules! curve {
    ($module:ident, $krate:ident) => {
        mod $module {
            use $krate::ecdsa::signature::hazmat::{PrehashSigner, PrehashVerifier};
            use $krate::ecdsa::{Signature, SigningKey, VerifyingKey};
            use $krate::elliptic_curve::sec1::ToEncodedPoint;
            use $krate::{PublicKey, SecretKey};

            use crate::host::crypto::{Failure, data, operation};

            pub fn point(bytes: &[u8]) -> Result<Vec<u8>, Failure> {
                let key = PublicKey::from_sec1_bytes(bytes).map_err(|_| data("The public key is not a point on the curve"))?;
                Ok(key.as_affine().to_encoded_point(false).as_bytes().to_vec())
            }

            pub fn secret(scalar: &[u8]) -> Result<SecretKey, Failure> {
                SecretKey::from_slice(scalar).map_err(|_| data("The private key is not a valid scalar for the curve"))
            }

            pub fn public_of(scalar: &[u8]) -> Result<Vec<u8>, Failure> {
                Ok(secret(scalar)?.public_key().as_affine().to_encoded_point(false).as_bytes().to_vec())
            }

            pub fn generate() -> (Vec<u8>, Vec<u8>) {
                let key = SecretKey::random(&mut rand_core_prev::OsRng);
                (key.to_bytes().to_vec(), key.public_key().as_affine().to_encoded_point(false).as_bytes().to_vec())
            }

            fn widened(prehash: &[u8]) -> Vec<u8> {
                let mut field = vec![0u8; $krate::FieldBytes::default().len().saturating_sub(prehash.len())];
                field.extend_from_slice(prehash);
                field
            }

            pub fn sign(scalar: &[u8], prehash: &[u8]) -> Result<Vec<u8>, Failure> {
                let key = SigningKey::from_slice(scalar).map_err(|_| data("The private key is not a valid scalar for the curve"))?;
                let signature: Signature = key.sign_prehash(&widened(prehash)).map_err(|_| operation("ECDSA signing failed"))?;
                Ok(signature.to_bytes().to_vec())
            }

            pub fn verify(point: &[u8], prehash: &[u8], signature: &[u8]) -> Result<bool, Failure> {
                let key = VerifyingKey::from_sec1_bytes(point).map_err(|_| data("The public key is not a point on the curve"))?;
                let Ok(signature) = Signature::from_slice(signature) else { return Ok(false) };
                Ok(key.verify_prehash(&widened(prehash), &signature).is_ok())
            }

            pub fn agree(scalar: &[u8], point: &[u8]) -> Result<Vec<u8>, Failure> {
                let key = PublicKey::from_sec1_bytes(point).map_err(|_| data("The public key is not a point on the curve"))?;
                Ok($krate::ecdh::diffie_hellman(secret(scalar)?.to_nonzero_scalar(), key.as_affine()).raw_secret_bytes().to_vec())
            }
        }
    };
}

curve!(p256_ops, p256);
curve!(p384_ops, p384);
curve!(p521_ops, p521);

macro_rules! on_curve {
    ($curve:expr, $m:ident => $body:expr) => {
        match $curve {
            Curve::P256 => {
                use p256_ops as $m;
                $body
            }
            Curve::P384 => {
                use p384_ops as $m;
                $body
            }
            Curve::P521 => {
                use p521_ops as $m;
                $body
            }
        }
    };
}

impl Curve {
    pub fn named(name: &str) -> Option<Curve> {
        match name {
            "P-256" => Some(Curve::P256),
            "P-384" => Some(Curve::P384),
            "P-521" => Some(Curve::P521),
            _ => None,
        }
    }

    fn oid(self) -> der::asn1::ObjectIdentifier {
        match self {
            Curve::P256 => SECP256R1,
            Curve::P384 => SECP384R1,
            Curve::P521 => SECP521R1,
        }
    }

    fn of(oid: der::asn1::ObjectIdentifier) -> Option<Curve> {
        [Curve::P256, Curve::P384, Curve::P521].into_iter().find(|c| c.oid() == oid)
    }

    pub fn size(self) -> usize {
        match self {
            Curve::P256 => 32,
            Curve::P384 => 48,
            Curve::P521 => 66,
        }
    }
}

pub struct Public(pub Vec<u8>);

pub struct Private {
    pub scalar: Vec<u8>,
    pub point: Vec<u8>,
}

impl Public {
    pub fn spki(&self, curve: Curve) -> Result<Vec<u8>, Failure> {
        asn1::write_spki(EC_PUBLIC_KEY, Params::Oid(curve.oid()), &self.0)
    }

    pub fn from_spki(curve: Curve, der: &[u8]) -> Result<Public, Failure> {
        let spki = asn1::read_spki(der)?;
        if spki.oid != EC_PUBLIC_KEY {
            return Err(data("The key is not an id-ecPublicKey key"));
        }
        let Params::Oid(named) = spki.params else {
            return Err(data("The key does not name its curve"));
        };
        let found = Curve::of(named).ok_or_else(|| data("The key's curve is not supported"))?;
        if found != curve {
            return Err(data("The key is on a different curve"));
        }
        Public::from_point(curve, spki.key)
    }

    pub fn from_point(curve: Curve, point: &[u8]) -> Result<Public, Failure> {
        on_curve!(curve, m => m::point(point)).map(Public)
    }

    pub fn coordinates(&self, curve: Curve) -> (&[u8], &[u8]) {
        let size = curve.size();
        (&self.0[1..1 + size], &self.0[1 + size..])
    }
}

impl Private {
    pub fn generate(curve: Curve) -> Private {
        let (scalar, point) = on_curve!(curve, m => m::generate());
        Private { scalar, point }
    }

    pub fn from_scalar(curve: Curve, scalar: &[u8]) -> Result<Private, Failure> {
        if scalar.len() != curve.size() {
            return Err(data("The private key has the wrong length for the curve"));
        }
        let point = on_curve!(curve, m => m::public_of(scalar))?;
        Ok(Private { scalar: scalar.to_vec(), point })
    }

    pub fn pkcs8(&self, curve: Curve) -> Result<Vec<u8>, Failure> {
        let inner = EcPrivateKey { private_key: &self.scalar, parameters: None, public_key: Some(&self.point) };
        let inner = inner.to_der().map_err(|_| operation("The private key could not be encoded"))?;
        asn1::write_pkcs8(EC_PUBLIC_KEY, Params::Oid(curve.oid()), &inner)
    }

    pub fn from_pkcs8(curve: Curve, der: &[u8]) -> Result<Private, Failure> {
        let info = asn1::read_pkcs8(der)?;
        if info.oid != EC_PUBLIC_KEY {
            return Err(data("The key is not an id-ecPublicKey key"));
        }
        let Params::Oid(named) = info.params else {
            return Err(data("The key does not name its curve"));
        };
        let found = Curve::of(named).ok_or_else(|| data("The key's curve is not supported"))?;
        if found != curve {
            return Err(data("The key is on a different curve"));
        }
        let inner = EcPrivateKey::from_der(info.key).map_err(|_| data("The key is not a DER ECPrivateKey"))?;
        if let Some(EcParameters::NamedCurve(oid)) = inner.parameters
            && oid != named
        {
            return Err(data("The ECPrivateKey names a different curve"));
        }
        let private = Private::from_scalar(curve, inner.private_key)?;
        if let Some(point) = inner.public_key
            && Public::from_point(curve, point)?.0 != private.point
        {
            return Err(data("The public key does not belong to the private key"));
        }
        Ok(private)
    }

    pub fn sign(&self, curve: Curve, hash: Hash, message: &[u8]) -> Result<Vec<u8>, Failure> {
        let prehash = hash.digest(message);
        on_curve!(curve, m => m::sign(&self.scalar, &prehash))
    }

    pub fn agree(&self, curve: Curve, public: &Public) -> Result<Vec<u8>, Failure> {
        on_curve!(curve, m => m::agree(&self.scalar, &public.0))
    }
}

pub fn verify(curve: Curve, public: &Public, hash: Hash, message: &[u8], signature: &[u8]) -> Result<bool, Failure> {
    if signature.len() != 2 * curve.size() {
        return Ok(false);
    }
    let prehash = hash.digest(message);
    on_curve!(curve, m => m::verify(&public.0, &prehash, signature))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip_through_spki_and_pkcs8() {
        for curve in [Curve::P256, Curve::P384, Curve::P521] {
            let private = Private::generate(curve);
            let pkcs8 = private.pkcs8(curve).unwrap();
            let again = Private::from_pkcs8(curve, &pkcs8).unwrap();
            assert_eq!(again.scalar, private.scalar);
            let public = Public(private.point.clone());
            let spki = public.spki(curve).unwrap();
            assert_eq!(Public::from_spki(curve, &spki).unwrap().0, private.point);
            let other = if curve == Curve::P256 { Curve::P384 } else { Curve::P256 };
            assert!(Public::from_spki(other, &spki).is_err());
            let signature = private.sign(curve, Hash::Sha256, b"message").unwrap();
            assert!(verify(curve, &public, Hash::Sha256, b"message", &signature).unwrap());
            assert!(!verify(curve, &public, Hash::Sha256, b"massage", &signature).unwrap());
            let peer = Private::generate(curve);
            assert_eq!(private.agree(curve, &Public(peer.point.clone())).unwrap(), peer.agree(curve, &public).unwrap());
        }
    }

    #[test]
    fn compressed_points_decompress() {
        let private = Private::generate(Curve::P256);
        let mut compressed = vec![2 + (private.point[64] & 1)];
        compressed.extend_from_slice(&private.point[1..33]);
        assert_eq!(Public::from_point(Curve::P256, &compressed).unwrap().0, private.point);
        assert!(Public::from_point(Curve::P256, &[0]).is_err());
    }
}
