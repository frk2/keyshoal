//! The Chrome bridge: a Unix socket that `desktop/chrome-host.c` relays the
//! extension's native messages to, as `desktop/bridge.js` serves it for
//! Electron.
//!
//! Wire format, both ways: a 4-byte little-endian length, then that many
//! bytes of JSON. One request per connection; the reply ends it. Requests
//! are 2–4096 bytes and replies at most 512 KiB. A connection that is slow,
//! too large or malformed is closed without a reply, and the relay then
//! tells the extension that the app is not reachable.

use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crate::paths;

pub const MAX_REQUEST: usize = 4096;
pub const MAX_RESPONSE: usize = 512 * 1024;
/// The whole exchange must finish within this, however the peer paces it.
const TIMEOUT: Duration = Duration::from_secs(3);
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);
const MAX_CONNECTIONS: usize = 8;
const REJECTED: &str = r#"{"error":"Keyshoal rejected the request."}"#;

/// Answers one request's JSON with the reply's JSON.
pub type Answer = Arc<dyn Fn(&str) -> String + Send + Sync>;

/// A running bridge. Dropping it removes the socket file.
pub struct Bridge {
    path: PathBuf,
    inode: u64,
}

impl Bridge {
    /// Listens on `socket` (normally [`paths::bridge_socket`]).
    pub fn start(socket: &Path, answer: Answer) -> io::Result<Bridge> {
        let dir = socket
            .parent()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "No socket directory."))?;
        // The runtime directory itself should already be private; make sure.
        if let Some(runtime) = dir.parent() {
            let meta = fs::symlink_metadata(runtime)?;
            if !meta.is_dir() || meta.uid() != paths::current_uid() {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "XDG_RUNTIME_DIR is not a directory owned by this user.",
                ));
            }
        }
        paths::prepare_private_dir(dir)?;
        clear_stale(socket)?;
        let listener = UnixListener::bind(socket)?;
        fs::set_permissions(socket, fs::Permissions::from_mode(0o600))?;
        let inode = fs::symlink_metadata(socket)?.ino();
        let active = Arc::new(AtomicUsize::new(0));
        thread::Builder::new()
            .name("keyshoal-chrome-bridge".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    let stream = match stream {
                        Ok(stream) => stream,
                        Err(_) => {
                            // Out of file descriptors or similar: back off
                            // instead of spinning.
                            thread::sleep(ACCEPT_BACKOFF);
                            continue;
                        }
                    };
                    // Only this user's processes may ask; the socket's 0600
                    // mode already says so, this checks the peer itself.
                    if rustix::net::sockopt::socket_peercred(&stream)
                        .map_or(true, |peer| peer.uid.as_raw() != paths::current_uid())
                    {
                        continue;
                    }
                    if active.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
                        active.fetch_sub(1, Ordering::AcqRel);
                        continue; // Dropping the stream closes it.
                    }
                    let (answer, counter) = (answer.clone(), active.clone());
                    let spawned = thread::Builder::new()
                        .name("keyshoal-chrome-request".into())
                        .spawn(move || {
                            let _ = serve(stream, &*answer);
                            counter.fetch_sub(1, Ordering::AcqRel);
                        });
                    if spawned.is_err() {
                        // The closure, and its decrement, never ran.
                        active.fetch_sub(1, Ordering::AcqRel);
                    }
                }
            })?;
        Ok(Bridge {
            path: socket.to_owned(),
            inode,
        })
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        // Only remove our own socket, not one a later instance made.
        if fs::symlink_metadata(&self.path).is_ok_and(|m| m.ino() == self.inode) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Removes a socket left by an earlier run. Refuses anything that is not
/// our socket, and a socket another running Keyshoal still answers on.
fn clear_stale(socket: &Path) -> io::Result<()> {
    let meta = match fs::symlink_metadata(socket) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    if !meta.file_type().is_socket() || meta.uid() != paths::current_uid() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Unsafe Chrome bridge path: it is not this user's socket.",
        ));
    }
    if UnixStream::connect(socket).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            "Another Keyshoal is already serving Chrome.",
        ));
    }
    fs::remove_file(socket)
}

/// Reads or writes all of `buf` before `deadline`, however slowly the peer
/// sends: each call gets only the time left.
fn transfer(
    stream: &mut UnixStream,
    buf: &mut [u8],
    deadline: Instant,
    write: bool,
) -> io::Result<()> {
    let mut done = 0;
    while done < buf.len() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "Too slow."));
        }
        let count = if write {
            stream.set_write_timeout(Some(left))?;
            stream.write(&buf[done..])
        } else {
            stream.set_read_timeout(Some(left))?;
            stream.read(&mut buf[done..])
        };
        match count {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => done += n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn serve(
    mut stream: UnixStream,
    answer: &(dyn Fn(&str) -> String + Send + Sync),
) -> io::Result<()> {
    let deadline = Instant::now() + TIMEOUT;
    let mut header = [0u8; 4];
    transfer(&mut stream, &mut header, deadline, false)?;
    let length = u32::from_le_bytes(header) as usize;
    if !(2..=MAX_REQUEST).contains(&length) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Bad request length.",
        ));
    }
    let mut request = vec![0u8; length];
    transfer(&mut stream, &mut request, deadline, false)?;
    // bridge.js closes a connection that sends more than one frame.
    let reply = match std::str::from_utf8(&request) {
        Ok(text) => answer(text),
        Err(_) => REJECTED.to_owned(),
    };
    request.fill(0);
    let mut reply = zeroize::Zeroizing::new(reply.into_bytes());
    if reply.len() > MAX_RESPONSE {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Reply too large.",
        ));
    }
    let mut frame = zeroize::Zeroizing::new(Vec::with_capacity(reply.len() + 4));
    frame.extend_from_slice(&(reply.len() as u32).to_le_bytes());
    frame.extend_from_slice(&reply);
    reply.fill(0);
    transfer(&mut stream, &mut frame, deadline, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    fn runtime() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        dir
    }

    fn echo() -> Answer {
        Arc::new(|request: &str| format!(r#"{{"echo":{}}}"#, request.len()))
    }

    fn ask(socket: &Path, body: &[u8]) -> io::Result<Vec<u8>> {
        let mut stream = UnixStream::connect(socket)?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.write_all(&(body.len() as u32).to_le_bytes())?;
        stream.write_all(body)?;
        let mut header = [0u8; 4];
        stream.read_exact(&mut header)?;
        let mut reply = vec![0u8; u32::from_le_bytes(header) as usize];
        stream.read_exact(&mut reply)?;
        Ok(reply)
    }

    #[test]
    fn answers_one_framed_request() {
        let run = runtime();
        let socket = paths::bridge_socket(run.path().to_str()).unwrap();
        let bridge = Bridge::start(&socket, echo()).unwrap();
        assert_eq!(
            ask(&socket, br#"{"action":"list"}"#).unwrap(),
            br#"{"echo":17}"#
        );
        let meta = fs::metadata(&socket).unwrap();
        assert_eq!(meta.mode() & 0o777, 0o600);
        assert_eq!(
            fs::metadata(socket.parent().unwrap()).unwrap().mode() & 0o777,
            0o700
        );
        drop(bridge);
        assert!(!socket.exists(), "Dropping the bridge removes its socket.");
    }

    #[test]
    fn rejects_bad_frames_without_a_reply() {
        let run = runtime();
        let socket = paths::bridge_socket(run.path().to_str()).unwrap();
        let _bridge = Bridge::start(&socket, echo()).unwrap();
        for length in [0u32, 1, MAX_REQUEST as u32 + 1, u32::MAX] {
            let mut stream = UnixStream::connect(&socket).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            stream.write_all(&length.to_le_bytes()).unwrap();
            let mut rest = Vec::new();
            let _ = stream.read_to_end(&mut rest);
            assert!(rest.is_empty(), "length {length} got a reply");
        }
        // Invalid UTF-8 is answered with the generic rejection.
        assert_eq!(ask(&socket, &[0xff, 0xfe]).unwrap(), REJECTED.as_bytes());
        // The biggest allowed request still works.
        let big = vec![b' '; MAX_REQUEST];
        assert_eq!(ask(&socket, &big).unwrap(), br#"{"echo":4096}"#);
    }

    #[test]
    fn a_slow_peer_gets_one_deadline_for_the_whole_request() {
        let run = runtime();
        let socket = paths::bridge_socket(run.path().to_str()).unwrap();
        let _bridge = Bridge::start(&socket, echo()).unwrap();
        let mut stream = UnixStream::connect(&socket).unwrap();
        let started = Instant::now();
        // One byte every 700 ms never trips a per-read timeout of 3 s.
        let frame = [&2u32.to_le_bytes()[..], b"{}"].concat();
        let mut closed = false;
        for byte in frame {
            std::thread::sleep(Duration::from_millis(700));
            if stream.write_all(&[byte]).is_err() {
                closed = true;
                break;
            }
        }
        let mut rest = Vec::new();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let _ = stream.read_to_end(&mut rest);
        assert!(
            closed || rest.is_empty(),
            "a request trickled over 4 s got an answer"
        );
        assert!(started.elapsed() < Duration::from_secs(8));
    }

    #[test]
    fn drops_oversized_replies() {
        let run = runtime();
        let socket = paths::bridge_socket(run.path().to_str()).unwrap();
        let _bridge =
            Bridge::start(&socket, Arc::new(|_: &str| "x".repeat(MAX_RESPONSE + 1))).unwrap();
        assert!(ask(&socket, b"{}").is_err());
    }

    #[test]
    fn replaces_a_stale_socket_but_not_a_live_one_or_a_file() {
        let run = runtime();
        let socket = paths::bridge_socket(run.path().to_str()).unwrap();
        paths::prepare_private_dir(socket.parent().unwrap()).unwrap();
        // A socket nobody listens on any more.
        drop(UnixListener::bind(&socket).unwrap());
        let first = Bridge::start(&socket, echo()).unwrap();
        // A second app must not steal the live socket.
        let error = Bridge::start(&socket, echo()).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::AddrInUse);
        assert_eq!(ask(&socket, b"{}").unwrap(), br#"{"echo":2}"#);
        drop(first);
        fs::write(&socket, b"not a socket").unwrap();
        let error = Bridge::start(&socket, echo()).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&socket).unwrap(), b"not a socket");
    }

    /// The unchanged C relay from `desktop/` talks to this bridge.
    #[test]
    fn the_c_relay_reaches_the_bridge() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../desktop/chrome-host.c");
        let build = tempfile::tempdir().unwrap();
        let relay = build.path().join("keyshoal-chrome-host");
        let compiled = Command::new(std::env::var("CC").unwrap_or_else(|_| "cc".into()))
            .args(["-O2", "-o"])
            .arg(&relay)
            .arg(&source)
            .status();
        match compiled {
            Ok(status) if status.success() => {}
            // CI always has a compiler; skip only where none is installed.
            _ if std::env::var_os("CI").is_none() => {
                eprintln!("skipping: no C compiler");
                return;
            }
            other => panic!("could not compile the relay: {other:?}"),
        }
        let run = runtime();
        let socket = paths::bridge_socket(run.path().to_str()).unwrap();
        let relay_answer: Answer = Arc::new(|request: &str| {
            assert_eq!(
                request,
                r#"{"action":"list","origin":"https://example.com"}"#
            );
            r#"{"entries":[]}"#.to_owned()
        });
        let call = |extension: &str| {
            let mut child = Command::new(&relay)
                .arg(extension)
                .env("XDG_RUNTIME_DIR", run.path())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let body = br#"{"action":"list","origin":"https://example.com"}"#;
            let mut stdin = child.stdin.take().unwrap();
            stdin.write_all(&(body.len() as u32).to_le_bytes()).unwrap();
            stdin.write_all(body).unwrap();
            drop(stdin);
            let out = child.wait_with_output().unwrap();
            (out.status.success(), out.stdout)
        };
        let origin = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
        // Before the app runs, the relay answers with its own error.
        let (ok, out) = call(origin);
        assert!(ok);
        assert!(String::from_utf8_lossy(&out[4..]).contains("Open the Keyshoal desktop app"));
        let _bridge = Bridge::start(&socket, relay_answer).unwrap();
        let (ok, out) = call(origin);
        assert!(ok);
        assert_eq!(
            u32::from_le_bytes(out[..4].try_into().unwrap()) as usize,
            out.len() - 4
        );
        assert_eq!(&out[4..], br#"{"entries":[]}"#);
    }
}
