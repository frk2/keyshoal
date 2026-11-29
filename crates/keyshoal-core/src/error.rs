/// Errors carry a short message that an app can show as it is.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The caller's input breaks a rule, such as a short passphrase.
    #[error("{0}")]
    Input(&'static str),
    /// The passphrase does not open this device's key file.
    #[error("Wrong passphrase.")]
    WrongPassphrase,
    /// The recovery key does not open this device's key file.
    #[error("Wrong recovery key.")]
    WrongRecoveryKey,
    /// A file, record or packet is malformed or fails authentication.
    #[error("{0}")]
    Damaged(&'static str),
    /// The login or version does not exist (any more).
    #[error("That login no longer exists.")]
    NotFound,
    /// The login has competing versions, or they changed while the user chose.
    #[error("{0}")]
    Conflict(&'static str),
    /// A size or count limit from `limits` was reached.
    #[error("{0}")]
    Limit(&'static str),
    /// The operating system's random source failed.
    #[error("Secure randomness unavailable.")]
    Random,
    /// A sync packet arrived out of order or for another vault.
    #[error("{0}")]
    Protocol(&'static str),
}
