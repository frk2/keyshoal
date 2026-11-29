//! The vault keys derived from the root key. The key hierarchy above the root
//! key (how a device unwraps it) lives in `keyring`.

use core::fmt;

use crate::{
    crypto::{Key, hkdf, label},
    secrets::RootKey,
};

pub type VaultId = [u8; 16];

/// `HKDF-SHA-256(ikm = root key, salt = vault ID, info = keyshoal/v3/key/<name>)`.
pub struct VaultKeys {
    vault_id: VaultId,
    /// Seals the title, origin and username of each login.
    pub(crate) catalogue: Key,
    /// Seals each password.
    pub(crate) password: Key,
    /// Authenticates each journal event.
    pub(crate) event: Key,
    /// Authenticates the whole store file.
    pub(crate) store: Key,
    /// Encrypts sync packets.
    pub(crate) sync: Key,
    /// Seals vault settings, such as the synced passphrase wrap.
    pub(crate) setting: Key,
}

impl VaultKeys {
    pub fn derive(root: &RootKey, vault_id: VaultId) -> Self {
        let key = |name: &str| hkdf(root.expose(), &vault_id, &label(&format!("key/{name}")));
        Self {
            vault_id,
            catalogue: key("catalogue"),
            password: key("password"),
            event: key("event"),
            store: key("store"),
            sync: key("sync"),
            setting: key("setting"),
        }
    }

    pub fn vault_id(&self) -> &VaultId {
        &self.vault_id
    }

    /// Every derived key by name, for test vectors.
    pub fn expose_for_vectors(&self) -> [(&'static str, &[u8; 32]); 6] {
        [
            ("catalogue", &self.catalogue),
            ("password", &self.password),
            ("event", &self.event),
            ("store", &self.store),
            ("sync", &self.sync),
            ("setting", &self.setting),
        ]
    }
}

impl fmt::Debug for VaultKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VaultKeys")
            .field("vault_id", &crate::crypto::hex(&self.vault_id))
            .finish_non_exhaustive()
    }
}
