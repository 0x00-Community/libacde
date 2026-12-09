use hmac::{Hmac, KeyInit, Mac};

use super::hash::{Hash, with_hash};
use super::{Failure, operation};
use crate::host::offload::Stop;

const PBKDF2_ITERATIONS: u32 = 10_000_000;

const PBKDF2_BITS: u32 = 8192;

const SALT_BYTES: usize = 65536;

const INFO_BYTES: usize = 65536;

const ROUNDS_BETWEEN_CHECKS: u32 = 1024;

fn stopped() -> Failure {
    operation("The realm that asked for the key derivation has closed")
}

pub fn pbkdf2(hash: Hash, password: &[u8], salt: &[u8], iterations: u32, bits: u32, stop: &Stop) -> Result<Vec<u8>, Failure> {
    if !bits.is_multiple_of(8) {
        return Err(operation("PBKDF2 derives a whole number of bytes"));
    }
    if iterations == 0 {
        return Err(operation("PBKDF2 needs at least one iteration"));
    }
    if iterations > PBKDF2_ITERATIONS {
        return Err(operation(format!("PBKDF2 runs at most {PBKDF2_ITERATIONS} iterations")));
    }
    if bits > PBKDF2_BITS {
        return Err(operation(format!("PBKDF2 derives at most {PBKDF2_BITS} bits")));
    }
    if salt.len() > SALT_BYTES {
        return Err(operation(format!("PBKDF2 takes a salt of at most {SALT_BYTES} bytes")));
    }
    let mut out = vec![0u8; bits as usize / 8];
    if out.is_empty() {
        return Ok(out);
    }
    with_hash!(hash, D => {
        let prf = <Hmac<D> as KeyInit>::new_from_slice(password).expect("HMAC takes a key of any length");
        pbkdf2_blocks(&prf, hash.size(), salt, iterations, &mut out, stop)
    })?;
    Ok(out)
}

fn pbkdf2_blocks<M: Mac + Clone>(prf: &M, size: usize, salt: &[u8], iterations: u32, out: &mut [u8], stop: &Stop) -> Result<(), Failure> {
    for (block, index) in out.chunks_mut(size).zip(1u32..) {
        let mut first = prf.clone();
        first.update(salt);
        first.update(&index.to_be_bytes());
        let mut round = first.finalize().into_bytes();
        let mut sum = round.clone();
        for done in 1..iterations {
            if done % ROUNDS_BETWEEN_CHECKS == 0 && stop.stopped() {
                return Err(stopped());
            }
            let mut next = prf.clone();
            next.update(&round);
            round = next.finalize().into_bytes();
            sum.iter_mut().zip(round.iter()).for_each(|(sum, round)| *sum ^= *round);
        }
        block.copy_from_slice(&sum[..block.len()]);
    }
    Ok(())
}

pub fn hkdf(hash: Hash, key: &[u8], salt: &[u8], info: &[u8], bits: u32, stop: &Stop) -> Result<Vec<u8>, Failure> {
    if !bits.is_multiple_of(8) {
        return Err(operation("HKDF derives a whole number of bytes"));
    }
    let len = bits as usize / 8;
    if len > 255 * hash.size() {
        return Err(operation("HKDF cannot derive more than 255 hash lengths"));
    }
    if info.len() > INFO_BYTES {
        return Err(operation(format!("HKDF takes info of at most {INFO_BYTES} bytes")));
    }
    let mut out = vec![0u8; len];
    with_hash!(hash, D => {
        let mut extract = <Hmac<D> as KeyInit>::new_from_slice(salt).expect("HMAC takes a key of any length");
        extract.update(key);
        let prk = extract.finalize().into_bytes();
        let prf = <Hmac<D> as KeyInit>::new_from_slice(&prk).expect("HMAC takes a key of any length");
        hkdf_blocks(&prf, hash.size(), info, &mut out, stop)
    })?;
    Ok(out)
}

fn hkdf_blocks<M: Mac + Clone>(prf: &M, size: usize, info: &[u8], out: &mut [u8], stop: &Stop) -> Result<(), Failure> {
    let mut previous = Vec::new();
    for (block, index) in out.chunks_mut(size).zip(1u8..=u8::MAX) {
        if stop.stopped() {
            return Err(stopped());
        }
        let mut next = prf.clone();
        next.update(&previous);
        next.update(info);
        next.update(&[index]);
        previous = next.finalize().into_bytes().to_vec();
        block.copy_from_slice(&previous[..block.len()]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn never() -> Stop {
        Stop::never()
    }

    #[test]
    fn pbkdf2_and_hkdf_match_the_rustcrypto_crates_for_every_hash() {
        let (password, salt, info) = (b"pass\0word".as_slice(), b"sa\0lt".as_slice(), b"context".as_slice());
        for hash in [Hash::Sha1, Hash::Sha256, Hash::Sha384, Hash::Sha512] {
            for (iterations, bytes) in [(1, 20), (2, 64), (1500, 200), (4097, 1024)] {
                let mut expected = vec![0u8; bytes];
                with_hash!(hash, D => ::pbkdf2::pbkdf2_hmac::<D>(password, salt, iterations, &mut expected));
                assert_eq!(pbkdf2(hash, password, salt, iterations, bytes as u32 * 8, &never()).unwrap(), expected, "{hash:?} {iterations} {bytes}");
            }
            for bytes in [1, hash.size(), hash.size() * 3 + 5, hash.size() * 255] {
                let mut expected = vec![0u8; bytes];
                with_hash!(hash, D => ::hkdf::Hkdf::<D>::new(Some(salt), password).expand(info, &mut expected).unwrap());
                assert_eq!(hkdf(hash, password, salt, info, bytes as u32 * 8, &never()).unwrap(), expected, "{hash:?} {bytes}");
                with_hash!(hash, D => ::hkdf::Hkdf::<D>::new(Some(b""), password).expand(b"", &mut expected).unwrap());
                assert_eq!(hkdf(hash, password, b"", b"", bytes as u32 * 8, &never()).unwrap(), expected, "{hash:?} {bytes} empty");
            }
        }
    }

    #[test]
    fn a_stopped_derivation_ends_within_a_few_thousand_rounds() {
        let stop = crate::host::offload::Stop::stopped_already();
        let started = std::time::Instant::now();
        assert_eq!(pbkdf2(Hash::Sha512, b"p", b"s", 10_000_000, 8192, &stop).err().and_then(|e| e.code).as_deref(), Some("OperationError"));
        assert_eq!(hkdf(Hash::Sha512, b"k", b"s", &[1; 65536], 255 * 512, &stop).err().and_then(|e| e.code).as_deref(), Some("OperationError"));
        assert!(started.elapsed() < std::time::Duration::from_secs(1), "{:?}", started.elapsed());
    }

    #[test]
    fn pbkdf2_matches_rfc_6070() {
        let out = pbkdf2(Hash::Sha1, b"password", b"salt", 2, 160, &never()).unwrap();
        assert_eq!(hex(&out), "ea6c014dc72d6f8ccd1ed92ace1d41f0d8de8957");
        assert!(pbkdf2(Hash::Sha1, b"password", b"salt", 0, 160, &never()).is_err());
        assert!(pbkdf2(Hash::Sha1, b"password", b"salt", 1, 7, &never()).is_err());
        assert!(pbkdf2(Hash::Sha256, b"", b"", 1, 0, &never()).unwrap().is_empty());
    }

    #[test]
    fn pbkdf2_refuses_work_past_its_iteration_and_length_caps() {
        assert_eq!(pbkdf2(Hash::Sha512, b"p", b"s", 1, 8192, &never()).unwrap().len(), 1024);
        let (tx, rx) = std::sync::mpsc::channel();
        let asks = [(10_000_001, 256), (1, 8200), (1, u32::MAX - 7), (u32::MAX, 8192)];
        std::thread::spawn(move || {
            for (iterations, bits) in asks {
                _ = tx.send(pbkdf2(Hash::Sha256, b"p", b"s", iterations, bits, &never()).err().and_then(|e| e.code));
            }
        });
        for ask in asks {
            assert_eq!(rx.recv_timeout(std::time::Duration::from_millis(250)), Ok(Some("OperationError".to_owned())), "{ask:?}");
        }
    }

    #[test]
    fn pbkdf2_salts_and_hkdf_infos_stop_at_64_kib() {
        let code = |result: Result<Vec<u8>, Failure>| result.err().and_then(|e| e.code);
        assert_eq!(pbkdf2(Hash::Sha256, b"p", &[1; 65536], 1, 256, &never()).unwrap().len(), 32);
        assert_eq!(code(pbkdf2(Hash::Sha256, b"p", &[1; 65537], 1, 256, &never())).as_deref(), Some("OperationError"));
        assert_eq!(hkdf(Hash::Sha256, b"k", b"s", &[1; 65536], 256, &never()).unwrap().len(), 32);
        assert_eq!(code(hkdf(Hash::Sha256, b"k", b"s", &[1; 65537], 256, &never())).as_deref(), Some("OperationError"));
    }

    #[test]
    fn hkdf_matches_rfc_5869_case_1() {
        let ikm = [0x0bu8; 22];
        let salt: Vec<u8> = (0..=12).collect();
        let info: Vec<u8> = (0xf0..=0xf9).collect();
        let out = hkdf(Hash::Sha256, &ikm, &salt, &info, 42 * 8, &never()).unwrap();
        assert_eq!(hex(&out), "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865");
        assert!(hkdf(Hash::Sha256, &ikm, &salt, &info, 255 * 32 * 8 + 8, &never()).is_err());
    }
}
