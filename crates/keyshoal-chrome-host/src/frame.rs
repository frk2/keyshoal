//! The framing and the checks the relay does the same way on every platform.
//!
//! A frame is a 4-byte little-endian length and then that many bytes. Chrome
//! frames native messages this way, and the relay uses the same framing to
//! the app. A request is 2 to 4096 bytes and a reply 2 to 512 KiB. The relay
//! never parses or logs what is inside.

use std::ffi::OsStr;
use std::io::{self, Read, Write};

use zeroize::Zeroizing;

/// The largest request the extension may send.
pub const MAX_REQUEST: u32 = 4096;
/// The largest reply the app may send.
pub const MAX_REPLY: u32 = 512 * 1024;
/// The shortest frame body either way (`{}`).
pub const MIN_FRAME: u32 = 2;

/// What the relay tells the extension when it cannot reach the app.
pub const UNAVAILABLE: &[u8] =
    br#"{"error":"Open the Keyshoal desktop app and check that its Chrome bridge is running."}"#;

const ORIGIN_PREFIX: &[u8] = b"chrome-extension://";

/// Whether `arg` is the origin Chrome passes to a native host:
/// `chrome-extension://` + a 32-letter extension ID (`a` to `p`) + `/`.
pub fn extension_origin(arg: &OsStr) -> bool {
    let Some(id) = arg.as_encoded_bytes().strip_prefix(ORIGIN_PREFIX) else {
        return false;
    };
    id.len() == 33 && id[32] == b'/' && id[..32].iter().all(|c| (b'a'..=b'p').contains(c))
}

/// Fills `buf` from `reader`. False on end of stream or an error.
pub fn read_full(reader: &mut impl Read, buf: &mut [u8]) -> bool {
    let mut done = 0;
    while done < buf.len() {
        match reader.read(&mut buf[done..]) {
            Ok(0) => return false,
            Ok(n) => done += n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
    true
}

/// Writes all of `buf`. False on an error or a write of 0 bytes.
pub fn write_full(writer: &mut impl Write, buf: &[u8]) -> bool {
    let mut done = 0;
    while done < buf.len() {
        match writer.write(&buf[done..]) {
            Ok(0) => return false,
            Ok(n) => done += n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
    true
}

/// Whether a frame length is allowed for a body of at most `max` bytes.
pub fn length_ok(length: u32, max: u32) -> bool {
    (MIN_FRAME..=max).contains(&length)
}

/// Reads one frame of at most `max` bytes. None on a short read or a length
/// out of range; the body is not read then.
pub fn read_frame(reader: &mut impl Read, max: u32) -> Option<Zeroizing<Vec<u8>>> {
    let mut header = [0u8; 4];
    if !read_full(reader, &mut header) {
        return None;
    }
    let length = u32::from_le_bytes(header);
    if !length_ok(length, max) {
        return None;
    }
    let mut body = Zeroizing::new(vec![0u8; length as usize]);
    read_full(reader, &mut body).then_some(body)
}

/// Writes one frame: the length, then the body, then flushes.
pub fn write_frame(writer: &mut impl Write, body: &[u8]) -> bool {
    let Ok(length) = u32::try_from(body.len()) else {
        return false;
    };
    write_full(writer, &length.to_le_bytes()) && write_full(writer, body) && writer.flush().is_ok()
}

/// Writes [`UNAVAILABLE`] as a frame. The process exit code: 0 when the
/// extension got the message, 1 when even that failed.
pub fn unavailable(writer: &mut impl Write) -> i32 {
    if write_frame(writer, UNAVAILABLE) {
        0
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn frame(body: &[u8]) -> Vec<u8> {
        [&(body.len() as u32).to_le_bytes()[..], body].concat()
    }

    #[test]
    fn origin_must_be_a_chrome_extension_id_and_slash() {
        let good = format!("chrome-extension://{}/", "abcdefghijklmnop".repeat(2));
        assert!(extension_origin(OsStr::new(&good)));
        let id = "a".repeat(32);
        for bad in [
            String::new(),
            format!("chrome-extension://{id}"),
            format!("chrome-extension://{id}//"),
            format!("chrome-extension://{}/", "a".repeat(31)),
            format!("chrome-extension://{}/", "a".repeat(33)),
            format!("chrome-extension://{}q/", "a".repeat(31)),
            format!("chrome-extension://{}A/", "a".repeat(31)),
            format!("chrome-extension://{}é/", "a".repeat(30)),
            format!("Chrome-extension://{id}/"),
            format!("moz-extension://{id}/"),
            format!("https://{id}/"),
            "--broker".into(),
        ] {
            assert!(!extension_origin(OsStr::new(&bad)), "{bad:?}");
        }
    }

    #[test]
    fn reads_frames_within_the_limits() {
        assert_eq!(
            &*read_frame(&mut Cursor::new(frame(b"{}")), MAX_REQUEST).unwrap(),
            b"{}"
        );
        let biggest = vec![b' '; MAX_REQUEST as usize];
        assert_eq!(
            read_frame(&mut Cursor::new(frame(&biggest)), MAX_REQUEST)
                .unwrap()
                .len(),
            4096
        );
        let reply = vec![b' '; MAX_REPLY as usize];
        assert!(read_frame(&mut Cursor::new(frame(&reply)), MAX_REPLY).is_some());
    }

    #[test]
    fn refuses_lengths_out_of_range_without_reading_the_body() {
        for length in [0u32, 1, MAX_REQUEST + 1, MAX_REPLY, u32::MAX] {
            let mut input = Cursor::new([&length.to_le_bytes()[..], &[b'x'; 16]].concat());
            assert!(read_frame(&mut input, MAX_REQUEST).is_none(), "{length}");
            assert_eq!(input.position(), 4, "read past the header for {length}");
        }
        for length in [0u32, 1, MAX_REPLY + 1, u32::MAX] {
            assert!(read_frame(&mut Cursor::new(length.to_le_bytes()), MAX_REPLY).is_none());
        }
    }

    #[test]
    fn refuses_short_and_malformed_input() {
        // Nothing, or part of a header.
        for input in [&[][..], &[2], &[2, 0, 0]] {
            assert!(read_frame(&mut Cursor::new(input), MAX_REQUEST).is_none());
        }
        // A body shorter than its length.
        let mut short = frame(b"{\"a\":1}");
        short.pop();
        assert!(read_frame(&mut Cursor::new(short), MAX_REQUEST).is_none());
        // The relay does not parse: any bytes of an allowed length pass.
        assert_eq!(
            &*read_frame(&mut Cursor::new(frame(&[0xff, 0x00])), MAX_REQUEST).unwrap(),
            &[0xff, 0x00]
        );
        // Big-endian 2 is a huge little-endian length.
        assert!(read_frame(&mut Cursor::new([0, 0, 0, 2, b'{', b'}']), MAX_REQUEST).is_none());
    }

    #[test]
    fn writes_frames_and_the_unavailable_message() {
        let mut out = Vec::new();
        assert!(write_frame(&mut out, b"{\"x\":1}"));
        assert_eq!(out, frame(b"{\"x\":1}"));
        let mut out = Vec::new();
        assert_eq!(unavailable(&mut out), 0);
        assert_eq!(out, frame(UNAVAILABLE));
        assert_eq!(UNAVAILABLE.len(), 86);
        // A closed stdout: exit code 1.
        struct Closed;
        impl Write for Closed {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        assert_eq!(unavailable(&mut Closed), 1);
    }

    /// A reader that returns `Interrupted` before each byte.
    #[test]
    fn retries_interrupted_reads() {
        struct Choppy(Vec<u8>, bool);
        impl Read for Choppy {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.1 = !self.1;
                if self.1 {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                if self.0.is_empty() || buf.is_empty() {
                    return Ok(0);
                }
                buf[0] = self.0.remove(0);
                Ok(1)
            }
        }
        let mut input = Choppy(frame(b"{}"), false);
        assert_eq!(&*read_frame(&mut input, MAX_REQUEST).unwrap(), b"{}");
    }
}
