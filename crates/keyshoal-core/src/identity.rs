//! The vault owner's identity: a first name, a last name and an email, which
//! the apps suggest as a username and the Chrome extension fills into forms
//! when the user asks. It is one vault setting, so it syncs and is sealed
//! like the others (`docs/spec.md`, "Identity").

use serde_json::{Map, Value};

use crate::{Error, Result};

/// Longest first or last name, in characters.
pub const MAX_NAME_CHARS: usize = 128;
/// Longest email, in bytes (RFC 5321's path limit).
pub const MAX_EMAIL_BYTES: usize = 254;

const BAD_NAME: &str = "A name can have at most 128 characters and no control characters.";
const BAD_EMAIL: &str = "Enter an email address like name@example.com, or leave it empty.";
const DAMAGED: &str = "Damaged identity.";

/// Each field is trimmed and may be empty. An identity with every field
/// empty is the same as none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Identity {
    pub given: String,
    pub family: String,
    pub email: String,
    /// Keys a newer app wrote that this one does not know, kept as they are
    /// when this app saves.
    extra: Map<String, Value>,
}

fn name(value: &str) -> Result<String> {
    let value = value.trim();
    if value.chars().count() > MAX_NAME_CHARS || value.chars().any(char::is_control) {
        return Err(Error::Input(BAD_NAME));
    }
    Ok(value.to_owned())
}

fn email(value: &str) -> Result<String> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(String::new());
    }
    let ok = value.len() <= MAX_EMAIL_BYTES
        && !value.chars().any(|c| c.is_whitespace() || c.is_control())
        && value.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty() && !domain.is_empty() && !domain.contains('@')
        });
    if !ok {
        return Err(Error::Input(BAD_EMAIL));
    }
    Ok(value.to_owned())
}

impl Identity {
    /// A checked identity: each field trimmed, names at most 128 characters,
    /// the email empty or one `@` with text on both sides and no spaces.
    pub fn new(given: &str, family: &str, email_address: &str) -> Result<Self> {
        Ok(Self {
            given: name(given)?,
            family: name(family)?,
            email: email(email_address)?,
            extra: Map::new(),
        })
    }

    /// This identity's fields replaced by `next`'s, keeping the keys this app
    /// does not know (`next`'s win).
    #[must_use]
    pub fn updated(&self, next: Self) -> Self {
        let mut extra = self.extra.clone();
        extra.extend(next.extra);
        Self { extra, ..next }
    }

    pub fn is_empty(&self) -> bool {
        self.given.is_empty() && self.family.is_empty() && self.email.is_empty()
    }

    /// The first and last name with a space between, or whichever is set.
    pub fn full_name(&self) -> String {
        [self.given.as_str(), self.family.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The stored bytes: compact JSON with sorted keys.
    pub fn encode(&self) -> Vec<u8> {
        let mut object = self.extra.clone();
        object.insert("email".into(), Value::String(self.email.clone()));
        object.insert("family".into(), Value::String(self.family.clone()));
        object.insert("given".into(), Value::String(self.given.clone()));
        Value::Object(object).to_string().into_bytes()
    }

    /// Reads a stored identity. Every known key must be a string in the
    /// canonical form; unknown keys are kept for [`encode`](Self::encode).
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let Ok(Value::Object(mut object)) = serde_json::from_slice::<Value>(bytes) else {
            return Err(Error::Damaged(DAMAGED));
        };
        let mut take = |key: &str| match object.remove(key) {
            Some(Value::String(text)) => Ok(text),
            _ => Err(Error::Damaged(DAMAGED)),
        };
        let (given, family, email_address) = (take("given")?, take("family")?, take("email")?);
        let identity =
            Self::new(&given, &family, &email_address).map_err(|_| Error::Damaged(DAMAGED))?;
        if identity.given != given || identity.family != family || identity.email != email_address {
            return Err(Error::Damaged(DAMAGED));
        }
        Ok(Self {
            extra: object,
            ..identity
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_and_trims() {
        let id = Identity::new("  Sam ", "Rivera", " sam@example.com ").unwrap();
        assert_eq!(
            (id.given.as_str(), id.family.as_str(), id.email.as_str()),
            ("Sam", "Rivera", "sam@example.com")
        );
        assert_eq!(id.full_name(), "Sam Rivera");
        assert_eq!(
            Identity::new("", "Rivera", "").unwrap().full_name(),
            "Rivera"
        );
        assert!(Identity::new("", "", "").unwrap().is_empty());
        for bad in [
            "sam",
            "@example.com",
            "sam@",
            "sam@a@b",
            "sam @example.com",
            "a\u{7}@b",
        ] {
            assert!(Identity::new("", "", bad).is_err(), "{bad}");
        }
        assert!(
            Identity::new("Sam\n", "x", "").is_ok(),
            "trailing newline is trimmed"
        );
        assert!(Identity::new("S\u{0}m", "", "").is_err());
        assert!(Identity::new(&"é".repeat(128), "", "").is_ok());
        assert!(Identity::new(&"é".repeat(129), "", "").is_err());
        assert!(Identity::new("", "", &format!("{}@b.c", "a".repeat(251))).is_err());
        assert!(Identity::new("", "", &format!("{}@b.c", "a".repeat(250))).is_ok());
    }

    #[test]
    fn encodes_sorted_and_keeps_unknown_keys() {
        let id = Identity::new("Sam", "Rivera", "sam@example.com").unwrap();
        assert_eq!(
            String::from_utf8(id.encode()).unwrap(),
            r#"{"email":"sam@example.com","family":"Rivera","given":"Sam"}"#
        );
        assert_eq!(Identity::decode(&id.encode()).unwrap(), id);
        let newer = br#"{"email":"","family":"","given":"Sam","phone":"+1 555"}"#;
        let read = Identity::decode(newer).unwrap();
        let saved = read.updated(Identity::new("Sam", "R", "").unwrap());
        assert_eq!(
            String::from_utf8(saved.encode()).unwrap(),
            r#"{"email":"","family":"R","given":"Sam","phone":"+1 555"}"#
        );
    }

    #[test]
    fn refuses_damaged_values() {
        for bad in [
            &b"not json"[..],
            br#"[]"#,
            br#"{"given":"Sam","family":""}"#,
            br#"{"given":1,"family":"","email":""}"#,
            br#"{"given":" Sam","family":"","email":""}"#,
            br#"{"given":"","family":"","email":"nope"}"#,
        ] {
            assert!(
                Identity::decode(bad).is_err(),
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
    }
}
