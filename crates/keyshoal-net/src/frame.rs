use std::io::{self, Read, Write};

/// Smallest frame body: a sealed packet's nonce and tag.
pub const MIN_FRAME: usize = 40;

/// Writes `u32 big-endian length ‖ packet`.
pub fn write_frame(out: &mut impl Write, packet: &[u8]) -> io::Result<()> {
    let len = u32::try_from(packet.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "Oversized peer frame."))?;
    let mut frame = Vec::with_capacity(4 + packet.len());
    frame.extend_from_slice(&len.to_be_bytes());
    frame.extend_from_slice(packet);
    out.write_all(&frame)?;
    out.flush()
}

/// Reads one frame of `MIN_FRAME..=limit` bytes. The length is checked
/// before any body byte is read or allocated.
pub fn read_frame(input: &mut impl Read, limit: usize) -> io::Result<Vec<u8>> {
    let mut header = [0u8; 4];
    input.read_exact(&mut header)?;
    let len = u32::from_be_bytes(header) as usize;
    if !(MIN_FRAME..=limit).contains(&len) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid peer frame.",
        ));
    }
    let mut body = vec![0u8; len];
    input.read_exact(&mut body)?;
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_and_bad_lengths_fail_early() {
        let mut wire = Vec::new();
        write_frame(&mut wire, &[7u8; 64]).unwrap();
        assert_eq!(&wire[..4], &[0, 0, 0, 64]);
        assert_eq!(read_frame(&mut wire.as_slice(), 64).unwrap(), vec![7u8; 64]);
        assert!(read_frame(&mut wire.as_slice(), 63).is_err());
        let mut short = Vec::new();
        write_frame(&mut short, &[1u8; 39]).unwrap();
        assert!(read_frame(&mut short.as_slice(), 1000).is_err());
        // A header claiming 4 GiB is refused without allocating.
        assert!(read_frame(&mut [0xffu8, 0xff, 0xff, 0xff].as_slice(), 1 << 20).is_err());
        assert!(read_frame(&mut wire[..30].as_ref(), 64).is_err());
    }
}
