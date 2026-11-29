//! The key hierarchy above the root key: the recovery key, the passphrase
//! wrap, the device key file, setup codes, and the operations that use them
//! (create, unlock, join, forgot passphrase, change passphrase, rotate).
//!
//! - The **root key** is 32 random bytes made once per vault. Every vault key
//!   comes from it and the vault ID (`keys`). Nothing comes from the
//!   passphrase or the recovery key.
//! - The **passphrase wrap** seals the root key and the recovery key under a
//!   key stretched from the passphrase with Argon2id. Its newest version
//!   syncs as a vault setting, so every device keeps one passphrase.
//! - The **recovery box** seals the root key under a key derived from the
//!   recovery key. It never leaves the device.
//! - The **key file** is this device's copy of both: never synced as a file.
//! - A **setup code** carries the vault ID and the passphrase wrap, never the
//!   recovery key in the clear. A new device asks for the passphrase.

use core::fmt;
use std::sync::Arc;

use zeroize::Zeroizing;

use crate::{
    Error, Passphrase, Random, Replica, Result, RootKey, base32,
    crypto::{self, NONCE, argon2id, ct_eq, hkdf, label, sha256},
    journal::store_vault_id,
    keys::{VaultId, VaultKeys},
    random::array,
    record::LoginFields,
    replica::{SETTING_INFO, SETTING_PASSPHRASE},
};

pub const KEY_FILE_MAGIC: &[u8; 8] = b"KSKEYS03";
pub const SETUP_PREFIX: &str = "keyshoal-v3:";
pub const RECOVERY_PREFIX: &str = "keyshoal-recovery:";

/// `nonce ‖ root key ‖ recovery key ‖ tag`
pub const PASS_BOX: usize = NONCE + 64 + 16;
/// `nonce ‖ root key ‖ tag`
pub const RECOVERY_BOX: usize = NONCE + 32 + 16;
/// `changed_at_ms (u64) ‖ salt ‖ passphrase box`
pub const WRAP: usize = 8 + 16 + PASS_BOX;
/// `magic ‖ vault ID ‖ wrap ‖ recovery box`
pub const KEY_FILE: usize = 8 + 16 + WRAP + RECOVERY_BOX;
/// Recovery key: 32 key bytes and a 3-byte checksum, 56 base32 digits in 14 groups of 4.
pub const RECOVERY_BYTES: usize = 32 + 3;
pub const RECOVERY_GROUPS: usize = 14;
/// Setup code payload: vault ID, wrap, 4-byte checksum.
pub const SETUP_BYTES: usize = 16 + WRAP + 4;
pub const MAX_VAULT_NAME_CHARS: usize = 64;

// ---------------------------------------------------------------------------
// Recovery key

/// 256 random bits that open this device's recovery box. Written as 56
/// Crockford base32 digits in groups of 4, the last 24 bits a checksum.
#[derive(Clone)]
pub struct RecoveryKey(Zeroizing<[u8; 32]>);

impl fmt::Debug for RecoveryKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RecoveryKey(..)")
    }
}

fn recovery_check(key: &[u8; 32]) -> [u8; 3] {
    sha256(&[&label("recovery-key/check"), key])[..3]
        .try_into()
        .expect("3 bytes")
}

impl RecoveryKey {
    pub fn generate(rng: &mut dyn Random) -> Result<Self> {
        Ok(Self(Zeroizing::new(array(rng)?)))
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    /// Parses what a user typed or a QR held: case, spaces and dashes do not
    /// matter, and a `keyshoal-recovery:` prefix is allowed.
    pub fn parse(text: &str) -> Result<Self> {
        let err = Error::Input("Enter the 56-character recovery key from your Emergency Kit.");
        let trimmed = text.trim();
        let body = match trimmed.get(..RECOVERY_PREFIX.len()) {
            Some(prefix) if prefix.eq_ignore_ascii_case(RECOVERY_PREFIX) => {
                &trimmed[RECOVERY_PREFIX.len()..]
            }
            _ => trimmed,
        };
        let digits = base32::normalize(body).ok_or(err.clone())?;
        let bytes = base32::decode(&digits, RECOVERY_BYTES).ok_or(err)?;
        let key: [u8; 32] = bytes[..32].try_into().expect("32 bytes");
        if !ct_eq(&recovery_check(&key), &bytes[32..]) {
            return Err(Error::Input(
                "This recovery key has a typo. Check each group against your Emergency Kit.",
            ));
        }
        Ok(Self(Zeroizing::new(key)))
    }

    pub fn expose(&self) -> &[u8; 32] {
        &self.0
    }

    /// The 56 digits without separators.
    pub fn digits(&self) -> Zeroizing<String> {
        let mut bytes = Zeroizing::new(self.0.to_vec());
        bytes.extend_from_slice(&recovery_check(&self.0));
        base32::encode(&bytes)
    }

    /// The 14 groups of 4 digits.
    pub fn groups(&self) -> Vec<Zeroizing<String>> {
        let digits = self.digits();
        digits
            .as_bytes()
            .chunks(4)
            .map(|group| Zeroizing::new(String::from_utf8(group.to_vec()).expect("ASCII")))
            .collect()
    }

    /// `XXXX-XXXX-…`, as the Emergency Kit prints it.
    pub fn formatted(&self) -> Zeroizing<String> {
        let groups = self.groups();
        Zeroizing::new(
            groups
                .iter()
                .map(|g| g.as_str())
                .collect::<Vec<_>>()
                .join("-"),
        )
    }

    /// The Emergency Kit's QR payload: only the recovery key.
    pub fn qr_payload(&self) -> Zeroizing<String> {
        Zeroizing::new(format!("{RECOVERY_PREFIX}{}", self.digits().as_str()))
    }

    /// The save check: each typed group must match the group at its position.
    /// Positions must be distinct and below 14; at least one is required.
    pub fn check_groups(&self, answers: &[(usize, &str)]) -> bool {
        let groups = self.groups();
        let mut seen = [false; RECOVERY_GROUPS];
        let mut ok = !answers.is_empty();
        for (position, typed) in answers {
            if *position >= RECOVERY_GROUPS || seen[*position] {
                return false;
            }
            seen[*position] = true;
            let typed = base32::normalize(typed).unwrap_or_default();
            ok &= ct_eq(typed.as_bytes(), groups[*position].as_bytes());
        }
        ok
    }
}

/// Two distinct random group positions for the save check.
pub fn check_positions(rng: &mut dyn Random) -> Result<[usize; 2]> {
    loop {
        let [a, b] = array::<2>(rng)?;
        // 252 is the largest multiple of 14 below 256: no modulo bias.
        if a < 252 && b < 252 && a % 14 != b % 14 {
            return Ok([(a % 14) as usize, (b % 14) as usize]);
        }
    }
}

// ---------------------------------------------------------------------------
// Passphrase wrap

fn pass_aad(vault: &VaultId, changed_at: u64, salt: &[u8; 16]) -> Vec<u8> {
    let mut out = label("wrap/passphrase");
    out.extend_from_slice(vault);
    out.extend_from_slice(&changed_at.to_be_bytes());
    out.extend_from_slice(salt);
    out
}

/// The passphrase key-encryption key. Public for test vectors.
pub fn pass_kek(vault: &VaultId, pass: &Passphrase, salt: &[u8; 16]) -> Result<crypto::Key> {
    let stretched = argon2id(pass.bytes(), salt)?;
    Ok(hkdf(stretched.as_ref(), vault, &label("wrap/passphrase")))
}

fn recovery_aad(vault: &VaultId) -> Vec<u8> {
    let mut out = label("wrap/recovery");
    out.extend_from_slice(vault);
    out
}

/// The recovery key-encryption key. Public for test vectors.
pub fn recovery_kek(vault: &VaultId, key: &RecoveryKey) -> crypto::Key {
    hkdf(key.expose(), vault, &label("wrap/recovery"))
}

/// The root key and recovery key sealed under the passphrase.
#[derive(Clone, PartialEq, Eq)]
pub struct Wrap {
    pub changed_at_ms: u64,
    pub salt: [u8; 16],
    sealed: [u8; PASS_BOX],
}

impl fmt::Debug for Wrap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Wrap")
            .field("changed_at_ms", &self.changed_at_ms)
            .finish_non_exhaustive()
    }
}

impl Wrap {
    pub fn seal(
        rng: &mut dyn Random,
        vault: &VaultId,
        root: &RootKey,
        recovery: &RecoveryKey,
        pass: &Passphrase,
        changed_at_ms: u64,
    ) -> Result<Self> {
        let salt: [u8; 16] = array(rng)?;
        let kek = pass_kek(vault, pass, &salt)?;
        let mut plain = Zeroizing::new([0u8; 64]);
        plain[..32].copy_from_slice(root.expose());
        plain[32..].copy_from_slice(recovery.expose());
        let sealed = crypto::seal(
            rng,
            &kek,
            &pass_aad(vault, changed_at_ms, &salt),
            plain.as_ref(),
        )?;
        Ok(Self {
            changed_at_ms,
            salt,
            sealed: sealed.try_into().expect("fixed box size"),
        })
    }

    /// Opens the wrap. Takes one Argon2id run.
    pub fn open(&self, vault: &VaultId, pass: &Passphrase) -> Result<(RootKey, RecoveryKey)> {
        let kek = pass_kek(vault, pass, &self.salt)?;
        let plain = crypto::open(
            &kek,
            &pass_aad(vault, self.changed_at_ms, &self.salt),
            &self.sealed,
        )
        .ok_or(Error::WrongPassphrase)?;
        let root = RootKey::from_bytes(plain[..32].try_into().expect("32 bytes"));
        let recovery = RecoveryKey::from_bytes(plain[32..64].try_into().expect("32 bytes"));
        Ok((root, recovery))
    }

    pub fn bytes(&self) -> [u8; WRAP] {
        let mut out = [0u8; WRAP];
        out[..8].copy_from_slice(&self.changed_at_ms.to_be_bytes());
        out[8..24].copy_from_slice(&self.salt);
        out[24..].copy_from_slice(&self.sealed);
        out
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != WRAP {
            return Err(Error::Damaged("Damaged passphrase wrap."));
        }
        Ok(Self {
            changed_at_ms: u64::from_be_bytes(bytes[..8].try_into().expect("8 bytes")),
            salt: bytes[8..24].try_into().expect("16 bytes"),
            sealed: bytes[24..].try_into().expect("box"),
        })
    }

    /// The setting payload: the wrap after its change time.
    fn payload(&self) -> Vec<u8> {
        self.bytes()[8..].to_vec()
    }

    fn from_setting(changed_at_ms: u64, payload: &[u8]) -> Result<Self> {
        let mut bytes = changed_at_ms.to_be_bytes().to_vec();
        bytes.extend_from_slice(payload);
        Self::parse(&bytes)
    }
}

// ---------------------------------------------------------------------------
// Key file

/// This device's key file. 224 bytes, never synced as a file.
#[derive(Clone, PartialEq, Eq)]
pub struct KeyFile {
    vault_id: VaultId,
    wrap: Wrap,
    recovery: [u8; RECOVERY_BOX],
}

impl fmt::Debug for KeyFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyFile")
            .field("vault_id", &crypto::hex(&self.vault_id))
            .field("wrap", &self.wrap)
            .finish_non_exhaustive()
    }
}

impl KeyFile {
    /// A key file holding `wrap` and a fresh recovery box.
    pub fn new(
        rng: &mut dyn Random,
        vault_id: VaultId,
        wrap: Wrap,
        root: &RootKey,
        recovery: &RecoveryKey,
    ) -> Result<Self> {
        let sealed = crypto::seal(
            rng,
            &recovery_kek(&vault_id, recovery),
            &recovery_aad(&vault_id),
            root.expose(),
        )?;
        Ok(Self {
            vault_id,
            wrap,
            recovery: sealed.try_into().expect("fixed box size"),
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(KEY_FILE);
        out.extend_from_slice(KEY_FILE_MAGIC);
        out.extend_from_slice(&self.vault_id);
        out.extend_from_slice(&self.wrap.bytes());
        out.extend_from_slice(&self.recovery);
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != KEY_FILE || &bytes[..8] != KEY_FILE_MAGIC {
            return Err(Error::Damaged("Unsupported or damaged Keyshoal key file."));
        }
        Ok(Self {
            vault_id: bytes[8..24].try_into().expect("16 bytes"),
            wrap: Wrap::parse(&bytes[24..24 + WRAP])?,
            recovery: bytes[24 + WRAP..].try_into().expect("box"),
        })
    }

    pub fn vault_id(&self) -> &VaultId {
        &self.vault_id
    }

    pub fn wrap(&self) -> &Wrap {
        &self.wrap
    }

    fn open_recovery(&self, key: &RecoveryKey) -> Result<RootKey> {
        let plain = crypto::open(
            &recovery_kek(&self.vault_id, key),
            &recovery_aad(&self.vault_id),
            &self.recovery,
        )
        .ok_or(Error::WrongRecoveryKey)?;
        Ok(RootKey::from_bytes(plain[..].try_into().map_err(|_| {
            Error::Damaged("Damaged Keyshoal key file.")
        })?))
    }
}

// ---------------------------------------------------------------------------
// Setup code

/// What a new device needs to join: the vault ID and the passphrase wrap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupCode {
    pub vault_id: VaultId,
    pub wrap: Wrap,
}

fn setup_check(body: &[u8]) -> [u8; 4] {
    sha256(&[&label("setup/check"), body])[..4]
        .try_into()
        .expect("4 bytes")
}

impl SetupCode {
    /// `keyshoal-v3:` and 237 Crockford base32 digits.
    pub fn encode(&self) -> String {
        let mut body = self.vault_id.to_vec();
        body.extend_from_slice(&self.wrap.bytes());
        let check = setup_check(&body);
        body.extend_from_slice(&check);
        format!("{SETUP_PREFIX}{}", base32::encode(&body).as_str())
    }

    pub fn decode(text: &str) -> Result<Self> {
        let trimmed = text.trim();
        if trimmed.len() > 600
            || !trimmed
                .get(..SETUP_PREFIX.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(SETUP_PREFIX))
        {
            return Err(Error::Input("This is not a Keyshoal setup code."));
        }
        let damaged = Error::Input("This setup code is damaged. Scan or copy it again.");
        let digits = base32::normalize(&trimmed[SETUP_PREFIX.len()..]).ok_or(damaged.clone())?;
        let bytes = base32::decode(&digits, SETUP_BYTES).ok_or(damaged.clone())?;
        let (body, check) = bytes.split_at(SETUP_BYTES - 4);
        if !ct_eq(&setup_check(body), check) {
            return Err(damaged);
        }
        Ok(Self {
            vault_id: body[..16].try_into().expect("16 bytes"),
            wrap: Wrap::parse(&body[16..])?,
        })
    }
}

// ---------------------------------------------------------------------------
// Vault info

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultInfo {
    pub name: String,
    pub created_at_ms: u64,
}

fn check_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_VAULT_NAME_CHARS {
        return Err(Error::Input("Use a vault name of 1–64 characters."));
    }
    Ok(name.to_owned())
}

fn put_info(
    replica: &mut Replica,
    rng: &mut dyn Random,
    info: &VaultInfo,
    now_ms: u64,
) -> Result<()> {
    let mut payload = info.created_at_ms.to_be_bytes().to_vec();
    payload.extend_from_slice(info.name.as_bytes());
    replica.put_setting(rng, &SETTING_INFO, now_ms, &payload)
}

// ---------------------------------------------------------------------------
// Sessions

/// Which passphrase wrap is current, for status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassphraseStatus {
    /// When the current passphrase was set.
    pub changed_at_ms: u64,
    /// Change times of concurrent passphrase changes that lost.
    pub superseded: Vec<u64>,
}

/// An unlocked vault on this device: its replica, its key file and the
/// recovery key, kept so the device can show the Emergency Kit again.
#[derive(Debug, Clone)]
pub struct Session {
    pub replica: Replica,
    key_file: KeyFile,
    recovery: RecoveryKey,
}

/// Creates a new vault with a random root key and recovery key.
pub fn create(rng: &mut dyn Random, passphrase: &str, name: &str, now_ms: u64) -> Result<Session> {
    let pass = Passphrase::new(passphrase)?;
    let name = check_name(name)?;
    let vault_id: VaultId = array(rng)?;
    let root = RootKey::generate(rng)?;
    let recovery = RecoveryKey::generate(rng)?;
    let wrap = Wrap::seal(rng, &vault_id, &root, &recovery, &pass, now_ms)?;
    let key_file = KeyFile::new(rng, vault_id, wrap.clone(), &root, &recovery)?;
    let mut replica = Replica::new(Arc::new(VaultKeys::derive(&root, vault_id)));
    put_info(
        &mut replica,
        rng,
        &VaultInfo {
            name,
            created_at_ms: now_ms,
        },
        now_ms,
    )?;
    replica.put_setting(rng, &SETTING_PASSPHRASE, now_ms, &wrap.payload())?;
    Ok(Session {
        replica,
        key_file,
        recovery,
    })
}

fn check_pair(store: &[u8], key_file: &[u8]) -> Result<KeyFile> {
    let file = KeyFile::decode(key_file)?;
    if !ct_eq(&store_vault_id(store)?, &file.vault_id) {
        return Err(Error::Damaged(
            "This key file belongs to a different vault.",
        ));
    }
    Ok(file)
}

/// Day-to-day unlock: the passphrase alone opens this device's key file.
pub fn unlock(store: &[u8], key_file: &[u8], passphrase: &str) -> Result<Session> {
    let file = check_pair(store, key_file)?;
    let (root, recovery) = file
        .wrap
        .open(&file.vault_id, &Passphrase::existing(passphrase)?)?;
    // Both boxes must hold the same root key.
    if !ct_eq(
        file.open_recovery(&recovery)
            .map_err(|_| Error::Damaged("Damaged Keyshoal key file."))?
            .expose(),
        root.expose(),
    ) {
        return Err(Error::Damaged("Damaged Keyshoal key file."));
    }
    let replica = Replica::open(Arc::new(VaultKeys::derive(&root, file.vault_id)), store)?;
    Ok(Session {
        replica,
        key_file: file,
        recovery,
    })
}

/// Forgot passphrase: the recovery key opens this device's recovery box and
/// the user sets a new passphrase. It stays the same vault; the new
/// passphrase syncs to the other devices.
pub fn recover(
    rng: &mut dyn Random,
    store: &[u8],
    key_file: &[u8],
    recovery_key: &str,
    new_passphrase: &str,
    now_ms: u64,
) -> Result<Session> {
    let recovery = RecoveryKey::parse(recovery_key)?;
    let pass = Passphrase::new(new_passphrase)?;
    let file = check_pair(store, key_file)?;
    let root = file.open_recovery(&recovery)?;
    let replica = Replica::open(Arc::new(VaultKeys::derive(&root, file.vault_id)), store)?;
    let mut session = Session {
        replica,
        key_file: file,
        recovery,
    };
    session.set_passphrase(rng, &root, &pass, now_ms)?;
    Ok(session)
}

/// Joins a vault from a setup code and its passphrase. The replica starts
/// empty and fills on the first sync.
pub fn join(rng: &mut dyn Random, setup_code: &str, passphrase: &str) -> Result<Session> {
    let code = SetupCode::decode(setup_code)?;
    let (root, recovery) = code
        .wrap
        .open(&code.vault_id, &Passphrase::existing(passphrase)?)?;
    let key_file = KeyFile::new(rng, code.vault_id, code.wrap, &root, &recovery)?;
    let replica = Replica::new(Arc::new(VaultKeys::derive(&root, code.vault_id)));
    Ok(Session {
        replica,
        key_file,
        recovery,
    })
}

impl Session {
    pub fn key_file(&self) -> &KeyFile {
        &self.key_file
    }

    pub fn key_file_bytes(&self) -> Vec<u8> {
        self.key_file.encode()
    }

    pub fn store_bytes(&self) -> Vec<u8> {
        self.replica.store_bytes()
    }

    /// The recovery key, for the Emergency Kit. Only an explicit call shows it.
    pub fn recovery_key(&self) -> &RecoveryKey {
        &self.recovery
    }

    pub fn info(&self) -> Result<Option<VaultInfo>> {
        let Some(value) = self.replica.setting(&SETTING_INFO)? else {
            return Ok(None);
        };
        let err = Error::Damaged("Damaged vault setting.");
        if value.payload.len() < 9 {
            return Err(err);
        }
        let created_at_ms = u64::from_be_bytes(value.payload[..8].try_into().expect("8 bytes"));
        let name = core::str::from_utf8(&value.payload[8..]).map_err(|_| err.clone())?;
        Ok(Some(VaultInfo {
            name: check_name(name).map_err(|_| err)?,
            created_at_ms,
        }))
    }

    /// A setup code with the current passphrase wrap.
    pub fn setup_code(&self) -> String {
        SetupCode {
            vault_id: self.key_file.vault_id,
            wrap: self.key_file.wrap.clone(),
        }
        .encode()
    }

    pub fn passphrase_status(&self) -> Result<PassphraseStatus> {
        Ok(match self.replica.setting(&SETTING_PASSPHRASE)? {
            Some(value) => PassphraseStatus {
                changed_at_ms: value.changed_at_ms,
                superseded: value.superseded,
            },
            None => PassphraseStatus {
                changed_at_ms: self.key_file.wrap.changed_at_ms,
                superseded: Vec::new(),
            },
        })
    }

    /// Takes the journal's current passphrase wrap into the key file. Call it
    /// after unlock and after every merge; write the key file when it returns
    /// true. The recovery box does not change.
    pub fn reconcile(&mut self) -> Result<bool> {
        let Some(value) = self.replica.setting(&SETTING_PASSPHRASE)? else {
            return Ok(false);
        };
        let wrap = Wrap::from_setting(value.changed_at_ms, &value.payload)?;
        if wrap == self.key_file.wrap {
            return Ok(false);
        }
        self.key_file.wrap = wrap;
        Ok(true)
    }

    fn set_passphrase(
        &mut self,
        rng: &mut dyn Random,
        root: &RootKey,
        pass: &Passphrase,
        now_ms: u64,
    ) -> Result<()> {
        // A later change must sort after the current one even if this clock is behind.
        let floor = self.passphrase_status()?.changed_at_ms.saturating_add(1);
        let wrap = Wrap::seal(
            rng,
            &self.key_file.vault_id,
            root,
            &self.recovery,
            pass,
            now_ms.max(floor),
        )?;
        let mut replica = self.replica.clone();
        replica.put_setting(
            rng,
            &SETTING_PASSPHRASE,
            wrap.changed_at_ms,
            &wrap.payload(),
        )?;
        self.replica = replica;
        self.key_file.wrap = wrap;
        Ok(())
    }

    /// Changes the passphrase on this device. It syncs to the others.
    pub fn change_passphrase(
        &mut self,
        rng: &mut dyn Random,
        current: &str,
        new: &str,
        now_ms: u64,
    ) -> Result<()> {
        let new = Passphrase::new(new)?;
        let (root, _) = self
            .key_file
            .wrap
            .open(&self.key_file.vault_id, &Passphrase::existing(current)?)?;
        self.set_passphrase(rng, &root, &new, now_ms)
    }

    /// Makes a new vault with a new root key and recovery key and moves the
    /// current logins into it. Each side of a conflict becomes its own login.
    /// History and deletions are not carried. Other devices must join again.
    pub fn rotate(
        &self,
        rng: &mut dyn Random,
        passphrase: &str,
        now_ms: u64,
    ) -> Result<(Session, usize)> {
        self.key_file
            .wrap
            .open(&self.key_file.vault_id, &Passphrase::existing(passphrase)?)?;
        let name = self
            .info()?
            .map_or_else(|| "Keyshoal".to_owned(), |info| info.name);
        let mut fresh = create(rng, passphrase, &name, now_ms)?;
        let logins: Vec<LoginFields> = self.replica.current_logins()?;
        for login in &logins {
            fresh.replica.save(rng, login, None)?;
        }
        Ok((fresh, logins.len()))
    }
}
