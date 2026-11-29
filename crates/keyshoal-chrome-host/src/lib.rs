//! Keyshoal's Chrome native-messaging relay, `keyshoal-chrome-host`.
//!
//! Chrome starts it for each message from the extension. It reads one framed
//! request, passes it to the running Keyshoal app, and writes the app's reply
//! back, without parsing, logging or keeping either. `docs/spec.md`
//! ("Chrome native-messaging relay") describes the protocol and its rules.
//!
//! - [`frame`]: the framing, limits and origin check both platforms share.
//! - `unix`: the relay to the GTK app's Unix socket.
//! - `windows`: the relay, the per-user pipe broker the WinUI app starts, and
//!   the vault folder checks (`--private-directory`, `--check-vault`).
//! - [`acl`]: the Windows vault ACL rules as data.
//!
//! Unsafe code lives only in `windows/sys.rs`.
#![cfg_attr(not(windows), forbid(unsafe_code))]

pub mod acl;
pub mod frame;
#[cfg(unix)]
pub mod unix;
#[cfg(windows)]
pub mod windows;
