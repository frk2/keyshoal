//! The Windows relay, the per-user pipe broker, and the vault folder checks.
//!
//! The WinUI app starts `keyshoal-chrome-host.exe --broker <app pid>`
//! (`apps/windows/src/Keyshoal.Core/ChromeBroker.cs`). The broker owns the
//! pipe `\\.\pipe\Keyshoal-<user SID>-<session>`, writes `R` on its stdout
//! when it listens, and passes each request from the pipe to the app on its
//! stdout, and the app's reply from its stdin back to the pipe. Chrome starts
//! the same program as the relay, which sends its one request through the
//! pipe after checking that the broker runs as this user in this session.

mod sys;

use std::ffi::{OsStr, OsString};
use std::time::Duration;

use zeroize::Zeroizing;

use crate::acl;
use crate::frame::{self, MAX_REPLY, MAX_REQUEST, length_ok};
use sys::{Handle, Mode, Raw};

/// The time each pipe read or write, and the wait for a free pipe, may take.
pub const IO_TIMEOUT_MS: u32 = 3500;
/// The time the whole relay may take.
pub const RELAY_TIMEOUT: Duration = Duration::from_secs(9);

const PIPE: Mode = Mode::Overlapped(IO_TIMEOUT_MS);
const STD: Mode = Mode::Sync;

/// The broker's pipe for this user and session.
pub fn pipe_name(user: &str, session: u32) -> String {
    format!(r"\\.\pipe\Keyshoal-{user}-{session}")
}

fn wide_name(user: &str, session: u32) -> Vec<u16> {
    sys::wide(OsStr::new(&pipe_name(user, session)))
}

fn read_u32(handle: &impl Raw, mode: Mode) -> Option<u32> {
    let mut header = [0u8; 4];
    sys::read(handle, &mut header, mode).then(|| u32::from_le_bytes(header))
}

fn write_frame(handle: &impl Raw, body: &[u8], mode: Mode) -> bool {
    let Ok(length) = u32::try_from(body.len()) else {
        return false;
    };
    sys::write(handle, &length.to_le_bytes(), mode) && sys::write(handle, body, mode)
}

/// Reads a frame of at most `max` bytes. None on a bad length or short read.
fn read_frame(handle: &impl Raw, max: u32, mode: Mode) -> Option<Zeroizing<Vec<u8>>> {
    let length = read_u32(handle, mode).filter(|&n| length_ok(n, max))?;
    let mut body = Zeroizing::new(vec![0u8; length as usize]);
    sys::read(handle, &mut body, mode).then_some(body)
}

/// `--private-directory` (`directory`) and `--check-vault`: 0 when `path`
/// is private to `user`, 1 otherwise. A missing folder is created private;
/// an existing one is checked, never changed.
fn private_path(path: &OsStr, user: &str, directory: bool) -> i32 {
    if directory {
        let Some(descriptor) = sys::Descriptor::from_sddl(&acl::directory_sddl(user)) else {
            return 1;
        };
        if !sys::create_directory(path, &descriptor) {
            return 1;
        }
    }
    let Some(handle) = sys::open_metadata(path, directory) else {
        return 1;
    };
    let ok = sys::kind(&handle).is_some_and(|(is_dir, reparse)| !reparse && is_dir == directory)
        && sys::security(&handle).is_some_and(|security| acl::accepts(&security, user, directory));
    if ok { 0 } else { 1 }
}

/// `--broker <pid>`. Returns only on failure, or when a client breaks the
/// app's side of the protocol; always 1.
fn broker(name: &[u16], user: &str, session: u32, parent: &OsStr) -> i32 {
    let Some(parent) = parent
        .to_str()
        .filter(|text| !text.is_empty() && text.bytes().all(|c| c.is_ascii_digit()))
        .and_then(|text| text.parse::<u32>().ok())
        .filter(|&pid| pid != 0 && pid != sys::current_process_id())
    else {
        return 1;
    };
    let Some(parent) = sys::open_process_for_wait(parent) else {
        return 1;
    };
    // The broker ends with the app.
    let watch = std::thread::Builder::new().spawn(move || {
        sys::wait_forever(&parent);
        std::process::exit(1);
    });
    if watch.is_err() {
        return 1;
    }
    let Some(descriptor) = sys::Descriptor::from_sddl(&acl::pipe_sddl(user)) else {
        return 1;
    };
    // FILE_FLAG_FIRST_PIPE_INSTANCE: a second broker, or another program
    // holding the name, makes this fail.
    let Some(pipe) = sys::create_pipe(name, &descriptor, MAX_REPLY, MAX_REQUEST, IO_TIMEOUT_MS)
    else {
        return 1;
    };
    drop(descriptor);
    let (input, output) = (sys::stdin(), sys::stdout());
    if !sys::write(&output, b"R", STD) {
        return 1;
    }
    while sys::accept(&pipe) {
        if sys::client_session(&pipe) == Some(session)
            && let Some(request) = read_frame(&pipe, MAX_REQUEST, PIPE)
        {
            // To the app and back. The app breaking the framing ends the broker.
            if !write_frame(&output, &request, STD) {
                break;
            }
            drop(request);
            let Some(reply) = read_frame(&input, MAX_REPLY, STD) else {
                break;
            };
            if write_frame(&pipe, &reply, PIPE) {
                // Wait until the relay has read the reply before disconnecting.
                let _ = sys::read(&pipe, &mut [0u8], PIPE);
            }
        }
        sys::disconnect(&pipe);
    }
    1
}

/// Whether the pipe's server is a broker of this user in this session.
fn expected_broker(pipe: &Handle, user: &str, session: u32) -> bool {
    sys::server(pipe).is_some_and(|(pid, server_session)| {
        server_session == session && sys::process_user(pid).as_deref() == Some(user)
    })
}

/// The relay Chrome starts. Exit codes as on Linux: 1 for a bad request,
/// 0 after writing the reply or the unavailable message, 1 when writing to
/// Chrome fails.
fn relay(name: &[u16], user: &str, session: u32) -> i32 {
    let watch = std::thread::Builder::new().spawn(|| {
        std::thread::sleep(RELAY_TIMEOUT);
        std::process::exit(1);
    });
    if watch.is_err() {
        return 1;
    }
    let (input, output) = (sys::stdin(), sys::stdout());
    let unavailable = || {
        if write_frame(&output, frame::UNAVAILABLE, STD) {
            0
        } else {
            1
        }
    };
    let Some(request) = read_frame(&input, MAX_REQUEST, STD) else {
        return 1;
    };
    if !sys::wait_pipe(name, IO_TIMEOUT_MS) {
        return unavailable();
    }
    let Some(pipe) = sys::open_pipe(name) else {
        return unavailable();
    };
    if !expected_broker(&pipe, user, session) || !write_frame(&pipe, &request, PIPE) {
        return unavailable();
    }
    drop(request);
    let Some(reply) = read_frame(&pipe, MAX_REPLY, PIPE) else {
        return unavailable();
    };
    // Tell the broker the reply arrived.
    let _ = sys::write(&pipe, &[1u8], PIPE);
    drop(pipe);
    if write_frame(&output, &reply, STD) {
        0
    } else {
        1
    }
}

/// The process entry point. Chrome passes the origin and, on Windows, a
/// `--parent-window=` argument, which is ignored.
pub fn main() -> i32 {
    let args: Vec<OsString> = std::env::args_os().collect();
    if args.len() < 2 {
        return 1;
    }
    let Some(user) = sys::current_user() else {
        return 1;
    };
    if args.len() == 3 && args[1] == "--private-directory" {
        return private_path(&args[2], &user, true);
    }
    if args.len() == 3 && args[1] == "--check-vault" {
        return private_path(&args[2], &user, false);
    }
    let Some(session) = sys::current_session() else {
        return 1;
    };
    let name = wide_name(&user, session);
    if args.len() == 3 && args[1] == "--broker" {
        return broker(&name, &user, session, &args[2]);
    }
    if !frame::extension_origin(&args[1]) {
        return 1;
    }
    relay(&name, &user, session)
}

#[cfg(test)]
mod tests {
    #[test]
    fn pipe_name_has_the_user_and_session() {
        assert_eq!(
            super::pipe_name("S-1-5-21-1-2-3-1001", 2),
            r"\\.\pipe\Keyshoal-S-1-5-21-1-2-3-1001-2"
        );
    }
}
