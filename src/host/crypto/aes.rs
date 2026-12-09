use aes::cipher::block_padding::Pkcs7;
use aes::cipher::{BlockCipherEncrypt, BlockModeDecrypt, BlockModeEncrypt, InnerIvInit, KeyInit, KeyIvInit, StreamCipher, StreamCipherCore};
use aes::{Aes128, Aes192, Aes256};
use ghash::GHash;
use ghash::universal_hash::UniversalHash;
use subtle::ConstantTimeEq;

use super::{Failure, operation};

macro_rules! with_aes {
    ($key:expr, $c:ident => $body:expr) => {
        match $key.len() {
            16 => {
                type $c = Aes128;
                $body
            }
            24 => {
                type $c = Aes192;
                $body
            }
            32 => {
                type $c = Aes256;
                $body
            }
            _ => Err(operation("The AES key is not 128, 192 or 256 bits long")),
        }
    };
}

const BLOCK: usize = 16;
const GCM_TAG_BITS: [u32; 7] = [32, 64, 96, 104, 112, 120, 128];
const GCM_MAX_PLAINTEXT: u64 = (1 << 39) - 256;

fn keyed<T: KeyInit>(key: &[u8]) -> Result<T, Failure> {
    T::new_from_slice(key).map_err(|_| operation("The AES key has the wrong length"))
}

pub fn cbc_encrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Result<Vec<u8>, Failure> {
    if iv.len() != BLOCK {
        return Err(operation("The AES-CBC iv must be 16 bytes"));
    }
    with_aes!(key, C => cbc::Encryptor::<C>::new_from_slices(key, iv)
        .map(|mode| mode.encrypt_padded_vec::<Pkcs7>(data))
        .map_err(|_| operation("The AES key has the wrong length")))
}

pub fn cbc_decrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Result<Vec<u8>, Failure> {
    if iv.len() != BLOCK {
        return Err(operation("The AES-CBC iv must be 16 bytes"));
    }
    if data.is_empty() || !data.len().is_multiple_of(BLOCK) {
        return Err(operation("The AES-CBC ciphertext is not a whole number of blocks"));
    }
    with_aes!(key, C => {
        let mode = cbc::Decryptor::<C>::new_from_slices(key, iv).map_err(|_| operation("The AES key has the wrong length"))?;
        mode.decrypt_padded_vec::<Pkcs7>(data).map_err(|_| operation("The AES-CBC padding is invalid"))
    })
}

pub fn ctr(key: &[u8], counter: &[u8], length: u32, data: &[u8]) -> Result<Vec<u8>, Failure> {
    let Ok(counter) = <[u8; BLOCK]>::try_from(counter) else {
        return Err(operation("The AES-CTR counter must be 16 bytes"));
    };
    if length == 0 || length > 128 {
        return Err(operation("The AES-CTR length must be between 1 and 128 bits"));
    }
    let blocks = data.len().div_ceil(BLOCK) as u128;
    if length < 128 && blocks > 1u128 << length {
        return Err(operation("The data is too long for the AES-CTR counter length: the counter would repeat"));
    }
    let start = u128::from_be_bytes(counter);
    let mask = if length == 128 { u128::MAX } else { (1u128 << length) - 1 };
    let mut low = start & mask;
    let mut out = data.to_vec();
    let mut offset = 0;
    while offset < out.len() {
        let room = if length == 128 { u128::MAX } else { mask - low + 1 };
        let take = usize::try_from(room.saturating_mul(BLOCK as u128)).unwrap_or(usize::MAX).min(out.len() - offset);
        let iv = ((start & !mask) | low).to_be_bytes();
        with_aes!(key, C => ctr::Ctr128BE::<C>::new_from_slices(key, &iv)
            .map(|mut stream| stream.apply_keystream(&mut out[offset..offset + take]))
            .map_err(|_| operation("The AES key has the wrong length")))?;
        offset += take;
        low = 0;
    }
    Ok(out)
}

fn gcm_tag_len(bits: u32) -> Result<usize, Failure> {
    if GCM_TAG_BITS.contains(&bits) { Ok(bits as usize / 8) } else { Err(operation("The AES-GCM tagLength must be 32, 64, 96, 104, 112, 120 or 128")) }
}

struct Gcm<'a, C: BlockCipherEncrypt<BlockSize = aes::cipher::consts::U16>> {
    stream: ctr::CtrCore<&'a C, ctr::flavors::Ctr32BE>,
    ghash: GHash,
    mask: ghash::Block,
}

impl<'a, C: BlockCipherEncrypt<BlockSize = aes::cipher::consts::U16>> Gcm<'a, C> {
    fn new(cipher: &'a C, iv: &[u8]) -> Gcm<'a, C> {
        let mut h = ghash::Block::default();
        cipher.encrypt_block(&mut h);
        let ghash = GHash::new(&h);
        let j0 = if iv.len() == 12 {
            let mut block = ghash::Block::default();
            block[..12].copy_from_slice(iv);
            block[15] = 1;
            block
        } else {
            let mut hasher = ghash.clone();
            hasher.update_padded(iv);
            let mut block = ghash::Block::default();
            block[8..].copy_from_slice(&((iv.len() as u64) * 8).to_be_bytes());
            hasher.update(&[block]);
            hasher.finalize()
        };
        let mut stream = ctr::CtrCore::<&C, ctr::flavors::Ctr32BE>::inner_iv_init(cipher, &j0);
        let mut mask = ghash::Block::default();
        stream.write_keystream_block(&mut mask);
        Gcm { stream, ghash, mask }
    }

    fn tag(&self, aad: &[u8], ciphertext: &[u8]) -> ghash::Block {
        Gcm::<C>::tag_with(&self.ghash, &self.mask, aad, ciphertext)
    }

    fn tag_with(ghash: &GHash, mask: &ghash::Block, aad: &[u8], ciphertext: &[u8]) -> ghash::Block {
        let mut hasher = ghash.clone();
        hasher.update_padded(aad);
        hasher.update_padded(ciphertext);
        let mut lengths = ghash::Block::default();
        lengths[..8].copy_from_slice(&((aad.len() as u64) * 8).to_be_bytes());
        lengths[8..].copy_from_slice(&((ciphertext.len() as u64) * 8).to_be_bytes());
        hasher.update(&[lengths]);
        let mut tag = hasher.finalize();
        for (t, m) in tag.iter_mut().zip(mask.iter()) {
            *t ^= m;
        }
        tag
    }

    fn seal(self, aad: &[u8], buf: &mut [u8]) -> ghash::Block {
        let Gcm { stream, ghash, mask } = self;
        stream.apply_keystream_partial(buf.into());
        Gcm::<C>::tag_with(&ghash, &mask, aad, buf)
    }

    fn open(self, buf: &mut [u8]) {
        self.stream.apply_keystream_partial(buf.into());
    }
}

pub fn gcm_encrypt(key: &[u8], iv: &[u8], aad: &[u8], tag_bits: u32, data: &[u8]) -> Result<Vec<u8>, Failure> {
    let tag_len = gcm_tag_len(tag_bits)?;
    if iv.is_empty() {
        return Err(operation("The AES-GCM iv must not be empty"));
    }
    if data.len() as u64 > GCM_MAX_PLAINTEXT {
        return Err(operation("The AES-GCM plaintext is too long"));
    }
    with_aes!(key, C => {
        let cipher: C = keyed(key)?;
        let mut out = Vec::with_capacity(data.len() + tag_len);
        out.extend_from_slice(data);
        let tag = Gcm::new(&cipher, iv).seal(aad, &mut out);
        out.extend_from_slice(&tag[..tag_len]);
        Ok(out)
    })
}

pub fn gcm_decrypt(key: &[u8], iv: &[u8], aad: &[u8], tag_bits: u32, data: &[u8]) -> Result<Vec<u8>, Failure> {
    let tag_len = gcm_tag_len(tag_bits)?;
    if iv.is_empty() {
        return Err(operation("The AES-GCM iv must not be empty"));
    }
    if data.len() < tag_len {
        return Err(operation("The AES-GCM ciphertext is shorter than the tag"));
    }
    let (ciphertext, tag) = data.split_at(data.len() - tag_len);
    with_aes!(key, C => {
        let cipher: C = keyed(key)?;
        let gcm = Gcm::new(&cipher, iv);
        let expected = gcm.tag(aad, ciphertext);
        if !bool::from(expected[..tag_len].ct_eq(tag)) {
            return Err(operation("The AES-GCM tag does not match"));
        }
        let mut out = ciphertext.to_vec();
        gcm.open(&mut out);
        Ok(out)
    })
}

pub fn kw_wrap(key: &[u8], data: &[u8]) -> Result<Vec<u8>, Failure> {
    if data.len() < 16 || !data.len().is_multiple_of(8) {
        return Err(operation("AES-KW wraps a multiple of 64 bits, at least 128"));
    }
    with_aes!(key, C => {
        let kw: aes_kw::AesKw<C> = keyed(key)?;
        let mut out = vec![0u8; data.len() + 8];
        kw.wrap_key(data, &mut out).map_err(|_| operation("AES-KW could not wrap the key"))?;
        Ok(out)
    })
}

pub fn kw_unwrap(key: &[u8], data: &[u8]) -> Result<Vec<u8>, Failure> {
    if data.len() < 24 || !data.len().is_multiple_of(8) {
        return Err(operation("The AES-KW ciphertext is not a multiple of 64 bits, at least 192"));
    }
    with_aes!(key, C => {
        let kw: aes_kw::AesKw<C> = keyed(key)?;
        let mut out = vec![0u8; data.len() - 8];
        let len = kw.unwrap_key(data, &mut out).map_err(|_| operation("The AES-KW integrity check failed"))?.len();
        out.truncate(len);
        Ok(out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn gcm_matches_the_nist_vectors() {
        let key = unhex("feffe9928665731c6d6a8f9467308308");
        let iv = unhex("cafebabefacedbaddecaf888");
        let plain = unhex("d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39");
        let aad = unhex("feedfacedeadbeeffeedfacedeadbeefabaddad2");
        let sealed = gcm_encrypt(&key, &iv, &aad, 128, &plain).unwrap();
        let expected = "42831ec2217774244b7221b784d0d49ce3aa212f2c02a4e035c17e2329aca12e21d514b25466931c7d8f6a5aac84aa051ba30b396a0aac973d58e091\
                        5bc94fbc3221a5db94fae95ae7121a47";
        assert_eq!(sealed, unhex(expected));
        assert_eq!(gcm_decrypt(&key, &iv, &aad, 128, &sealed).unwrap(), plain);
        let short = gcm_encrypt(&key, &iv, &aad, 32, &plain).unwrap();
        assert_eq!(&short[plain.len()..], &unhex("5bc94fbc"));
        assert_eq!(gcm_decrypt(&key, &iv, &aad, 32, &short).unwrap(), plain);
        let mut forged = sealed.clone();
        forged[0] ^= 1;
        assert!(gcm_decrypt(&key, &iv, &aad, 128, &forged).is_err());
    }

    #[test]
    fn gcm_takes_a_short_iv() {
        let key = unhex("feffe9928665731c6d6a8f9467308308");
        let iv = unhex("cafebabefacedbad");
        let plain = unhex("d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39");
        let aad = unhex("feedfacedeadbeeffeedfacedeadbeefabaddad2");
        let sealed = gcm_encrypt(&key, &iv, &aad, 128, &plain).unwrap();
        assert_eq!(&sealed[plain.len()..], &unhex("3612d2e79e3b0785561be14aaca2fccb"));
        assert_eq!(gcm_decrypt(&key, &iv, &aad, 128, &sealed).unwrap(), plain);
    }

    #[test]
    fn gcm_takes_a_long_iv() {
        let key = unhex("feffe9928665731c6d6a8f9467308308");
        let iv = unhex("9313225df88406e555909c5aff5269aa6a7a9538534f7da1e4c303d2a318a728c3c0c95156809539fcf0e2429a6b525416aedbf5a0de6a57a637b39b");
        let plain = unhex("d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39");
        let aad = unhex("feedfacedeadbeeffeedfacedeadbeefabaddad2");
        let sealed = gcm_encrypt(&key, &iv, &aad, 128, &plain).unwrap();
        assert_eq!(&sealed[plain.len()..], &unhex("619cc5aefffe0bfa462af43c1699d050"));
    }

    #[test]
    fn ctr_wraps_only_the_counter_bits() {
        let key = [7u8; 16];
        let counter = {
            let mut c = [0xffu8; 16];
            c[0] = 0x12;
            c
        };
        let data = vec![0u8; 48];
        let wrapped = ctr(&key, &counter, 8, &data).unwrap();
        let mut restart = counter;
        restart[15] = 0;
        let fresh = ctr(&key, &restart, 8, &data[..32]).unwrap();
        assert_eq!(&wrapped[16..48], &fresh[..32]);
        assert!(ctr(&key, &counter, 1, &[0u8; 33]).is_err());
        assert_eq!(ctr(&key, &counter, 8, &wrapped).unwrap(), data);
        assert_ne!(ctr(&key, &counter, 128, &data).unwrap()[16..], wrapped[16..]);
    }

    #[test]
    fn kw_matches_rfc_3394() {
        let key = unhex("000102030405060708090A0B0C0D0E0F");
        let data = unhex("00112233445566778899AABBCCDDEEFF");
        let wrapped = kw_wrap(&key, &data).unwrap();
        assert_eq!(wrapped, unhex("1FA68B0A8112B447AEF34BD8FB5A7B829D3E862371D2CFE5"));
        assert_eq!(kw_unwrap(&key, &wrapped).unwrap(), data);
    }
}
