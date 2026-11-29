//! Crockford base32: `0-9 A-Z` without I, L, O and U. Decoding ignores case,
//! spaces and dashes, and reads O as 0 and I or L as 1.

use zeroize::Zeroizing;

pub const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Encodes most significant bit first, padding the last digit with zero bits.
pub fn encode(bytes: &[u8]) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(bytes.len().div_ceil(5) * 8));
    let (mut buffer, mut bits) = (0u32, 0u32);
    for &byte in bytes {
        buffer = (buffer << 8) | byte as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((buffer >> bits) & 31) as usize] as char);
        }
        buffer &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(ALPHABET[((buffer << (5 - bits)) & 31) as usize] as char);
    }
    zeroize::Zeroize::zeroize(&mut buffer);
    out
}

/// The digits of `text` after dropping spaces and dashes and mapping lookalikes.
/// `None` if any other character is present.
pub fn normalize(text: &str) -> Option<Zeroizing<String>> {
    let mut out = Zeroizing::new(String::with_capacity(text.len()));
    for c in text.chars() {
        let c = match c.to_ascii_uppercase() {
            ' ' | '-' | '\t' | '\n' | '\r' => continue,
            'O' => '0',
            'I' | 'L' => '1',
            c if c.is_ascii() && ALPHABET.contains(&(c as u8)) => c,
            _ => return None,
        };
        out.push(c);
    }
    Some(out)
}

/// Decodes exactly `len` bytes from normalized digits. Padding bits must be zero.
pub fn decode(digits: &str, len: usize) -> Option<Zeroizing<Vec<u8>>> {
    if digits.len() != (len * 8).div_ceil(5) {
        return None;
    }
    let mut out = Zeroizing::new(Vec::with_capacity(len));
    let (mut buffer, mut bits) = (0u32, 0u32);
    for c in digits.bytes() {
        let value = ALPHABET.iter().position(|&a| a == c)? as u32;
        buffer = (buffer << 5) | value;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    (buffer == 0 && out.len() == len).then_some(out)
}
