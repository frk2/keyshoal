//! Fixed format limits. Every parser enforces them before it allocates.

/// Largest store file, and largest event list in any packet.
pub const MAX_JOURNAL: usize = 8 * 1024 * 1024;
/// Most events (versions and deletions, across all logins) in one replica.
pub const MAX_EVENTS: usize = 8192;
/// Most parents of one event, and most competing versions of one login.
pub const MAX_PARENTS: usize = 256;
/// Largest single sealed catalogue or password box.
pub const MAX_BOX: usize = 16 * 1024;
/// Most logins visible at once.
pub const MAX_LOGINS: usize = 4096;
pub const MAX_TITLE_CHARS: usize = 128;
pub const MAX_USERNAME_CHARS: usize = 512;
pub const MAX_PASSWORD_CHARS: usize = 1024;
pub const MAX_ORIGIN_BYTES: usize = 2048;
pub const MIN_PASSPHRASE_CHARS: usize = 10;
pub const MAX_PASSPHRASE_CHARS: usize = 1024;
pub const MIN_GENERATED: usize = 20;
pub const MAX_GENERATED: usize = 128;
pub const DEFAULT_GENERATED: usize = 28;
