use super::hash::{Hash, with_hash};
use super::{Failure, operation};

pub fn pbkdf2(hash: Hash, password: &[u8], salt: &[u8], iterations: u32, bits: u32) -> Result<Vec<u8>, Failure> {
    if !bits.is_multiple_of(8) {
        return Err(operation("PBKDF2 derives a whole number of bytes"));
    }
    if iterations == 0 {
        return Err(operation("PBKDF2 needs at least one iteration"));
    }
    let mut out = vec![0u8; bits as usize / 8];
    if out.is_empty() {
        return Ok(out);
    }
    with_hash!(hash, D => pbkdf2::pbkdf2_hmac::<D>(password, salt, iterations, &mut out));
    Ok(out)
}

pub fn hkdf(hash: Hash, key: &[u8], salt: &[u8], info: &[u8], bits: u32) -> Result<Vec<u8>, Failure> {
    if !bits.is_multiple_of(8) {
        return Err(operation("HKDF derives a whole number of bytes"));
    }
    let len = bits as usize / 8;
    if len > 255 * hash.size() {
        return Err(operation("HKDF cannot derive more than 255 hash lengths"));
    }
    let mut out = vec![0u8; len];
    with_hash!(hash, D => hkdf::Hkdf::<D>::new(Some(salt), key).expand(info, &mut out).map_err(|_| operation("HKDF could not expand the key")))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn pbkdf2_matches_rfc_6070() {
        let out = pbkdf2(Hash::Sha1, b"password", b"salt", 2, 160).unwrap();
        assert_eq!(hex(&out), "ea6c014dc72d6f8ccd1ed92ace1d41f0d8de8957");
        assert!(pbkdf2(Hash::Sha1, b"password", b"salt", 0, 160).is_err());
        assert!(pbkdf2(Hash::Sha1, b"password", b"salt", 1, 7).is_err());
        assert!(pbkdf2(Hash::Sha256, b"", b"", 1, 0).unwrap().is_empty());
    }

    #[test]
    fn hkdf_matches_rfc_5869_case_1() {
        let ikm = [0x0bu8; 22];
        let salt: Vec<u8> = (0..=12).collect();
        let info: Vec<u8> = (0xf0..=0xf9).collect();
        let out = hkdf(Hash::Sha256, &ikm, &salt, &info, 42 * 8).unwrap();
        assert_eq!(hex(&out), "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865");
        assert!(hkdf(Hash::Sha256, &ikm, &salt, &info, 255 * 32 * 8 + 8).is_err());
    }
}
