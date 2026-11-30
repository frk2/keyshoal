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
    journal::EventId,
    journal::store_vault_id,
    keys::{VaultId, VaultKeys},
    random::array,
    replica::{SETTING_INFO, SETTING_PASSPHRASE, SettingValue},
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
/// Passphrase setting payload: the wrap without its change time, and its KEK.
pub const PASS_SETTING: usize = WRAP - 8 + 32;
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
        let mut key = Zeroizing::new([0u8; 32]);
        rng.fill(key.as_mut())?;
        Ok(Self(key))
    }

    /// For tests and vectors: the array is a copy the caller must not keep.
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    fn from_slice(bytes: &[u8]) -> Self {
        let mut key = Zeroizing::new([0u8; 32]);
        key.copy_from_slice(&bytes[..32]);
        Self(key)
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
        let key = Self::from_slice(&bytes[..32]);
        if !ct_eq(&recovery_check(key.expose()), &bytes[32..]) {
            return Err(Error::Input(
                "This recovery key has a typo. Check each group against your Emergency Kit.",
            ));
        }
        Ok(key)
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
        Ok(Self::seal_with_kek(rng, vault, root, recovery, pass, changed_at_ms)?.0)
    }

    fn seal_with_kek(
        rng: &mut dyn Random,
        vault: &VaultId,
        root: &RootKey,
        recovery: &RecoveryKey,
        pass: &Passphrase,
        changed_at_ms: u64,
    ) -> Result<(Self, crypto::Key)> {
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
        let wrap = Self {
            changed_at_ms,
            salt,
            sealed: sealed.try_into().expect("fixed box size"),
        };
        Ok((wrap, kek))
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
        Self::keys_of(&plain).ok_or(Error::Damaged("Damaged passphrase wrap."))
    }

    /// Opens the wrap with its key-encryption key, without the passphrase.
    pub fn open_with_kek(&self, vault: &VaultId, kek: &[u8; 32]) -> Option<(RootKey, RecoveryKey)> {
        let plain = crypto::open(
            kek,
            &pass_aad(vault, self.changed_at_ms, &self.salt),
            &self.sealed,
        )?;
        Self::keys_of(&plain)
    }

    fn keys_of(plain: &[u8]) -> Option<(RootKey, RecoveryKey)> {
        if plain.len() != 64 {
            return None;
        }
        Some((
            RootKey::from_slice(&plain[..32])?,
            RecoveryKey::from_slice(&plain[32..]),
        ))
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

    /// The passphrase setting's payload: the wrap after its change time,
    /// then its key-encryption key, so a device that holds the root key can
    /// check what the wrap holds before it adopts it. The setting box seals
    /// the payload under a root-derived key.
    fn setting_payload(&self, kek: &[u8; 32]) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(self.bytes()[8..].to_vec());
        out.extend_from_slice(kek);
        out
    }

    /// The wrap and key-encryption key of a passphrase setting's payload.
    fn from_setting(changed_at_ms: u64, payload: &[u8]) -> Option<(Self, crypto::Key)> {
        if payload.len() != PASS_SETTING {
            return None;
        }
        let mut bytes = changed_at_ms.to_be_bytes().to_vec();
        bytes.extend_from_slice(&payload[..WRAP - 8]);
        let mut kek = Zeroizing::new([0u8; 32]);
        kek.copy_from_slice(&payload[WRAP - 8..]);
        Some((Self::parse(&bytes).ok()?, kek))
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
        RootKey::from_slice(&plain).ok_or(Error::Damaged("Damaged Keyshoal key file."))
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
    /// Current passphrase values that do not open or do not hold this
    /// vault's keys. They are ignored; the next change replaces them.
    pub invalid: usize,
}

/// An unlocked vault on this device: its replica, its key file and the
/// recovery key, kept so the device can show the Emergency Kit again.
#[derive(Debug, Clone)]
pub struct Session {
    pub replica: Replica,
    key_file: KeyFile,
    root: RootKey,
    recovery: RecoveryKey,
}

/// Creates a new vault with a random root key and recovery key.
pub fn create(rng: &mut dyn Random, passphrase: &str, name: &str, now_ms: u64) -> Result<Session> {
    let pass = Passphrase::new(passphrase)?;
    let name = check_name(name)?;
    let vault_id: VaultId = array(rng)?;
    let root = RootKey::generate(rng)?;
    let recovery = RecoveryKey::generate(rng)?;
    let (wrap, kek) = Wrap::seal_with_kek(rng, &vault_id, &root, &recovery, &pass, now_ms)?;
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
    replica.put_setting(
        rng,
        &SETTING_PASSPHRASE,
        now_ms,
        &wrap.setting_payload(&kek),
    )?;
    Ok(Session {
        replica,
        key_file,
        root,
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
/// Call [`Session::reconcile`] afterwards; it never blocks the unlock.
pub fn unlock(store: &[u8], key_file: &[u8], passphrase: &str) -> Result<Session> {
    let file = check_pair(store, key_file)?;
    let (root, recovery) = file
        .wrap
        .open(&file.vault_id, &Passphrase::existing(passphrase)?)?;
    // Both boxes must hold the same root key.
    let boxed = file
        .open_recovery(&recovery)
        .map_err(|_| Error::Damaged("Damaged Keyshoal key file."))?;
    if !ct_eq(boxed.expose(), root.expose()) {
        return Err(Error::Damaged("Damaged Keyshoal key file."));
    }
    let replica = Replica::open(Arc::new(VaultKeys::derive(&root, file.vault_id)), store)?;
    Ok(Session {
        replica,
        key_file: file,
        root,
        recovery,
    })
}

/// Forgot passphrase: the recovery key opens this device's recovery box and
/// the user sets a new passphrase. It stays the same vault; the new
/// passphrase syncs to the other devices. It works even when the journal
/// holds passphrase values that are damaged.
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
        root,
        recovery,
    };
    session.set_passphrase(rng, &pass, now_ms)?;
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
        root,
        recovery,
    })
}

fn parse_info(_changed_at_ms: u64, payload: &[u8]) -> Option<VaultInfo> {
    if payload.len() < 9 {
        return None;
    }
    let created_at_ms = u64::from_be_bytes(payload[..8].try_into().ok()?);
    let name = core::str::from_utf8(&payload[8..]).ok()?;
    let name = check_name(name).ok().filter(|n| n == name)?;
    Some(VaultInfo {
        name,
        created_at_ms,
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

    /// The vault's name and creation time. A damaged value is skipped.
    pub fn info(&self) -> Option<VaultInfo> {
        let value = self
            .replica
            .setting_where(&SETTING_INFO, |changed, payload| {
                parse_info(changed, payload).is_some()
            })?;
        parse_info(value.changed_at_ms, &value.payload)
    }

    /// A setup code with the current passphrase wrap.
    pub fn setup_code(&self) -> String {
        SetupCode {
            vault_id: self.key_file.vault_id,
            wrap: self.key_file.wrap.clone(),
        }
        .encode()
    }

    /// True when a passphrase setting decrypts, parses, and its wrap opens
    /// with its own KEK to exactly this vault's root key and recovery key.
    fn holds_our_keys(&self, changed_at_ms: u64, payload: &[u8]) -> bool {
        let Some((wrap, kek)) = Wrap::from_setting(changed_at_ms, payload) else {
            return false;
        };
        match wrap.open_with_kek(&self.key_file.vault_id, &kek) {
            Some((root, recovery)) => {
                ct_eq(root.expose(), self.root.expose())
                    && ct_eq(recovery.expose(), self.recovery.expose())
            }
            None => false,
        }
    }

    /// The journal's winning passphrase value among the valid ones.
    fn passphrase_winner(&self) -> Option<SettingValue> {
        self.replica
            .setting_where(&SETTING_PASSPHRASE, |changed, payload| {
                self.holds_our_keys(changed, payload)
            })
    }

    pub fn passphrase_status(&self) -> PassphraseStatus {
        match self.passphrase_winner() {
            Some(value) if value.changed_at_ms >= self.key_file.wrap.changed_at_ms => {
                PassphraseStatus {
                    changed_at_ms: value.changed_at_ms,
                    superseded: value.superseded,
                    invalid: value.invalid,
                }
            }
            other => PassphraseStatus {
                changed_at_ms: self.key_file.wrap.changed_at_ms,
                superseded: Vec::new(),
                invalid: other.map_or_else(
                    || {
                        self.replica
                            .journal()
                            .settings()
                            .get(&SETTING_PASSPHRASE)
                            .map_or(0, |heads| heads.len())
                    },
                    |value| value.invalid,
                ),
            },
        }
    }

    /// Takes the journal's winning passphrase wrap into the key file when it
    /// is newer than the key file's. Call it after unlock and after every
    /// merge, and write the key file when it returns true. It never moves the
    /// key file back to an older passphrase, never adopts a value that does
    /// not hold this vault's keys, and never fails. The recovery box does not
    /// change.
    pub fn reconcile(&mut self) -> bool {
        let Some(value) = self.passphrase_winner() else {
            return false;
        };
        let Some((wrap, _)) = Wrap::from_setting(value.changed_at_ms, &value.payload) else {
            return false;
        };
        if wrap == self.key_file.wrap {
            return false;
        }
        let ours = self.key_file.wrap.changed_at_ms;
        let newer = match value.changed_at_ms.cmp(&ours) {
            core::cmp::Ordering::Greater => true,
            core::cmp::Ordering::Less => false,
            // A tie: the journal's rule decides. If the key file's wrap is in
            // the journal, adopt only a value with a greater event ID.
            core::cmp::Ordering::Equal => match self.event_of_wrap(&self.key_file.wrap) {
                Some(event) => value.event > event,
                None => true,
            },
        };
        if newer {
            self.key_file.wrap = wrap;
        }
        newer
    }

    fn event_of_wrap(&self, wrap: &Wrap) -> Option<EventId> {
        self.replica
            .setting_heads(&SETTING_PASSPHRASE)
            .into_iter()
            .find_map(|(event, changed, payload)| {
                let (found, _) = Wrap::from_setting(changed, payload.as_ref())?;
                (found == *wrap).then_some(event)
            })
    }

    /// The smallest change time a new passphrase may have: after every
    /// current value, valid or not, and after the key file's wrap, so a new
    /// passphrase always replaces them even on a slow clock.
    pub fn passphrase_floor(&self) -> u64 {
        self.replica
            .setting_heads(&SETTING_PASSPHRASE)
            .iter()
            .map(|(_, changed, _)| *changed)
            .chain([self.key_file.wrap.changed_at_ms])
            .max()
            .unwrap_or(0)
            .saturating_add(1)
    }

    /// Checks the current passphrase against the key file. One Argon2id run.
    pub fn check_passphrase(&self, passphrase: &str) -> Result<()> {
        self.key_file
            .wrap
            .open(&self.key_file.vault_id, &Passphrase::existing(passphrase)?)?;
        Ok(())
    }

    /// Seals a new passphrase wrap: one Argon2id run, with no change to the
    /// session, so a caller can run it without holding the vault's lock and
    /// then [`apply_passphrase`](Self::apply_passphrase) it to the session
    /// as it is by then.
    pub fn seal_passphrase(
        &self,
        rng: &mut dyn Random,
        new: &str,
        now_ms: u64,
    ) -> Result<PassphraseChange> {
        let pass = Passphrase::new(new)?;
        self.seal_with(rng, &pass, now_ms)
    }

    fn seal_with(
        &self,
        rng: &mut dyn Random,
        pass: &Passphrase,
        now_ms: u64,
    ) -> Result<PassphraseChange> {
        let (wrap, kek) = Wrap::seal_with_kek(
            rng,
            &self.key_file.vault_id,
            &self.root,
            &self.recovery,
            pass,
            now_ms.max(self.passphrase_floor()),
        )?;
        Ok(PassphraseChange { wrap, kek })
    }

    /// Records a sealed passphrase change. Returns `Ok(false)`, changing
    /// nothing, when a newer passphrase value arrived since it was sealed:
    /// seal again from this session then.
    pub fn apply_passphrase(
        &mut self,
        rng: &mut dyn Random,
        change: &PassphraseChange,
    ) -> Result<bool> {
        if change.wrap.changed_at_ms < self.passphrase_floor() {
            return Ok(false);
        }
        let mut replica = self.replica.clone();
        replica.put_setting(
            rng,
            &SETTING_PASSPHRASE,
            change.wrap.changed_at_ms,
            &change.wrap.setting_payload(&change.kek),
        )?;
        self.replica = replica;
        self.key_file.wrap = change.wrap.clone();
        Ok(true)
    }

    fn set_passphrase(
        &mut self,
        rng: &mut dyn Random,
        pass: &Passphrase,
        now_ms: u64,
    ) -> Result<()> {
        let change = self.seal_with(rng, pass, now_ms)?;
        let applied = self.apply_passphrase(rng, &change)?;
        debug_assert!(applied, "sealed from this same session");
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
        self.check_passphrase(current)?;
        self.set_passphrase(rng, &new, now_ms)
    }

    /// The slow part of a rotation: checks the passphrase and creates the new
    /// vault (three Argon2id runs), with no logins yet. Fill it with
    /// [`move_logins_into`](Self::move_logins_into).
    pub fn rotate_prepare(
        &self,
        rng: &mut dyn Random,
        passphrase: &str,
        now_ms: u64,
    ) -> Result<Session> {
        self.check_passphrase(passphrase)?;
        let name = self
            .info()
            .map_or_else(|| "Keyshoal".to_owned(), |info| info.name);
        create(rng, passphrase, &name, now_ms)
    }

    /// Saves this vault's current logins into a rotated vault. Each side of a
    /// conflict becomes its own login, even past the login limit, so rotation
    /// always succeeds. Returns how many were moved.
    /// Each login's password history moves with it, and its form memory with
    /// a new change time. The owner's identity moves too.
    pub fn move_logins_into(
        &self,
        fresh: &mut Session,
        rng: &mut dyn Random,
        now_ms: u64,
    ) -> Result<usize> {
        let identity = self.replica.identity();
        if !identity.is_empty() {
            fresh.replica.set_identity(rng, identity, now_ms)?;
        }
        let logins = self.replica.current_logins_by_id()?;
        for (old, login, history) in &logins {
            let id = fresh.replica.save_uncapped(rng, login, history.clone())?;
            if let Some(form) = self.replica.form(old) {
                fresh.replica.put_form(rng, &id, now_ms, &form)?;
            }
        }
        Ok(logins.len())
    }

    /// Makes a new vault with a new root key and recovery key and moves the
    /// current logins into it. History and deletions are not carried. Other
    /// devices must join again.
    pub fn rotate(
        &self,
        rng: &mut dyn Random,
        passphrase: &str,
        now_ms: u64,
    ) -> Result<(Session, usize)> {
        let mut fresh = self.rotate_prepare(rng, passphrase, now_ms)?;
        let moved = self.move_logins_into(&mut fresh, rng, now_ms)?;
        Ok((fresh, moved))
    }
}

/// A sealed passphrase change, waiting for
/// [`Session::apply_passphrase`]. Its KEK is zeroized on drop.
pub struct PassphraseChange {
    wrap: Wrap,
    kek: crypto::Key,
}

impl fmt::Debug for PassphraseChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PassphraseChange")
            .field("changed_at_ms", &self.wrap.changed_at_ms)
            .finish_non_exhaustive()
    }
}
