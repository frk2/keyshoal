//! The Linux relay: Chrome's one request to the app's Unix socket at
//! `$XDG_RUNTIME_DIR/keyshoal/host.sock` (`crates/keyshoal-gtk/src/bridge.rs`
//! serves it), and the reply back to Chrome.

use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rustix::net::sockopt::{self, Timeout};
use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType};

use crate::frame::{self, MAX_REPLY, MAX_REQUEST};

/// The time each socket read or write may take.
pub const IO_TIMEOUT: Duration = Duration::from_secs(3);
/// The time the whole process may take, however the peers pace it.
pub const PROCESS_TIMEOUT: Duration = Duration::from_secs(6);
/// `sockaddr_un.sun_path` holds 108 bytes, with the terminating NUL.
const SUN_PATH: usize = 108;

/// The app's socket for this `XDG_RUNTIME_DIR`, if it is absolute and the
/// path fits in a `sockaddr_un`.
pub fn socket_path(runtime: Option<&OsStr>) -> Option<PathBuf> {
    let runtime = runtime?;
    if runtime.as_bytes().first() != Some(&b'/') {
        return None;
    }
    // Spelled as the app spells it: "$XDG_RUNTIME_DIR/keyshoal/host.sock".
    let mut path = runtime.to_owned();
    path.push("/keyshoal/host.sock");
    (path.len() < SUN_PATH).then(|| PathBuf::from(path))
}

/// The socket's folder must be this user's own private directory, as the
/// app makes it: not a symlink, owned by this user, closed to others.
fn private_dir(dir: &Path) -> bool {
    std::fs::symlink_metadata(dir).is_ok_and(|meta| {
        meta.is_dir()
            && meta.uid() == rustix::process::geteuid().as_raw()
            && meta.mode() & 0o077 == 0
    })
}

/// Connects with 3-second send and receive timeouts (connect included), and
/// only to a server that runs as this user.
fn connect(path: &Path) -> Option<UnixStream> {
    let address = SocketAddrUnix::new(path).ok()?;
    let socket = rustix::net::socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::CLOEXEC,
        None,
    )
    .ok()?;
    sockopt::set_socket_timeout(&socket, Timeout::Recv, Some(IO_TIMEOUT)).ok()?;
    sockopt::set_socket_timeout(&socket, Timeout::Send, Some(IO_TIMEOUT)).ok()?;
    rustix::net::connect(&socket, &address).ok()?;
    let peer = sockopt::socket_peercred(&socket).ok()?;
    if peer.uid != rustix::process::geteuid() {
        return None;
    }
    Some(UnixStream::from(socket))
}

/// One exchange with the app: the request out, its reply back.
fn exchange(path: &Path, request: &[u8]) -> Option<zeroize::Zeroizing<Vec<u8>>> {
    if !private_dir(path.parent()?) {
        return None;
    }
    let mut stream = connect(path)?;
    if !frame::write_frame(&mut stream, request) {
        return None;
    }
    frame::read_frame(&mut stream, MAX_REPLY)
}

/// The relay, minus the process timeout that `main` sets. `origin` is
/// Chrome's first argument and `runtime` is `XDG_RUNTIME_DIR`. Returns the
/// exit code:
///
/// - 1 without writing anything when the origin is not an extension's or
///   Chrome's request is not one frame of 2 to 4096 bytes;
/// - 0 after writing the app's reply, or [`frame::UNAVAILABLE`] when the
///   app cannot be reached or breaks the framing;
/// - 1 when writing to Chrome fails.
pub fn relay(
    origin: &OsStr,
    runtime: Option<&OsStr>,
    stdin: &mut impl Read,
    stdout: &mut impl Write,
) -> i32 {
    if !frame::extension_origin(origin) {
        return 1;
    }
    let Some(request) = frame::read_frame(stdin, MAX_REQUEST) else {
        return 1;
    };
    let Some(reply) = socket_path(runtime).and_then(|path| exchange(&path, &request)) else {
        return frame::unavailable(stdout);
    };
    drop(request);
    if frame::write_frame(stdout, &reply) {
        0
    } else {
        1
    }
}

/// The process entry point.
pub fn main() -> i32 {
    // As alarm(6) did: SIGALRM ends a relay that takes too long.
    std::thread::spawn(|| {
        std::thread::sleep(PROCESS_TIMEOUT);
        let _ = rustix::process::kill_process(
            rustix::process::getpid(),
            rustix::process::Signal::ALARM,
        );
        std::process::exit(1);
    });
    // Rust already ignores SIGPIPE, so a closed pipe is an error, not a kill.
    let args: Vec<OsString> = std::env::args_os().collect();
    let Some(origin) = args.get(1) else {
        return 1;
    };
    let runtime = std::env::var_os("XDG_RUNTIME_DIR");
    relay(
        origin,
        runtime.as_deref(),
        &mut std::io::stdin().lock(),
        &mut std::io::stdout().lock(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_path_is_under_an_absolute_runtime_dir() {
        assert_eq!(
            socket_path(Some(OsStr::new("/run/user/1000"))).unwrap(),
            PathBuf::from("/run/user/1000/keyshoal/host.sock")
        );
        assert!(socket_path(None).is_none());
        assert!(socket_path(Some(OsStr::new(""))).is_none());
        assert!(socket_path(Some(OsStr::new("run/user/1000"))).is_none());
        // 107 bytes fit with the NUL; 108 do not.
        let suffix = "/keyshoal/host.sock".len();
        let fits = format!("/{}", "r".repeat(SUN_PATH - 2 - suffix));
        assert_eq!(
            socket_path(Some(OsStr::new(&fits)))
                .unwrap()
                .as_os_str()
                .len(),
            107
        );
        let long = format!("/{}", "r".repeat(SUN_PATH - 1 - suffix));
        assert!(socket_path(Some(OsStr::new(&long))).is_none());
    }
}
