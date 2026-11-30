//! Thin wrappers over the RustCrypto primitives Keyshoal uses.

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305,
    aead::{Aead, Payload},
};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::{Error, Random, Result, random::array};

pub const KEY: usize = 32;
pub const NONCE: usize = 24;
pub const AEAD_TAG: usize = 16;
pub const MAC: usize = 32;
/// Smallest sealed box: nonce, at least one byte, and the tag.
pub const MIN_SEALED: usize = NONCE + 1 + AEAD_TAG;

/// Argon2id v1.3 parameters (`docs/spec.md`): 64 MiB, 3 passes, 4 lanes.
pub const ARGON2_M_KIB: u32 = 65_536;
pub const ARGON2_T: u32 = 3;
pub const ARGON2_P: u32 = 4;

pub type Key = Zeroizing<[u8; KEY]>;

/// Every context string is `keyshoal/v3/` followed by a name.
pub fn label(name: &str) -> Vec<u8> {
    let mut out = b"keyshoal/v3/".to_vec();
    out.extend_from_slice(name.as_bytes());
    out
}

pub fn sha256(parts: &[&[u8]]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part);
    }
    hasher.finalize().into()
}

pub fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; MAC] {
    let mut mac =
        <Hmac<Sha256> as hmac::KeyInit>::new_from_slice(key).expect("HMAC takes any key length");
    for part in parts {
        mac.update(part);
    }
    mac.finalize().into_bytes().into()
}

/// HKDF-SHA-256 with a 32-byte output.
pub fn hkdf(ikm: &[u8], salt: &[u8], info: &[u8]) -> Key {
    let mut out = Zeroizing::new([0u8; KEY]);
    Hkdf::<Sha256>::new(Some(salt), ikm)
        .expand(info, out.as_mut())
        .expect("32 bytes is a valid HKDF-SHA-256 length");
    out
}

/// Argon2id with the fixed format parameters. A header never chooses them,
/// so a hostile file cannot ask for arbitrary memory or time.
pub fn argon2id(password: &[u8], salt: &[u8; 16]) -> Result<Key> {
    let params = Params::new(ARGON2_M_KIB, ARGON2_T, ARGON2_P, Some(KEY))
        .map_err(|_| Error::Input("Invalid KDF parameters."))?;
    let mut out = Zeroizing::new([0u8; KEY]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password, salt, out.as_mut())
        .map_err(|_| Error::Input("The passphrase could not be stretched."))?;
    Ok(out)
}

/// XChaCha20-Poly1305 with an explicit nonce. Returns `nonce ‖ ciphertext ‖ tag`.
pub fn seal_with(key: &[u8; KEY], nonce: &[u8; NONCE], aad: &[u8], plaintext: &[u8]) -> Vec<u8> {
    let cipher = XChaCha20Poly1305::new(key.into());
    let sealed = cipher
        .encrypt(
            nonce.into(),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .expect("XChaCha20-Poly1305 encryption of a bounded message cannot fail");
    let mut out = Vec::with_capacity(NONCE + sealed.len());
    out.extend_from_slice(nonce);
    out.extend_from_slice(&sealed);
    out
}

/// XChaCha20-Poly1305 with a fresh random nonce.
pub fn seal(
    rng: &mut dyn Random,
    key: &[u8; KEY],
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>> {
    let nonce: [u8; NONCE] = array(rng)?;
    Ok(seal_with(key, &nonce, aad, plaintext))
}

/// Opens `nonce ‖ ciphertext ‖ tag`. `None` means it failed authentication.
pub fn open(key: &[u8; KEY], aad: &[u8], sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    if sealed.len() < NONCE + AEAD_TAG {
        return None;
    }
    let (nonce, body) = sealed.split_at(NONCE);
    let nonce: &[u8; NONCE] = nonce.try_into().ok()?;
    XChaCha20Poly1305::new(key.into())
        .decrypt(nonce.into(), Payload { msg: body, aad })
        .ok()
        .map(Zeroizing::new)
}

/// Constant-time equality for MACs, digests and other authenticators.
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && bool::from(a.ct_eq(b))
}

pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 15) as usize] as char);
    }
    out
}

/// Parses lowercase or uppercase hex of exactly `N` bytes.
pub fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let bytes = text.as_bytes();
    if bytes.len() != N * 2 {
        return None;
    }
    let mut out = [0u8; N];
    let (pairs, _) = bytes.as_chunks::<2>();
    for (i, pair) in pairs.iter().enumerate() {
        out[i] = (nibble(pair[0])? << 4) | nibble(pair[1])?;
    }
    Some(out)
}

fn nibble(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// A small cursor for the big-endian binary formats.
pub(crate) struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }
    pub fn take(&mut self, n: usize, err: Error) -> Result<&'a [u8]> {
        let end = self
            .at
            .checked_add(n)
            .filter(|end| *end <= self.data.len())
            .ok_or(err)?;
        let out = &self.data[self.at..end];
        self.at = end;
        Ok(out)
    }
    pub fn array<const N: usize>(&mut self, err: Error) -> Result<[u8; N]> {
        Ok(self
            .take(N, err)?
            .try_into()
            .expect("take returned N bytes"))
    }
    pub fn u8(&mut self, err: Error) -> Result<u8> {
        Ok(self.array::<1>(err)?[0])
    }
    pub fn u16(&mut self, err: Error) -> Result<u16> {
        Ok(u16::from_be_bytes(self.array(err)?))
    }
    pub fn u32(&mut self, err: Error) -> Result<u32> {
        Ok(u32::from_be_bytes(self.array(err)?))
    }
    pub fn u64(&mut self, err: Error) -> Result<u64> {
        Ok(u64::from_be_bytes(self.array(err)?))
    }
    pub fn rest(&mut self) -> &'a [u8] {
        let out = &self.data[self.at..];
        self.at = self.data.len();
        out
    }
    pub fn is_empty(&self) -> bool {
        self.at == self.data.len()
    }
}
