//! Keyshoal's shared core: the vault format, device key file, replica journal,
//! merge, sync protocol, setup codes, password generator, the owner's identity
//! and Chrome fill rules.
//!
//! The crate has no I/O of its own. Callers pass bytes in and get bytes out,
//! and supply randomness through [`Random`]. See `docs/spec.md` for the formats.
#![forbid(unsafe_code)]

pub mod base32;
pub mod crypto;
mod error;
pub mod fill;
pub mod identity;
pub mod journal;
pub mod keyring;
pub mod keys;
pub mod limits;
pub mod password;
mod random;
pub mod record;
pub mod replica;
pub mod secrets;
pub mod sync;

pub use error::Error;
pub use identity::Identity;
pub use keyring::{RecoveryKey, Session};
pub use random::{OsRandom, Random};
pub use replica::{Entry, Replica, Variant};
pub use secrets::{Passphrase, RootKey};

pub type Result<T, E = Error> = core::result::Result<T, E>;
