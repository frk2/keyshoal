//! A login's two sealed boxes. The catalogue box holds the title, origin and
//! username; the password box holds only the password. Listing, merging and
//! sync never open a password box.

use zeroize::Zeroizing;

use crate::{
    Error, Random, Result,
    crypto::{self, Reader, label},
    fill::allowed_origin,
    keys::{VaultId, VaultKeys},
    limits::{MAX_BOX, MAX_PASSWORD_CHARS, MAX_TITLE_CHARS, MAX_USERNAME_CHARS},
};

pub type RecordId = [u8; 16];
const FORMAT: u8 = 1;

/// What the user can see in a list: never the password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalogue {
    pub title: String,
    pub origin: String,
    pub username: String,
}

/// A login to save, password included.
pub struct LoginFields {
    pub title: String,
    pub origin: String,
    pub username: String,
    pub password: Zeroizing<String>,
}

impl Catalogue {
    /// Applies the same rules to new input and to decrypted records.
    pub fn new(title: &str, origin: &str, username: &str) -> Result<Self> {
        let title = title.trim();
        if title.is_empty()
            || title.chars().count() > MAX_TITLE_CHARS
            || username.chars().count() > MAX_USERNAME_CHARS
        {
            return Err(Error::Input("Enter a title and a valid username."));
        }
        Ok(Self {
            title: title.to_owned(),
            origin: if origin.trim().is_empty() {
                String::new()
            } else {
                allowed_origin(origin)?
            },
            username: username.to_owned(),
        })
    }

    fn encode(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(vec![FORMAT]);
        for field in [&self.title, &self.origin, &self.username] {
            out.extend_from_slice(&(field.len() as u16).to_be_bytes());
            out.extend_from_slice(field.as_bytes());
        }
        out
    }

    fn decode(bytes: &[u8]) -> Result<Self> {
        let err = Error::Damaged("Damaged login record.");
        let mut reader = Reader::new(bytes);
        if reader.u8(err.clone())? != FORMAT {
            return Err(err);
        }
        let mut fields = Vec::with_capacity(3);
        for _ in 0..3 {
            let len = reader.u16(err.clone())? as usize;
            let raw = reader.take(len, err.clone())?;
            fields.push(core::str::from_utf8(raw).map_err(|_| err.clone())?);
        }
        if !reader.is_empty() {
            return Err(err);
        }
        let catalogue = Self::new(fields[0], fields[1], fields[2]).map_err(|_| err.clone())?;
        // A stored record is already canonical.
        if catalogue.title != fields[0] || catalogue.origin != fields[1] {
            return Err(err);
        }
        Ok(catalogue)
    }
}

pub fn check_password(password: &str) -> Result<()> {
    let count = password.chars().count();
    if count == 0 || count > MAX_PASSWORD_CHARS {
        return Err(Error::Input("Enter a password of 1–1024 characters."));
    }
    Ok(())
}

fn aad(kind: &str, vault: &VaultId, record: &RecordId) -> Vec<u8> {
    let mut out = label(kind);
    out.extend_from_slice(vault);
    out.extend_from_slice(record);
    out
}

/// The two sealed boxes of one version of a login.
pub struct SealedLogin {
    pub catalogue: Vec<u8>,
    pub password: Vec<u8>,
}

pub fn seal(
    rng: &mut dyn Random,
    keys: &VaultKeys,
    record: &RecordId,
    fields: &LoginFields,
) -> Result<SealedLogin> {
    let catalogue = Catalogue::new(&fields.title, &fields.origin, &fields.username)?;
    check_password(&fields.password)?;
    let mut password = Zeroizing::new(vec![FORMAT]);
    password.extend_from_slice(fields.password.as_bytes());
    let sealed = SealedLogin {
        catalogue: crypto::seal(
            rng,
            &keys.catalogue,
            &aad("record/catalogue", keys.vault_id(), record),
            &catalogue.encode(),
        )?,
        password: crypto::seal(
            rng,
            &keys.password,
            &aad("record/password", keys.vault_id(), record),
            &password,
        )?,
    };
    if sealed.catalogue.len() > MAX_BOX || sealed.password.len() > MAX_BOX {
        return Err(Error::Limit("This login is too large."));
    }
    Ok(sealed)
}

pub fn open_catalogue(keys: &VaultKeys, record: &RecordId, sealed: &[u8]) -> Result<Catalogue> {
    let plain = crypto::open(
        &keys.catalogue,
        &aad("record/catalogue", keys.vault_id(), record),
        sealed,
    )
    .ok_or(Error::Damaged("Damaged login record."))?;
    Catalogue::decode(&plain)
}

/// Opens a password box. Only an explicit reveal or fill calls this.
pub fn open_password(
    keys: &VaultKeys,
    record: &RecordId,
    sealed: &[u8],
) -> Result<Zeroizing<String>> {
    let err = Error::Damaged("Damaged login password.");
    let plain = crypto::open(
        &keys.password,
        &aad("record/password", keys.vault_id(), record),
        sealed,
    )
    .ok_or(err.clone())?;
    if plain.first() != Some(&FORMAT) {
        return Err(err);
    }
    let text = core::str::from_utf8(&plain[1..]).map_err(|_| err.clone())?;
    check_password(text).map_err(|_| err)?;
    Ok(Zeroizing::new(text.to_owned()))
}
