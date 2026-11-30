//! The one API every Keyshoal app calls, exported with UniFFI proc-macros.
//!
//! One [`Keyshoal`] object per app owns one vault directory. All calls are
//! blocking; the KDF calls (create, unlock, join, recover, change passphrase,
//! rotate) take about a second, so call them off the UI thread. Secrets cross
//! this boundary only through explicit calls: [`Keyshoal::reveal`],
//! [`Keyshoal::password_history`], [`Keyshoal::emergency_kit`],
//! [`Keyshoal::fill_answer`] (which also takes Chrome's new logins and
//! password changes) and [`Keyshoal::setup_code`] (which holds the passphrase-sealed root key).
//! [`Keyshoal::identity`] gives the owner's name and email, which are not
//! secret but stay in the sealed vault.
//!
//! Sync is sans-IO: [`Keyshoal::sync_initiate`] and [`Keyshoal::sync_respond`]
//! give a [`SyncSession`] that takes and gives packets. Desktop builds with
//! the `lan` feature can run the LAN transport with [`Keyshoal::lan_start`].
//!
//! Exported types use only records, enums, objects, strings, bytes,
//! integers, options and sequences, with no callbacks, traits or async, so
//! `uniffi-bindgen-cs` can bind them later.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use keyshoal_core::{
    Error as CoreError, Identity as CoreIdentity, OsRandom, fill, keyring, password,
    record::LoginFields, sync::Session as CoreSyncSession,
};
use zeroize::Zeroizing;

mod files;
#[cfg(test)]
mod kdf_tests;
use files::Files;

uniffi::setup_scaffolding!();

/// A peer counts toward sync status for this long after its last exchange.
const PEER_WINDOW: Duration = Duration::from_secs(30);

// ---------------------------------------------------------------------------
// Errors and records

/// Every error carries a message an app can show as it is.
#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum KeyshoalError {
    /// The input breaks a rule, such as a short passphrase or bad origin.
    #[error("{0}")]
    Input(String),
    #[error("Wrong passphrase.")]
    WrongPassphrase,
    #[error("Wrong recovery key.")]
    WrongRecoveryKey,
    /// The call needs an unlocked vault.
    #[error("Unlock your vault first.")]
    Locked,
    /// The call needs a vault on this device.
    #[error("There is no vault on this device.")]
    NoVault,
    /// Create or join would overwrite this device's vault; delete it first.
    #[error("This device already has a vault.")]
    VaultExists,
    #[error("That login no longer exists.")]
    NotFound,
    /// Competing versions, or versions that changed while the user chose.
    #[error("{0}")]
    Conflict(String),
    /// A file or packet is damaged or not authentic.
    #[error("{0}")]
    Damaged(String),
    #[error("{0}")]
    Limit(String),
    /// Reading or writing the vault directory failed.
    #[error("Keyshoal could not save the vault: {0}")]
    Storage(String),
    /// A sync packet was refused; the session has ended.
    #[error("{0}")]
    Sync(String),
    #[error("{0}")]
    Internal(String),
}

impl From<CoreError> for KeyshoalError {
    fn from(error: CoreError) -> Self {
        let message = error.to_string();
        match error {
            CoreError::Input(_) => Self::Input(message),
            CoreError::WrongPassphrase => Self::WrongPassphrase,
            CoreError::WrongRecoveryKey => Self::WrongRecoveryKey,
            CoreError::Damaged(_) => Self::Damaged(message),
            CoreError::NotFound => Self::NotFound,
            CoreError::Conflict(_) => Self::Conflict(message),
            CoreError::Limit(_) => Self::Limit(message),
            CoreError::Protocol(_) => Self::Sync(message),
            CoreError::Random => Self::Internal(message),
        }
    }
}

impl From<std::io::Error> for KeyshoalError {
    fn from(error: std::io::Error) -> Self {
        Self::Storage(error.to_string())
    }
}

type Result<T, E = KeyshoalError> = std::result::Result<T, E>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum VaultState {
    NoVault,
    Locked,
    Unlocked,
}

/// A login as a list shows it. Never the password.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LoginSummary {
    pub id: String,
    pub title: String,
    pub origin: String,
    pub username: String,
    /// More than one current version: resolve before editing or filling.
    pub conflict: bool,
    /// Pass this to `resolve_conflict` so a version that arrived meanwhile is not dropped unseen.
    pub stamp: String,
}

/// One current version of a conflicted login.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LoginVersion {
    pub version: String,
    /// This version deletes the login; the other fields are empty.
    pub deleted: bool,
    pub title: String,
    pub origin: String,
    pub username: String,
}

#[derive(Clone, uniffi::Record)]
pub struct LoginInput {
    pub title: String,
    /// Any `https://` or `http://` address; it is stored as its origin.
    pub origin: String,
    pub username: String,
    pub password: String,
}

/// The vault owner's name and email, for the apps to suggest as a username
/// and for Chrome to fill when the user asks. Every field may be empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct Identity {
    pub given_name: String,
    pub family_name: String,
    pub email: String,
}

/// A password a login replaced.
#[derive(Clone, uniffi::Record)]
pub struct PastPassword {
    pub password: String,
    /// When it was replaced; 0 when unknown.
    pub replaced_at_ms: u64,
}

impl std::fmt::Debug for PastPassword {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PastPassword")
            .field("password", &"..")
            .field("replaced_at_ms", &self.replaced_at_ms)
            .finish()
    }
}

/// What an app prints or saves as the Emergency Kit. Each app draws it.
#[derive(Clone, uniffi::Record)]
pub struct EmergencyKit {
    pub vault_name: String,
    pub created_at_ms: u64,
    /// `XXXX-XXXX-…`: 14 groups of 4 Crockford base32 digits.
    pub recovery_key: String,
    pub groups: Vec<String>,
    /// `keyshoal-recovery:` and the 56 digits: the QR holds only the recovery key.
    pub qr_payload: String,
}

#[derive(Clone, uniffi::Record)]
pub struct RotationResult {
    /// Logins moved into the new vault. Each side of a conflict counts.
    pub moved: u32,
    pub kit: EmergencyKit,
}

// Debug output never shows a password or the recovery key.
impl std::fmt::Debug for LoginInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoginInput")
            .field("title", &self.title)
            .field("origin", &self.origin)
            .field("username", &self.username)
            .field("password", &"..")
            .finish()
    }
}

impl std::fmt::Debug for EmergencyKit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EmergencyKit")
            .field("vault_name", &self.vault_name)
            .field("created_at_ms", &self.created_at_ms)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for RotationResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RotationResult")
            .field("moved", &self.moved)
            .field("kit", &self.kit)
            .finish()
    }
}

/// Which passphrase is current.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PassphraseStatus {
    /// When the current passphrase was set, on whichever device.
    pub changed_at_ms: u64,
    /// Concurrent changes that lost to the current one.
    pub superseded_ms: Vec<u64>,
    /// Current passphrase values in the journal that are damaged or do not
    /// hold this vault's keys. They are ignored; the next change or
    /// recovery replaces them.
    pub invalid_changes: u32,
    /// Since unlock, sync brought a passphrase set on another device.
    pub updated_from_sync: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SyncMode {
    /// The vault is locked; nothing syncs.
    Paused,
    /// No peer has exchanged in the last 30 seconds.
    Offline,
    /// Every recent peer holds the same changes.
    Synced,
    /// A recent peer is behind or ahead, or there is a local change not yet sent.
    Pending,
    /// The LAN transport failed to start or stopped with an error.
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SyncStatus {
    pub mode: SyncMode,
    /// Peers with a finished exchange in the last 30 seconds.
    pub peers: u32,
    pub matched: u32,
    pub last_sync_ms: Option<u64>,
    /// Goes up whenever the logins change, locally or by sync: refresh lists then.
    pub revision: u64,
    pub lan_running: bool,
    pub lan_neighbors: u32,
}

// ---------------------------------------------------------------------------
// Free functions

/// A random password of 20–128 characters with every character class.
#[uniffi::export]
pub fn generate_password(length: u32) -> Result<String> {
    Ok(password::generate(&mut OsRandom, length as usize)?.to_string())
}

/// The canonical origin of a website address, or why it is refused.
#[uniffi::export]
pub fn normalize_origin(value: String) -> Result<String> {
    Ok(fill::allowed_origin(&value)?)
}

/// Checks a setup code's format and checksum before asking for the passphrase.
#[uniffi::export]
pub fn check_setup_code(code: String) -> Result<()> {
    keyring::SetupCode::decode(&code)?;
    Ok(())
}

/// Checks a typed or scanned recovery key's format and checksum.
#[uniffi::export]
pub fn check_recovery_key(text: String) -> Result<()> {
    keyring::RecoveryKey::parse(&text)?;
    Ok(())
}

#[uniffi::export]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

// ---------------------------------------------------------------------------
// State

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

struct PeerState {
    seen: Instant,
    matched: bool,
}

struct Inner {
    files: Files,
    session: Option<keyring::Session>,
    /// Goes up on every lock, delete and newly opened vault. A slow call
    /// that ran its KDF without the lock installs its result only if the
    /// epoch is still the one it started with.
    epoch: u64,
    revision: u64,
    peers: BTreeMap<String, PeerState>,
    last_sync_ms: Option<u64>,
    passphrase_from_sync: bool,
    lan_unavailable: bool,
    #[cfg(feature = "lan")]
    lan_generation: u64,
    lan_neighbors: u32,
    /// Recent writes from Chrome, to cap them.
    chrome_budget: fill::Budget,
    /// Notices of logins Chrome added or changed that the app has not shown yet.
    chrome_added: Vec<String>,
}

impl Inner {
    fn session(&mut self) -> Result<&mut keyring::Session> {
        self.session.as_mut().ok_or(KeyshoalError::Locked)
    }

    /// Fails when a lock, delete or other unlock happened since `epoch`:
    /// the caller then drops (and so zeroizes) what its KDF produced.
    fn still(&self, epoch: u64) -> Result<()> {
        if self.epoch == epoch {
            Ok(())
        } else {
            Err(KeyshoalError::Locked)
        }
    }

    fn opened(&mut self, session: keyring::Session) {
        self.session = Some(session);
        self.epoch += 1;
        self.revision += 1;
        self.peers.clear();
        self.passphrase_from_sync = false;
    }

    /// Persists a change to the logins of the open vault, or rolls it back.
    fn commit(&mut self, change: impl FnOnce(&mut keyring::Session) -> Result<()>) -> Result<()> {
        let session = self.session()?;
        let mut next = session.clone();
        change(&mut next)?;
        self.files.write_same_vault(&next.store_bytes(), None)?;
        self.session = Some(next);
        self.revision += 1;
        for peer in self.peers.values_mut() {
            peer.matched = false;
        }
        Ok(())
    }

    fn kit(&self) -> Result<EmergencyKit> {
        let session = self.session.as_ref().ok_or(KeyshoalError::Locked)?;
        let info = session.info();
        let key = session.recovery_key();
        Ok(EmergencyKit {
            vault_name: info
                .as_ref()
                .map_or_else(|| "Keyshoal".to_owned(), |i| i.name.clone()),
            created_at_ms: info.map_or(0, |i| i.created_at_ms),
            recovery_key: key.formatted().to_string(),
            groups: key.groups().iter().map(|g| g.to_string()).collect(),
            qr_payload: key.qr_payload().to_string(),
        })
    }
}

fn summary(entry: keyshoal_core::Entry) -> LoginSummary {
    LoginSummary {
        id: entry.id,
        title: entry.title,
        origin: entry.origin,
        username: entry.username,
        conflict: entry.conflict,
        stamp: entry.stamp,
    }
}

fn fields(login: LoginInput) -> LoginFields {
    LoginFields {
        title: login.title,
        origin: login.origin,
        username: login.username,
        password: Zeroizing::new(login.password),
    }
}

/// One vault directory on this device.
#[derive(uniffi::Object)]
pub struct Keyshoal {
    inner: Arc<Mutex<Inner>>,
    #[cfg(test)]
    kdf_pause: Mutex<Option<kdf_tests::KdfPause>>,
    #[cfg(feature = "lan")]
    lan: Mutex<Option<keyshoal_net::Lan>>,
    /// The app called `lan_start` and not `lan_stop`.
    #[cfg(feature = "lan")]
    lan_wanted: std::sync::atomic::AtomicBool,
    /// A transport is running (the `lan` slot is full).
    #[cfg(feature = "lan")]
    lan_active: std::sync::atomic::AtomicBool,
    /// The DNS-SD instance name, kept for the life of this object so that a
    /// pause and resume looks like the same peer to the others.
    #[cfg(feature = "lan")]
    lan_instance: String,
    /// The background thread stopping the previous transport, if any.
    #[cfg(feature = "lan")]
    lan_stopping: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Keyshoal {
    fn lock_inner(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    // Lock order: `lan` before `inner`, never the other way round. The LAN
    // threads call back into `inner` (events and sync sessions), so `inner`
    // is never held while `lan` is taken, and a `Lan` is stopped with
    // neither lock held.

    fn changed(&self) {
        #[cfg(feature = "lan")]
        if let Some(lan) = self.lan.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            lan.sync_now();
        }
    }

    /// Starts the LAN transport if the app asked for it. Called after any unlock.
    fn after_open(&self) {
        #[cfg(feature = "lan")]
        if self.lan_wanted.load(std::sync::atomic::Ordering::Relaxed) {
            let _ = self.lan_up();
        }
    }

    /// Stops the LAN transport, if running, with no lock held while it stops.
    /// Stops the LAN transport, if running, without blocking the caller:
    /// unregistering from DNS-SD and joining its threads can take a couple
    /// of seconds, so that happens on a background thread. A stopping
    /// transport answers nothing, because its host finds no open vault or a
    /// newer generation.
    fn lan_down(&self) {
        #[cfg(feature = "lan")]
        {
            let running = self.lan.lock().unwrap_or_else(|p| p.into_inner()).take();
            self.lan_active
                .store(false, std::sync::atomic::Ordering::Relaxed);
            if let Some(lan) = running {
                self.lock_inner().lan_neighbors = 0;
                // If no thread can be made, the closure and the `Lan` in it are
                // dropped here, and dropping a `Lan` stops it.
                if let Ok(handle) = std::thread::Builder::new()
                    .name("keyshoal-lan-stop".into())
                    .spawn(move || lan.stop())
                {
                    *self.lan_stopping.lock().unwrap_or_else(|p| p.into_inner()) = Some(handle);
                }
            }
        }
    }

    #[cfg(feature = "lan")]
    fn lan_up(&self) -> Result<()> {
        let mut slot = self.lan.lock().unwrap_or_else(|p| p.into_inner());
        if slot.is_some() {
            return Ok(());
        }
        // The new transport re-uses the instance name, so let the old one
        // finish sending its DNS-SD goodbye first. The stopping thread takes
        // only `inner`, so waiting while holding `lan` keeps the lock order.
        let stopping = self
            .lan_stopping
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        if let Some(handle) = stopping {
            let _ = handle.join();
        }
        // Lan::start reports `Started` to the host, which takes `inner`:
        // allowed, because `lan` comes first in the lock order. Events from an
        // older transport that is still stopping carry an older generation.
        let generation = {
            let mut inner = self.lock_inner();
            inner.lan_generation += 1;
            inner.lan_generation
        };
        match keyshoal_net::Lan::start(
            Arc::new(lan::Host(Arc::downgrade(&self.inner), generation)),
            keyshoal_net::LanOptions {
                instance: Some(self.lan_instance.clone()),
                ..Default::default()
            },
        ) {
            Ok(started) => {
                *slot = Some(started);
                self.lan_active
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                Ok(())
            }
            Err(error) => {
                drop(slot);
                self.lock_inner().lan_unavailable = true;
                Err(KeyshoalError::Sync(format!(
                    "Nearby sync is unavailable: {error}"
                )))
            }
        }
    }
}

#[uniffi::export]
impl Keyshoal {
    /// Opens a vault directory (an absolute path), creating it if needed.
    /// iOS: pass a directory inside Application Support with complete file
    /// protection. Windows: a directory inside Local AppData.
    #[uniffi::constructor]
    pub fn new(data_dir: String) -> Result<Arc<Self>> {
        let files = Files::open(&data_dir)?;
        Ok(Arc::new(Self {
            inner: Arc::new(Mutex::new(Inner {
                files,
                session: None,
                epoch: 0,
                revision: 0,
                peers: BTreeMap::new(),
                last_sync_ms: None,
                passphrase_from_sync: false,
                lan_unavailable: false,
                #[cfg(feature = "lan")]
                lan_generation: 0,
                lan_neighbors: 0,
                chrome_budget: fill::Budget::default(),
                chrome_added: Vec::new(),
            })),
            #[cfg(test)]
            kdf_pause: Mutex::new(None),
            #[cfg(feature = "lan")]
            lan: Mutex::new(None),
            #[cfg(feature = "lan")]
            lan_wanted: std::sync::atomic::AtomicBool::new(false),
            #[cfg(feature = "lan")]
            lan_active: std::sync::atomic::AtomicBool::new(false),
            #[cfg(feature = "lan")]
            lan_instance: keyshoal_net::instance_name(),
            #[cfg(feature = "lan")]
            lan_stopping: Mutex::new(None),
        }))
    }

    pub fn state(&self) -> VaultState {
        let inner = self.lock_inner();
        if inner.session.is_some() {
            VaultState::Unlocked
        } else if inner.files.exists() {
            VaultState::Locked
        } else {
            VaultState::NoVault
        }
    }

    // --- Vault lifecycle -------------------------------------------------

    /// Creates a vault and unlocks it. Show the returned Emergency Kit, then
    /// run the save check (`kit_check_positions`, `check_kit_groups`).
    pub fn create(&self, passphrase: String, vault_name: String) -> Result<EmergencyKit> {
        let passphrase = Zeroizing::new(passphrase);
        let epoch = {
            let inner = self.lock_inner();
            if inner.files.exists() {
                return Err(KeyshoalError::VaultExists);
            }
            inner.epoch
        };
        // The KDF runs without the lock, so state(), lock() and sync_status()
        // answer at once meanwhile.
        #[cfg(test)]
        self.pause_before_kdf();
        let session = keyring::create(&mut OsRandom, &passphrase, &vault_name, now_ms())?;
        let mut inner = self.lock_inner();
        inner.still(epoch)?;
        if inner.files.exists() {
            return Err(KeyshoalError::VaultExists);
        }
        inner
            .files
            .write_new_vault(&session.store_bytes(), &session.key_file_bytes())?;
        inner.opened(session);
        let kit = inner.kit();
        drop(inner);
        self.after_open();
        kit
    }

    /// Unlocks with the passphrase alone. The KDF runs without blocking the
    /// other calls; a `lock()` or `delete_vault()` meanwhile wins, and this
    /// call then fails with `Locked`.
    pub fn unlock(&self, passphrase: String) -> Result<()> {
        let passphrase = Zeroizing::new(passphrase);
        let (store, keys, epoch) = {
            let inner = self.lock_inner();
            let (Some(store), Some(keys)) = (inner.files.read_store()?, inner.files.read_keys()?)
            else {
                return Err(if inner.files.exists() {
                    KeyshoalError::Damaged(
                        "This device's vault is incomplete. Delete it and join again.".into(),
                    )
                } else {
                    KeyshoalError::NoVault
                });
            };
            (store, keys, inner.epoch)
        };
        #[cfg(test)]
        self.pause_before_kdf();
        let mut session = keyring::unlock(&store, &keys, &passphrase)?;
        let adopted = session.reconcile();
        let mut inner = self.lock_inner();
        inner.still(epoch)?;
        // Taking a newer synced passphrase never blocks the unlock. If the
        // key file cannot be written now, the next unlock tries again.
        if adopted {
            let _ = inner.files.write_keys(&session.key_file_bytes());
        }
        inner.opened(session);
        drop(inner);
        self.after_open();
        Ok(())
    }

    /// Joins a vault from another device's setup code and the vault's passphrase.
    /// The logins arrive with the first sync.
    pub fn join(&self, setup_code: String, passphrase: String) -> Result<()> {
        let passphrase = Zeroizing::new(passphrase);
        let epoch = {
            let inner = self.lock_inner();
            if inner.files.exists() {
                return Err(KeyshoalError::VaultExists);
            }
            inner.epoch
        };
        let session = keyring::join(&mut OsRandom, &setup_code, &passphrase)?;
        let mut inner = self.lock_inner();
        inner.still(epoch)?;
        if inner.files.exists() {
            return Err(KeyshoalError::VaultExists);
        }
        inner
            .files
            .write_new_vault(&session.store_bytes(), &session.key_file_bytes())?;
        inner.opened(session);
        drop(inner);
        self.after_open();
        Ok(())
    }

    /// Forgot passphrase: the recovery key and a new passphrase. It stays the
    /// same vault; the new passphrase reaches the other devices by sync.
    pub fn recover(&self, recovery_key: String, new_passphrase: String) -> Result<()> {
        let (recovery_key, new_passphrase) =
            (Zeroizing::new(recovery_key), Zeroizing::new(new_passphrase));
        let (store, keys, epoch) = {
            let inner = self.lock_inner();
            let (Some(store), Some(keys)) = (inner.files.read_store()?, inner.files.read_keys()?)
            else {
                return Err(KeyshoalError::NoVault);
            };
            (store, keys, inner.epoch)
        };
        let session = keyring::recover(
            &mut OsRandom,
            &store,
            &keys,
            &recovery_key,
            &new_passphrase,
            now_ms(),
        )?;
        let mut inner = self.lock_inner();
        inner.still(epoch)?;
        inner
            .files
            .write_same_vault(&session.store_bytes(), Some(&session.key_file_bytes()))?;
        inner.opened(session);
        drop(inner);
        self.after_open();
        self.changed();
        Ok(())
    }

    /// Forgets the keys in memory. LAN sync stops advertising until the next
    /// unlock, and restarts then if `lan_start` was called. It never waits
    /// for a KDF: an unlock still running is cancelled.
    pub fn lock(&self) {
        // Drop (and so zeroize) the keys first: from here on no fill or sync
        // is answered. LAN then stops in the background.
        {
            let mut inner = self.lock_inner();
            inner.session = None;
            inner.epoch += 1;
            inner.peers.clear();
            inner.revision += 1;
            inner.chrome_added.clear();
        }
        self.lan_down();
    }

    /// Locks and removes this device's vault file and key file.
    pub fn delete_vault(&self) -> Result<()> {
        // One lock for both steps, so no unlock or sync can write in between.
        // The keys are dropped before LAN stops, in the background.
        let deleted = {
            let mut inner = self.lock_inner();
            inner.session = None;
            inner.epoch += 1;
            inner.peers.clear();
            inner.revision += 1;
            inner.files.delete()
        };
        self.lan_down();
        Ok(deleted?)
    }

    /// Changes the passphrase. It syncs, so every device keeps one passphrase.
    /// The KDF runs without blocking the other calls; sync may continue
    /// meanwhile, and the change applies to the vault as it is by then.
    pub fn change_passphrase(&self, current: String, new: String) -> Result<()> {
        let (current, new) = (Zeroizing::new(current), Zeroizing::new(new));
        let (mut snapshot, epoch) = {
            let mut inner = self.lock_inner();
            let epoch = inner.epoch;
            (inner.session()?.clone(), epoch)
        };
        #[cfg(test)]
        self.pause_before_kdf();
        snapshot.check_passphrase(&current)?;
        // A newer passphrase value can arrive by sync during the KDF; then the
        // change is sealed again after it, so it still replaces every value.
        for _ in 0..3 {
            let change = snapshot.seal_passphrase(&mut OsRandom, &new, now_ms())?;
            let mut inner = self.lock_inner();
            inner.still(epoch)?;
            let mut next = inner.session()?.clone();
            if !next.apply_passphrase(&mut OsRandom, &change)? {
                snapshot = next;
                continue;
            }
            inner
                .files
                .write_same_vault(&next.store_bytes(), Some(&next.key_file_bytes()))?;
            inner.session = Some(next);
            inner.passphrase_from_sync = false;
            for peer in inner.peers.values_mut() {
                peer.matched = false;
            }
            drop(inner);
            self.changed();
            return Ok(());
        }
        Err(KeyshoalError::Conflict(
            "The passphrase changed on another device meanwhile. Try again.".into(),
        ))
    }

    /// Lost or leaked Emergency Kit, or a lost device: a new vault with a new
    /// root key and recovery key holds the current logins. Other devices must
    /// delete their vault and join again. Shows the new kit. The KDF runs
    /// without blocking the other calls; the logins are copied afterwards,
    /// so one saved or synced meanwhile is moved too.
    pub fn rotate_recovery_key(&self, passphrase: String) -> Result<RotationResult> {
        let passphrase = Zeroizing::new(passphrase);
        let (snapshot, epoch) = {
            let mut inner = self.lock_inner();
            let epoch = inner.epoch;
            (inner.session()?.clone(), epoch)
        };
        let mut fresh = snapshot.rotate_prepare(&mut OsRandom, &passphrase, now_ms())?;
        drop(snapshot);
        let mut inner = self.lock_inner();
        inner.still(epoch)?;
        let moved = inner
            .session()?
            .move_logins_into(&mut fresh, &mut OsRandom, now_ms())?;
        inner
            .files
            .write_new_vault(&fresh.store_bytes(), &fresh.key_file_bytes())?;
        inner.opened(fresh);
        let kit = inner.kit()?;
        drop(inner);
        self.lan_down();
        self.after_open();
        Ok(RotationResult {
            moved: moved as u32,
            kit,
        })
    }

    // --- Emergency Kit and setup codes ------------------------------------

    /// The Emergency Kit of the unlocked vault.
    pub fn emergency_kit(&self) -> Result<EmergencyKit> {
        self.lock_inner().kit()
    }

    /// Two distinct random group positions (0–13) for the save check.
    pub fn kit_check_positions(&self) -> Result<Vec<u32>> {
        Ok(keyring::check_positions(&mut OsRandom)?
            .iter()
            .map(|&p| p as u32)
            .collect())
    }

    /// True when each typed group matches the recovery key at its position.
    pub fn check_kit_groups(&self, positions: Vec<u32>, typed: Vec<String>) -> Result<bool> {
        let mut inner = self.lock_inner();
        let session = inner.session()?;
        if positions.len() != typed.len() {
            return Ok(false);
        }
        let answers: Vec<(usize, &str)> = positions
            .iter()
            .zip(&typed)
            .map(|(&p, t)| (p as usize, t.as_str()))
            .collect();
        Ok(session.recovery_key().check_groups(&answers))
    }

    /// A setup code for a new device. It holds the root key sealed under the
    /// passphrase, so treat it as secret; it never holds the recovery key.
    pub fn setup_code(&self) -> Result<String> {
        Ok(self.lock_inner().session()?.setup_code())
    }

    pub fn passphrase_status(&self) -> Result<PassphraseStatus> {
        let mut inner = self.lock_inner();
        let from_sync = inner.passphrase_from_sync;
        let status = inner.session()?.passphrase_status();
        Ok(PassphraseStatus {
            changed_at_ms: status.changed_at_ms,
            superseded_ms: status.superseded,
            invalid_changes: status.invalid as u32,
            updated_from_sync: from_sync,
        })
    }

    // --- Logins -----------------------------------------------------------

    /// Every visible login, sorted by title.
    pub fn list(&self) -> Result<Vec<LoginSummary>> {
        Ok(self
            .lock_inner()
            .session()?
            .replica
            .catalogue()?
            .into_iter()
            .map(summary)
            .collect())
    }

    /// Logins whose title, origin or username contains the query, ignoring case.
    pub fn search(&self, query: String) -> Result<Vec<LoginSummary>> {
        Ok(self
            .lock_inner()
            .session()?
            .replica
            .search(&query)?
            .into_iter()
            .map(summary)
            .collect())
    }

    /// The current versions of a login: one, or several when it is in conflict.
    pub fn versions(&self, id: String) -> Result<Vec<LoginVersion>> {
        let mut inner = self.lock_inner();
        Ok(inner
            .session()?
            .replica
            .variants(&id)?
            .into_iter()
            .map(|v| match v.catalogue {
                Some(c) => LoginVersion {
                    version: v.version,
                    deleted: false,
                    title: c.title,
                    origin: c.origin,
                    username: c.username,
                },
                None => LoginVersion {
                    version: v.version,
                    deleted: true,
                    title: String::new(),
                    origin: String::new(),
                    username: String::new(),
                },
            })
            .collect())
    }

    /// Opens a password. Pass `version` to read one side of a conflict.
    pub fn reveal(&self, id: String, version: Option<String>) -> Result<String> {
        Ok(self
            .lock_inner()
            .session()?
            .replica
            .reveal(&id, version.as_deref())?
            .to_string())
    }

    /// The passwords a login replaced, newest first: at most five. Pass
    /// `version` to read one side of a conflict. Like `reveal`, it returns
    /// passwords.
    pub fn password_history(
        &self,
        id: String,
        version: Option<String>,
    ) -> Result<Vec<PastPassword>> {
        Ok(self
            .lock_inner()
            .session()?
            .replica
            .history(&id, version.as_deref())?
            .into_iter()
            .map(|past| PastPassword {
                password: past.password.to_string(),
                replaced_at_ms: past.replaced_at_ms,
            })
            .collect())
    }

    /// Saves a new login (`id` = None) or a new version of one. Returns its ID.
    /// A changed password goes into the login's history.
    pub fn save(&self, login: LoginInput, id: Option<String>) -> Result<String> {
        let login = fields(login);
        let mut saved = String::new();
        self.lock_inner().commit(|s| {
            saved = s
                .replica
                .save_at(&mut OsRandom, &login, id.as_deref(), now_ms())?;
            Ok(())
        })?;
        self.changed();
        Ok(saved)
    }

    pub fn delete_login(&self, id: String) -> Result<()> {
        self.lock_inner().commit(|s| Ok(s.replica.delete(&id)?))?;
        self.changed();
        Ok(())
    }

    /// Keeps one version of a conflicted login, which may be its deletion.
    pub fn resolve_conflict(&self, id: String, version: String, stamp: String) -> Result<()> {
        self.lock_inner().commit(|s| {
            Ok(s.replica
                .resolve_at(&mut OsRandom, &id, &version, &stamp, now_ms())?)
        })?;
        self.changed();
        Ok(())
    }

    /// Answers one Chrome native-host request (JSON in, JSON out), with the
    /// rules in `docs/spec.md`. Works while locked: it answers with an error.
    /// A `create`, `update` or `learn` is saved like any change and syncs; a
    /// login it adds or changes shows up in `take_chrome_notices`.
    pub fn fill_answer(&self, request_json: String) -> String {
        let now = now_ms();
        let mut guard = self.lock_inner();
        let inner = &mut *guard;
        let write = match fill::answer_json(
            inner.session.as_ref().map(|s| &s.replica),
            &request_json,
            &mut inner.chrome_budget,
            now,
        ) {
            fill::Answer::Reply(reply) => return reply.to_string(),
            fill::Answer::Write(write) => write,
        };
        let mut outcome = None;
        let saved = inner.commit(|s| {
            outcome = Some(write.apply(&mut s.replica, &mut OsRandom, now)?);
            Ok(())
        });
        let (reply, written) = match (saved, outcome) {
            (Ok(()), Some(outcome)) => outcome,
            (Err(error), _) => return fill::error_json(&error.to_string()),
            (Ok(()), None) => unreachable!("commit ran the change"),
        };
        if let Some(notice) = written.notice() {
            inner.chrome_added.push(notice);
        }
        drop(guard);
        self.changed();
        reply.to_string()
    }

    /// What Chrome added or changed since the last call, oldest first, as
    /// messages to show as they are ("Chrome added “…”.", "Chrome changed the
    /// password of “…”."). Show each one, so no change from the browser goes
    /// unseen.
    pub fn take_chrome_notices(&self) -> Vec<String> {
        std::mem::take(&mut self.lock_inner().chrome_added)
    }

    /// Whether Chrome may add logins and form memory. A vault setting that
    /// syncs; on unless turned off.
    pub fn chrome_writes_allowed(&self) -> Result<bool> {
        Ok(self.lock_inner().session()?.replica.chrome_writes_allowed())
    }

    pub fn set_chrome_writes_allowed(&self, allowed: bool) -> Result<()> {
        self.lock_inner().commit(|s| {
            Ok(s.replica
                .set_chrome_writes_allowed(&mut OsRandom, allowed, now_ms())?)
        })?;
        self.changed();
        Ok(())
    }

    /// The owner's identity: a vault setting that syncs. Empty fields when
    /// none is set.
    pub fn identity(&self) -> Result<Identity> {
        let identity = self.lock_inner().session()?.replica.identity();
        Ok(Identity {
            given_name: identity.given,
            family_name: identity.family,
            email: identity.email,
        })
    }

    /// Saves the owner's identity. Each field is trimmed; a name has at most
    /// 128 characters and the email, when set, looks like `name@example.com`.
    /// Saving the same values writes nothing. All empty clears it.
    pub fn set_identity(&self, identity: Identity) -> Result<()> {
        let identity =
            CoreIdentity::new(&identity.given_name, &identity.family_name, &identity.email)?;
        let mut inner = self.lock_inner();
        let current = inner.session()?.replica.identity();
        if current.updated(identity.clone()) == current {
            return Ok(());
        }
        inner.commit(|s| {
            s.replica.set_identity(&mut OsRandom, identity, now_ms())?;
            Ok(())
        })?;
        drop(inner);
        self.changed();
        Ok(())
    }

    // --- Sync ---------------------------------------------------------------

    /// Starts an exchange with a peer. `peer` is any stable label for it,
    /// such as its DNS-SD instance name; status counts peers by label.
    /// Send `next_packet()` and feed replies to `receive()` until finished.
    pub fn sync_initiate(&self, peer: String) -> Result<Arc<SyncSession>> {
        let mut inner = self.lock_inner();
        let session = CoreSyncSession::initiate(&inner.session()?.replica, &mut OsRandom)?;
        Ok(Arc::new(SyncSession {
            driver: Mutex::new(Driver {
                inner: Arc::downgrade(&self.inner),
                session,
                peer: Some(peer),
            }),
        }))
    }

    /// Answers an incoming connection: feed it the first packet.
    pub fn sync_respond(&self) -> Result<Arc<SyncSession>> {
        let mut inner = self.lock_inner();
        let session = CoreSyncSession::respond(&inner.session()?.replica);
        Ok(Arc::new(SyncSession {
            driver: Mutex::new(Driver {
                inner: Arc::downgrade(&self.inner),
                session,
                peer: None,
            }),
        }))
    }

    pub fn sync_status(&self) -> SyncStatus {
        let inner = self.lock_inner();
        let recent: Vec<&PeerState> = inner
            .peers
            .values()
            .filter(|p| p.seen.elapsed() < PEER_WINDOW)
            .collect();
        let matched = recent.iter().filter(|p| p.matched).count() as u32;
        let peers = recent.len() as u32;
        // An atomic, not the `lan` mutex: taking `lan` here would invert the lock order.
        #[cfg(feature = "lan")]
        let lan_running = self.lan_active.load(std::sync::atomic::Ordering::Relaxed);
        #[cfg(not(feature = "lan"))]
        let lan_running = false;
        let mode = if inner.session.is_none() {
            SyncMode::Paused
        } else if inner.lan_unavailable {
            SyncMode::Unavailable
        } else if peers == 0 {
            SyncMode::Offline
        } else if matched == peers {
            SyncMode::Synced
        } else {
            SyncMode::Pending
        };
        SyncStatus {
            mode,
            peers,
            matched,
            last_sync_ms: inner.last_sync_ms,
            revision: inner.revision,
            lan_running,
            lan_neighbors: inner.lan_neighbors,
        }
    }
}

// ---------------------------------------------------------------------------
// Sync sessions

struct Driver {
    inner: Weak<Mutex<Inner>>,
    session: CoreSyncSession,
    /// Set for an initiator: the peer whose status this exchange updates.
    peer: Option<String>,
}

impl Driver {
    /// One step, all or nothing: the merge, the key file update and the
    /// write happen on a copy, which replaces the open session only once the
    /// files are written. Any error leaves memory and disk as they were.
    fn receive(&mut self, packet: &[u8]) -> Result<()> {
        let inner = self.inner.upgrade().ok_or(KeyshoalError::Locked)?;
        let mut inner = inner.lock().unwrap_or_else(|p| p.into_inner());
        let mut next = inner.session()?.clone();
        let Some(outcome) = self
            .session
            .receive(&mut next.replica, packet, &mut OsRandom)?
        else {
            return Ok(());
        };
        if outcome.added > 0 {
            let adopted = next.reconcile();
            let keys = adopted.then(|| next.key_file_bytes());
            inner
                .files
                .write_same_vault(&next.store_bytes(), keys.as_deref())?;
            inner.session = Some(next);
            inner.revision += 1;
            inner.passphrase_from_sync |= adopted;
        }
        if let Some(peer) = &self.peer {
            if outcome.matched {
                inner.last_sync_ms = Some(now_ms());
            }
            inner.peers.insert(
                peer.clone(),
                PeerState {
                    seen: Instant::now(),
                    matched: outcome.matched,
                },
            );
        }
        Ok(())
    }
}

/// One side of one sync exchange. Transport-agnostic: the app moves the bytes.
#[derive(uniffi::Object)]
pub struct SyncSession {
    driver: Mutex<Driver>,
}

#[uniffi::export]
impl SyncSession {
    /// The next packet to send, if any. Frame each with a 4-byte big-endian length on TCP.
    pub fn next_packet(&self) -> Option<Vec<u8>> {
        self.driver
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .session
            .poll_transmit()
    }

    /// The peer's next packet. Any error ends the session.
    pub fn receive(&self, packet: Vec<u8>) -> Result<()> {
        self.driver
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .receive(&packet)
    }

    /// Refuse a frame from the peer larger than this before reading it.
    pub fn max_incoming(&self) -> u64 {
        self.driver
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .session
            .max_incoming() as u64
    }

    pub fn is_finished(&self) -> bool {
        self.driver
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .session
            .is_finished()
    }
}

// ---------------------------------------------------------------------------
// Desktop LAN transport

#[cfg(feature = "lan")]
mod lan {
    use super::*;
    use keyshoal_net::{LanEvent, PeerHost, PeerSession};

    /// The vault state, and the generation of the transport this host serves.
    pub(super) struct Host(pub Weak<Mutex<Inner>>, pub u64);

    struct Peer(Driver);

    impl PeerSession for Peer {
        fn poll_transmit(&mut self) -> Option<Vec<u8>> {
            self.0.session.poll_transmit()
        }
        fn receive(&mut self, packet: &[u8]) -> Result<(), String> {
            self.0.receive(packet).map_err(|e| e.to_string())
        }
        fn is_finished(&self) -> bool {
            self.0.session.is_finished()
        }
        fn max_incoming(&self) -> usize {
            self.0.session.max_incoming()
        }
    }

    impl PeerHost for Host {
        fn initiate(&self, peer: &str) -> Option<Box<dyn PeerSession>> {
            let inner = self.0.upgrade()?;
            let guard = inner.lock().ok()?;
            if guard.lan_generation != self.1 {
                return None;
            }
            let session =
                CoreSyncSession::initiate(&guard.session.as_ref()?.replica, &mut OsRandom).ok()?;
            Some(Box::new(Peer(Driver {
                inner: self.0.clone(),
                session,
                peer: Some(peer.to_owned()),
            })))
        }
        fn respond(&self) -> Option<Box<dyn PeerSession>> {
            let inner = self.0.upgrade()?;
            let guard = inner.lock().ok()?;
            if guard.lan_generation != self.1 {
                return None;
            }
            let session = CoreSyncSession::respond(&guard.session.as_ref()?.replica);
            Some(Box::new(Peer(Driver {
                inner: self.0.clone(),
                session,
                peer: None,
            })))
        }
        fn event(&self, event: LanEvent) {
            let Some(inner) = self.0.upgrade() else {
                return;
            };
            let mut inner = inner.lock().unwrap_or_else(|p| p.into_inner());
            if inner.lan_generation != self.1 {
                return; // An older transport that is still stopping.
            }
            match event {
                LanEvent::Started { .. } => inner.lan_unavailable = false,
                LanEvent::Stopped => inner.lan_neighbors = 0,
                LanEvent::Unavailable(_) => inner.lan_unavailable = true,
                LanEvent::Neighbors(n) => inner.lan_neighbors = n as u32,
            }
        }
    }
}

#[cfg(feature = "lan")]
#[uniffi::export]
impl Keyshoal {
    /// Starts LAN sync: listen, advertise `_keyshoal-v3._tcp`, and sync with
    /// neighbours every 2.8 seconds. It runs only while the vault is
    /// unlocked: called while locked, it starts at the next unlock, and lock
    /// stops it until then. Desktop builds only.
    pub fn lan_start(&self) -> Result<()> {
        self.lan_wanted
            .store(true, std::sync::atomic::Ordering::Relaxed);
        if self.state() != VaultState::Unlocked {
            return Ok(());
        }
        self.lan_up()
    }

    /// Syncs with the LAN neighbours now instead of at the next tick, for a
    /// "Sync now" button. Does nothing when the LAN transport is not running.
    pub fn lan_sync_now(&self) {
        self.changed();
    }

    pub fn lan_stop(&self) {
        self.lan_wanted
            .store(false, std::sync::atomic::Ordering::Relaxed);
        self.lan_down();
        self.lock_inner().lan_unavailable = false;
    }
}
