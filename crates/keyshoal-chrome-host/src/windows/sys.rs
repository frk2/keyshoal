//! The Win32 calls the Windows relay and broker need, behind safe functions.
//! This is the crate's only unsafe code. Each function takes or returns
//! owned Rust values, and each `unsafe` block says why its call is sound.
#![allow(unsafe_code)]

use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_IO_PENDING, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
    GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
    WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation,
    DACL_SECURITY_INFORMATION, GetAce, GetAclInformation, GetSecurityDescriptorControl,
    GetTokenInformation, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED,
    SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateDirectoryW, CreateFileW, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_FIRST_PIPE_INSTANCE,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_FLAG_OVERLAPPED, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, GetFileInformationByHandle, OPEN_EXISTING,
    PIPE_ACCESS_DUPLEX, READ_CONTROL, ReadFile, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
    WriteFile,
};
use windows_sys::Win32::System::Console::{GetStdHandle, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientSessionId,
    GetNamedPipeServerProcessId, GetNamedPipeServerSessionId, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, GetCurrentProcessId, INFINITE, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};

use crate::acl::{Ace, Security};

/// A NUL-terminated UTF-16 copy of `text`.
pub fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(Some(0)).collect()
}

/// A kernel handle this process owns; closed on drop.
pub struct Handle(HANDLE);

// SAFETY: a kernel handle is a process-wide value, not tied to the thread
// that opened it, and every call made with it here is thread-safe.
unsafe impl Send for Handle {}

impl Handle {
    fn new(raw: HANDLE) -> Option<Handle> {
        (!raw.is_null() && raw != INVALID_HANDLE_VALUE).then_some(Handle(raw))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a valid handle that only this value owns, and
        // it is closed once.
        unsafe { CloseHandle(self.0) };
    }
}

/// Memory that a Win32 call allocated with LocalAlloc; freed on drop.
struct Local(*mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the pointer came from LocalAlloc (inside the API that
            // returned it) and is freed once.
            unsafe { LocalFree(self.0) };
        }
    }
}

/// A SID's string form, such as `S-1-5-21-…-1001`.
fn sid_string(sid: PSID) -> Option<String> {
    let mut text: *mut u16 = null_mut();
    // SAFETY: `sid` points to a valid SID that outlives this call; on
    // success `text` is a NUL-terminated string we free with LocalFree.
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return None;
    }
    let owned = Local(text.cast());
    let mut length = 0;
    // SAFETY: the string is NUL-terminated, so reading up to the NUL stays
    // inside it, and `owned` keeps it alive while the slice is in use.
    let chars = unsafe {
        while *text.add(length) != 0 {
            length += 1;
        }
        std::slice::from_raw_parts(text, length)
    };
    let string = String::from_utf16(chars).ok();
    drop(owned);
    string
}

/// The user SID, in string form, of `process`'s token.
fn token_user(process: HANDLE) -> Option<String> {
    let mut raw: HANDLE = null_mut();
    // SAFETY: `process` is a valid process handle (the pseudo-handle or one
    // we opened) and `raw` receives a token handle that `Handle` closes.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut raw) } == 0 {
        return None;
    }
    let token = Handle::new(raw)?;
    // TOKEN_USER holds a pointer into the same buffer, so size it for the
    // largest SID and keep it aligned for the pointer.
    let mut buffer = [0u64; (size_of::<TOKEN_USER>() + 68).div_ceil(8)];
    let mut used = 0u32;
    // SAFETY: the buffer is writable for the length given and aligned for
    // TOKEN_USER; on success it holds a TOKEN_USER whose SID pointer points
    // inside the buffer, which lives until sid_string returns.
    unsafe {
        if GetTokenInformation(
            token.0,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
            &mut used,
        ) == 0
        {
            return None;
        }
        let user = &*buffer.as_ptr().cast::<TOKEN_USER>();
        sid_string(user.User.Sid)
    }
}

/// This process's user SID.
pub fn current_user() -> Option<String> {
    // SAFETY: GetCurrentProcess returns a pseudo-handle that needs no closing.
    token_user(unsafe { GetCurrentProcess() })
}

/// This process's ID.
pub fn current_process_id() -> u32 {
    // SAFETY: no arguments, no failure.
    unsafe { GetCurrentProcessId() }
}

/// This process's Terminal Services session.
pub fn current_session() -> Option<u32> {
    let mut session = 0;
    // SAFETY: `session` is a valid out pointer.
    (unsafe { ProcessIdToSessionId(current_process_id(), &mut session) } != 0).then_some(session)
}

/// A security descriptor built from SDDL.
pub struct Descriptor(Local);

impl Descriptor {
    pub fn from_sddl(sddl: &str) -> Option<Descriptor> {
        let text = wide(OsStr::new(sddl));
        let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
        // SAFETY: `text` is NUL-terminated and lives across the call; on
        // success `descriptor` is LocalAlloc'd memory that `Local` frees.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                text.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        };
        (ok != 0).then(|| Descriptor(Local(descriptor)))
    }

    /// Non-inheritable attributes that point at this descriptor; valid while
    /// `self` is.
    fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0.0,
            bInheritHandle: 0,
        }
    }
}

/// Creates the folder `path` with `descriptor`. True when it was created or
/// already exists (its security is then left as it is).
pub fn create_directory(path: &OsStr, descriptor: &Descriptor) -> bool {
    let path = wide(path);
    let attributes = descriptor.attributes();
    // SAFETY: `path` is NUL-terminated and `attributes` points at a live
    // descriptor; both outlive the call. GetLastError is read right after.
    unsafe {
        CreateDirectoryW(path.as_ptr(), &attributes) != 0 || GetLastError() == ERROR_ALREADY_EXISTS
    }
}

/// Opens `path` itself (not a reparse point's target) to read its
/// attributes and security, never to read or change its contents.
pub fn open_metadata(path: &OsStr, directory: bool) -> Option<Handle> {
    let path = wide(path);
    let flags = FILE_FLAG_OPEN_REPARSE_POINT
        | if directory {
            FILE_FLAG_BACKUP_SEMANTICS
        } else {
            0
        };
    // SAFETY: `path` is NUL-terminated and outlives the call; the handle
    // returned is owned by `Handle`.
    Handle::new(unsafe {
        CreateFileW(
            path.as_ptr(),
            READ_CONTROL | FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            flags,
            null_mut(),
        )
    })
}

/// Whether the open object is a directory, and whether it is a reparse
/// point (a symlink or junction).
pub fn kind(handle: &Handle) -> Option<(bool, bool)> {
    // SAFETY: an all-zero BY_HANDLE_FILE_INFORMATION is valid; the call
    // writes into it through a valid pointer.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: `handle` is open and `info` is a valid out pointer.
    if unsafe { GetFileInformationByHandle(handle.0, &mut info) } == 0 {
        return None;
    }
    let attributes = info.dwFileAttributes;
    Some((
        attributes & FILE_ATTRIBUTE_DIRECTORY != 0,
        attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0,
    ))
}

/// The owner and DACL of an open file or folder. None when either is
/// missing (a NULL DACL grants everyone) or cannot be read.
pub fn security(handle: &Handle) -> Option<Security> {
    let mut owner: PSID = null_mut();
    let mut dacl: *mut ACL = null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: `handle` is open with READ_CONTROL; the out pointers are
    // valid. On success `owner` and `dacl` point into `descriptor`, which
    // `Local` frees after the last use below.
    let status = unsafe {
        GetSecurityInfo(
            handle.0,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            null_mut(),
            &mut dacl,
            null_mut(),
            &mut descriptor,
        )
    };
    let descriptor = Local(descriptor);
    if status != 0 || owner.is_null() || dacl.is_null() {
        return None;
    }
    let owner = sid_string(owner)?;
    let mut control = 0u16;
    let mut revision = 0u32;
    // SAFETY: `descriptor` is the live descriptor GetSecurityInfo returned.
    if unsafe { GetSecurityDescriptorControl(descriptor.0, &mut control, &mut revision) } == 0 {
        return None;
    }
    // SAFETY: an all-zero ACL_SIZE_INFORMATION is valid; the call fills it.
    let mut info: ACL_SIZE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: `dacl` points to the descriptor's DACL and `info` is writable
    // for the size given.
    if unsafe {
        GetAclInformation(
            dacl,
            (&mut info as *mut ACL_SIZE_INFORMATION).cast(),
            size_of::<ACL_SIZE_INFORMATION>() as u32,
            AclSizeInformation,
        )
    } == 0
    {
        return None;
    }
    let mut aces = Vec::with_capacity(info.AceCount as usize);
    for index in 0..info.AceCount {
        let mut entry: *mut c_void = null_mut();
        // SAFETY: `index` is below the DACL's ACE count; GetAce returns a
        // pointer to that ACE inside the DACL.
        if unsafe { GetAce(dacl, index, &mut entry) } == 0 || entry.is_null() {
            return None;
        }
        // SAFETY: every ACE starts with an ACE_HEADER.
        let header = unsafe { *entry.cast::<ACE_HEADER>() };
        let mut ace = Ace {
            kind: header.AceType,
            flags: header.AceFlags,
            mask: 0,
            trustee: String::new(),
        };
        if header.AceType == crate::acl::ACCESS_ALLOWED_ACE_TYPE {
            // SAFETY: an access-allowed ACE is an ACCESS_ALLOWED_ACE, whose
            // SID starts at SidStart and lies inside the ACE.
            unsafe {
                let allowed = entry.cast::<ACCESS_ALLOWED_ACE>();
                ace.mask = (*allowed).Mask;
                ace.trustee = sid_string((&raw mut (*allowed).SidStart).cast())?;
            }
        }
        aces.push(ace);
    }
    drop(descriptor);
    Some(Security {
        owner,
        protected: control & SE_DACL_PROTECTED != 0,
        aces,
    })
}

/// The one instance of the broker's pipe: byte mode, overlapped, local
/// clients only, buffers sized for one reply and one request.
pub fn create_pipe(
    name: &[u16],
    descriptor: &Descriptor,
    reply_max: u32,
    request_max: u32,
    timeout_ms: u32,
) -> Option<Handle> {
    let attributes = descriptor.attributes();
    // SAFETY: `name` is NUL-terminated and `attributes` points at a live
    // descriptor, both for the whole call; `Handle` owns the result.
    Handle::new(unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            reply_max + 4,
            request_max + 4,
            timeout_ms,
            &attributes,
        )
    })
}

/// A manual-reset event for one overlapped operation.
fn event() -> Option<Handle> {
    // SAFETY: no security attributes and no name; `Handle` owns the event.
    Handle::new(unsafe { CreateEventW(null(), 1, 0, null()) })
}

/// Waits for the next client. Without a timeout: the broker's parent watch
/// ends the process when the app exits.
pub fn accept(pipe: &Handle) -> bool {
    let Some(event) = event() else {
        return false;
    };
    // SAFETY: an all-zero OVERLAPPED is valid.
    let mut op: OVERLAPPED = unsafe { std::mem::zeroed() };
    op.hEvent = event.0;
    // SAFETY: `pipe` is our open pipe and `op` stays in place, with its
    // event open, until the operation completes: GetOverlappedResult waits.
    unsafe {
        if ConnectNamedPipe(pipe.0, &mut op) != 0 {
            return true;
        }
        match GetLastError() {
            ERROR_PIPE_CONNECTED => true,
            ERROR_IO_PENDING => {
                let mut ignored = 0;
                GetOverlappedResult(pipe.0, &op, &mut ignored, 1) != 0
            }
            _ => false,
        }
    }
}

pub fn disconnect(pipe: &Handle) {
    // SAFETY: `pipe` is our open pipe server handle.
    unsafe { DisconnectNamedPipe(pipe.0) };
}

pub fn client_session(pipe: &Handle) -> Option<u32> {
    let mut session = 0;
    // SAFETY: `pipe` is open and `session` is a valid out pointer.
    (unsafe { GetNamedPipeClientSessionId(pipe.0, &mut session) } != 0).then_some(session)
}

/// The pipe server's process ID and session.
pub fn server(pipe: &Handle) -> Option<(u32, u32)> {
    let (mut process, mut session) = (0, 0);
    // SAFETY: `pipe` is open and both out pointers are valid.
    unsafe {
        (GetNamedPipeServerProcessId(pipe.0, &mut process) != 0
            && GetNamedPipeServerSessionId(pipe.0, &mut session) != 0)
            .then_some((process, session))
    }
}

/// The user SID of another process, if this user may query it.
pub fn process_user(pid: u32) -> Option<String> {
    // SAFETY: OpenProcess takes plain values; `Handle` owns the result.
    let process = Handle::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })?;
    token_user(process.0)
}

/// A handle that signals when process `pid` exits.
pub fn open_process_for_wait(pid: u32) -> Option<Handle> {
    // SAFETY: OpenProcess takes plain values; `Handle` owns the result.
    Handle::new(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) })
}

/// Blocks until `handle` is signalled.
pub fn wait_forever(handle: &Handle) {
    // SAFETY: `handle` is open with SYNCHRONIZE access.
    unsafe { WaitForSingleObject(handle.0, INFINITE) };
}

/// Opens the pipe as a client for overlapped I/O. The server may only
/// identify this process, not impersonate it. WaitNamedPipe doesn't reserve
/// an instance: the toolbar badge and popup can race to open the same pipe.
pub fn open_pipe(name: &[u16], timeout_ms: u32) -> Option<Handle> {
    let deadline = Instant::now() + Duration::from_millis(u64::from(timeout_ms));
    loop {
        // SAFETY: `name` is NUL-terminated and outlives the calls. `Handle`
        // owns a successful result. On failure read the last error at once.
        unsafe {
            let raw = CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                null_mut(),
            );
            if raw != INVALID_HANDLE_VALUE {
                return Handle::new(raw);
            }
            if GetLastError() != ERROR_PIPE_BUSY {
                return None;
            }
            let left = deadline.checked_duration_since(Instant::now())?;
            // Zero would use the pipe's default timeout, not a short wait.
            if WaitNamedPipeW(name.as_ptr(), left.as_millis().max(1) as u32) == 0 {
                return None;
            }
        }
    }
}

/// The process's standard input or output, as given by its parent. Not
/// closed: this process does not own them.
pub struct Std(HANDLE);

pub fn stdin() -> Std {
    // SAFETY: plain value in, borrowed handle out (it may be null).
    Std(unsafe { GetStdHandle(STD_INPUT_HANDLE) })
}

pub fn stdout() -> Std {
    // SAFETY: plain value in, borrowed handle out (it may be null).
    Std(unsafe { GetStdHandle(STD_OUTPUT_HANDLE) })
}

/// One synchronous ReadFile or WriteFile. The byte count moved, 0 on failure.
fn sync_io(handle: HANDLE, at: *mut u8, size: u32, writing: bool) -> u32 {
    let mut moved = 0u32;
    // SAFETY: `at` points to `size` bytes owned by the caller's slice
    // (writable when reading); without OVERLAPPED the call completes before
    // returning. A null or invalid handle makes the call fail.
    let ok = unsafe {
        if writing {
            WriteFile(handle, at, size, &mut moved, null_mut())
        } else {
            ReadFile(handle, at, size, &mut moved, null_mut())
        }
    };
    if ok == 0 { 0 } else { moved }
}

/// One overlapped ReadFile or WriteFile that must finish within
/// `timeout_ms`; cancelled otherwise. The byte count moved, 0 on failure.
fn overlapped_io(handle: HANDLE, at: *mut u8, size: u32, writing: bool, timeout_ms: u32) -> u32 {
    let Some(event) = event() else {
        return 0;
    };
    // SAFETY: an all-zero OVERLAPPED is valid.
    let mut op: OVERLAPPED = unsafe { std::mem::zeroed() };
    op.hEvent = event.0;
    let mut moved = 0u32;
    // SAFETY: `at` points to `size` bytes of the caller's slice; `op` and
    // the buffer stay in place until the operation has completed or, after
    // CancelIoEx, until the blocking GetOverlappedResult has seen it end.
    unsafe {
        let started = if writing {
            WriteFile(handle, at, size, null_mut(), &mut op)
        } else {
            ReadFile(handle, at, size, null_mut(), &mut op)
        };
        let ok = if started != 0 {
            GetOverlappedResult(handle, &op, &mut moved, 0)
        } else if GetLastError() == ERROR_IO_PENDING {
            if WaitForSingleObject(event.0, timeout_ms) == WAIT_OBJECT_0 {
                GetOverlappedResult(handle, &op, &mut moved, 0)
            } else {
                CancelIoEx(handle, &op);
                GetOverlappedResult(handle, &op, &mut moved, 1);
                0
            }
        } else {
            0
        };
        if ok == 0 { 0 } else { moved }
    }
}

/// How a transfer runs: on a standard handle, or on a pipe with a timeout.
#[derive(Clone, Copy)]
pub enum Mode {
    Sync,
    Overlapped(u32),
}

fn transfer(handle: HANDLE, buf: *mut u8, len: usize, writing: bool, mode: Mode) -> bool {
    let Ok(mut left) = u32::try_from(len) else {
        return false;
    };
    let mut at = buf;
    while left > 0 {
        let moved = match mode {
            Mode::Sync => sync_io(handle, at, left, writing),
            Mode::Overlapped(timeout) => overlapped_io(handle, at, left, writing, timeout),
        };
        if moved == 0 || moved > left {
            return false;
        }
        left -= moved;
        // SAFETY: `moved` ≤ the bytes left, so `at` stays inside the buffer
        // (or one past its end when the transfer is done).
        at = unsafe { at.add(moved as usize) };
    }
    true
}

/// Something to read from or write to: a pipe we own or a standard handle.
pub trait Raw {
    fn raw(&self) -> HANDLE;
}

impl Raw for Handle {
    fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Raw for Std {
    fn raw(&self) -> HANDLE {
        self.0
    }
}

/// Fills `buf`. False on failure, end of stream or timeout.
pub fn read(handle: &impl Raw, buf: &mut [u8], mode: Mode) -> bool {
    transfer(handle.raw(), buf.as_mut_ptr(), buf.len(), false, mode)
}

/// Writes all of `buf`. False on failure or timeout.
pub fn write(handle: &impl Raw, buf: &[u8], mode: Mode) -> bool {
    // WriteFile only reads through the pointer.
    transfer(handle.raw(), buf.as_ptr().cast_mut(), buf.len(), true, mode)
}

#[cfg(test)]
mod tests {
    use crate::acl;
    use windows_sys::Win32::Foundation::GENERIC_ALL;
    use windows_sys::Win32::Security::{
        CONTAINER_INHERIT_ACE, INHERIT_ONLY_ACE, OBJECT_INHERIT_ACE,
    };
    use windows_sys::Win32::Storage::FileSystem::FILE_ALL_ACCESS;

    #[test]
    fn acl_constants_match_the_sdk() {
        assert_eq!(u32::from(acl::OBJECT_INHERIT_ACE), OBJECT_INHERIT_ACE);
        assert_eq!(u32::from(acl::CONTAINER_INHERIT_ACE), CONTAINER_INHERIT_ACE);
        assert_eq!(u32::from(acl::INHERIT_ONLY_ACE), INHERIT_ONLY_ACE);
        assert_eq!(acl::FILE_ALL_ACCESS, FILE_ALL_ACCESS);
        assert_eq!(acl::GENERIC_ALL, GENERIC_ALL);
    }

    #[test]
    fn reads_this_users_sid_and_session() {
        let user = super::current_user().unwrap();
        assert!(user.starts_with("S-1-5-"), "{user}");
        assert!(super::current_session().is_some());
        assert_eq!(
            super::process_user(super::current_process_id()).as_deref(),
            Some(&*user)
        );
    }
}
