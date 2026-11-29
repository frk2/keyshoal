use crate::{Error, Result};

/// A source of secure random bytes. Production code uses [`OsRandom`]; tests
/// and the spec's test vectors pass a scripted source.
pub trait Random {
    fn fill(&mut self, out: &mut [u8]) -> Result<()>;
}

/// The operating system's CSPRNG, through `getrandom`.
#[derive(Debug, Default, Clone, Copy)]
pub struct OsRandom;

impl Random for OsRandom {
    fn fill(&mut self, out: &mut [u8]) -> Result<()> {
        getrandom::fill(out).map_err(|_| Error::Random)
    }
}

pub(crate) fn array<const N: usize>(rng: &mut dyn Random) -> Result<[u8; N]> {
    let mut out = [0u8; N];
    rng.fill(&mut out)?;
    Ok(out)
}
