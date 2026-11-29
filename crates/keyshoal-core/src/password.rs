//! The password generator: the alphabet and rules of `docs/spec.md` ("Password generator").

use zeroize::Zeroizing;

use crate::{
    Error, Random, Result,
    limits::{MAX_GENERATED, MIN_GENERATED},
};

/// No I, O, l, 0 or 1, which are easy to misread.
pub const ALPHABET: &[u8; 69] =
    b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789!@#$%^&*_-+=";

/// A random password of `length` characters (20–128) with at least one
/// uppercase letter, lowercase letter, digit and symbol. Rejection sampling
/// avoids modulo bias; a password missing a class is drawn again.
pub fn generate(rng: &mut dyn Random, length: usize) -> Result<Zeroizing<String>> {
    if !(MIN_GENERATED..=MAX_GENERATED).contains(&length) {
        return Err(Error::Input("Choose 20–128 characters."));
    }
    let limit = 256 - (256 % ALPHABET.len());
    loop {
        let mut out = Zeroizing::new(String::with_capacity(length));
        while out.len() < length {
            let mut bytes = Zeroizing::new(vec![0u8; 2 * length]);
            rng.fill(&mut bytes)?;
            for &byte in bytes.iter() {
                if (byte as usize) < limit && out.len() < length {
                    out.push(ALPHABET[byte as usize % ALPHABET.len()] as char);
                }
            }
        }
        let has = |f: fn(&char) -> bool| out.chars().any(|c| f(&c));
        if has(char::is_ascii_uppercase)
            && has(char::is_ascii_lowercase)
            && has(char::is_ascii_digit)
            && has(|c| !c.is_ascii_alphanumeric())
        {
            return Ok(out);
        }
    }
}
