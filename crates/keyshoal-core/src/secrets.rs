//! Secret types. Each one zeroizes its memory when dropped and never prints.

use core::fmt;

use secrecy::{ExposeSecret, SecretString};
use unicode_normalization::UnicodeNormalization;
use zeroize::Zeroizing;

use crate::{
    Error, Random, Result,
    limits::{MAX_PASSPHRASE_CHARS, MIN_PASSPHRASE_CHARS},
};

/// The vault's random 32-byte root key. Every other vault key comes from it.
#[derive(Clone)]
pub struct RootKey(Zeroizing<[u8; 32]>);

impl RootKey {
    pub fn generate(rng: &mut dyn Random) -> Result<Self> {
        let mut key = Zeroizing::new([0u8; 32]);
        rng.fill(key.as_mut())?;
        Ok(Self(key))
    }
    /// For tests and vectors: the array is a copy the caller must not keep.
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Zeroizing::new(bytes))
    }
    /// Copies 32 bytes straight into zeroizing memory.
    pub fn from_slice(bytes: &[u8]) -> Option<Self> {
        let mut key = Zeroizing::new([0u8; 32]);
        if bytes.len() != 32 {
            return None;
        }
        key.copy_from_slice(bytes);
        Some(Self(key))
    }
    pub fn expose(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Debug for RootKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RootKey(..)")
    }
}

/// A passphrase in Unicode Normalization Form C, so the same words typed on
/// different keyboards give the same bytes.
pub struct Passphrase(SecretString);

impl Passphrase {
    /// A passphrase the user is choosing now: at least 10 characters.
    pub fn new(text: &str) -> Result<Self> {
        let pass = Self::normalize(text)?;
        if pass.0.expose_secret().chars().count() < MIN_PASSPHRASE_CHARS {
            return Err(Error::Input(
                "Use a passphrase with at least 10 characters.",
            ));
        }
        Ok(pass)
    }

    /// A passphrase the user enters to open something that exists.
    pub fn existing(text: &str) -> Result<Self> {
        Self::normalize(text)
    }

    fn normalize(text: &str) -> Result<Self> {
        let normalized: Zeroizing<String> = Zeroizing::new(text.nfc().collect());
        let count = normalized.chars().count();
        if count == 0 {
            return Err(Error::Input("Enter your vault passphrase."));
        }
        if count > MAX_PASSPHRASE_CHARS {
            return Err(Error::Input("Use a passphrase of at most 1024 characters."));
        }
        Ok(Self(SecretString::from(normalized.as_str())))
    }

    /// The NFC UTF-8 bytes that the KDF stretches.
    pub fn bytes(&self) -> &[u8] {
        self.0.expose_secret().as_bytes()
    }
}

impl fmt::Debug for Passphrase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Passphrase(..)")
    }
}
