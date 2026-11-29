//! The built relay against a stand-in for the GTK app's socket, as Chrome
//! runs it. `crates/keyshoal-gtk/src/bridge.rs` tests it against the real
//! bridge.
#![cfg(unix)]

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// The relay under test. `KEYSHOAL_TEST_RELAY` runs these tests against
/// another build, such as the C relay this one replaced.
fn relay_binary() -> PathBuf {
    std::env::var_os("KEYSHOAL_TEST_RELAY")
        .map(PathBuf::from)
        .unwrap_or_else(|| env!("CARGO_BIN_EXE_keyshoal-chrome-host").into())
}
const ORIGIN: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
const UNAVAILABLE: &[u8] =
    br#"{"error":"Open the Keyshoal desktop app and check that its Chrome bridge is running."}"#;
const REQUEST: &[u8] = br#"{"action":"list","origin":"https://example.com"}"#;

fn frame(body: &[u8]) -> Vec<u8> {
    [&(body.len() as u32).to_le_bytes()[..], body].concat()
}

/// A private runtime directory, as systemd makes `/run/user/<uid>`.
struct Runtime {
    dir: tempfile::TempDir,
}

impl Runtime {
    fn new() -> Runtime {
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        Runtime { dir }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn socket(&self) -> PathBuf {
        self.path().join("keyshoal/host.sock")
    }

    /// Listens where the app does, with the app's folder mode.
    fn listen(&self) -> UnixListener {
        let dir = self.path().join("keyshoal");
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        UnixListener::bind(self.socket()).unwrap()
    }
}

/// Runs the relay with `args`, `XDG_RUNTIME_DIR` and `input` on stdin.
fn run(args: &[&str], runtime: Option<&Path>, input: &[u8]) -> Output {
    let mut command = Command::new(relay_binary());
    command
        .args(args)
        .env_remove("XDG_RUNTIME_DIR")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(runtime) = runtime {
        command.env("XDG_RUNTIME_DIR", runtime);
    }
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let _ = stdin.write_all(input);
    drop(stdin);
    child.wait_with_output().unwrap()
}

fn relay(runtime: &Runtime, input: &[u8]) -> Output {
    run(&[ORIGIN], Some(runtime.path()), input)
}

/// The app's side of one connection: reads one frame, then does `reply`.
fn serve_one(
    listener: UnixListener,
    reply: impl FnOnce(&mut std::os::unix::net::UnixStream, Vec<u8>) + Send + 'static,
) -> mpsc::Receiver<Vec<u8>> {
    let (sent, received) = mpsc::channel();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut header = [0u8; 4];
        stream.read_exact(&mut header).unwrap();
        let mut body = vec![0u8; u32::from_le_bytes(header) as usize];
        stream.read_exact(&mut body).unwrap();
        sent.send(body.clone()).unwrap();
        reply(&mut stream, body);
    });
    received
}

fn assert_unavailable(out: &Output) {
    assert!(out.status.success(), "{:?}", out.status);
    assert_eq!(out.stdout, frame(UNAVAILABLE));
}

#[test]
fn relays_one_request_and_its_reply() {
    let runtime = Runtime::new();
    let asked = serve_one(runtime.listen(), |stream, _| {
        stream.write_all(&frame(br#"{"entries":[]}"#)).unwrap();
    });
    let out = relay(&runtime, &frame(REQUEST));
    assert!(out.status.success());
    assert_eq!(out.stdout, frame(br#"{"entries":[]}"#));
    assert!(out.stderr.is_empty(), "the relay logs nothing");
    assert_eq!(asked.recv().unwrap(), REQUEST);
}

#[test]
fn chrome_also_passes_extra_arguments() {
    let runtime = Runtime::new();
    let _asked = serve_one(runtime.listen(), |stream, _| {
        stream.write_all(&frame(b"{}")).unwrap();
    });
    let out = run(
        &[ORIGIN, "--parent-window=0"],
        Some(runtime.path()),
        &frame(b"{}"),
    );
    assert!(out.status.success());
    assert_eq!(out.stdout, frame(b"{}"));
}

#[test]
fn the_largest_request_and_reply_pass() {
    let runtime = Runtime::new();
    let asked = serve_one(runtime.listen(), |stream, _| {
        stream.write_all(&frame(&vec![b' '; 512 * 1024])).unwrap();
    });
    let out = relay(&runtime, &frame(&vec![b' '; 4096]));
    assert!(out.status.success());
    assert_eq!(out.stdout.len(), 4 + 512 * 1024);
    assert_eq!(asked.recv().unwrap().len(), 4096);
}

#[test]
fn without_the_app_it_answers_with_its_own_error() {
    let runtime = Runtime::new();
    assert_unavailable(&relay(&runtime, &frame(REQUEST)));
    // No runtime directory, or a relative one.
    assert_unavailable(&run(&[ORIGIN], None, &frame(REQUEST)));
    assert_unavailable(&run(
        &[ORIGIN],
        Some(Path::new("run/user")),
        &frame(REQUEST),
    ));
    // A runtime path too long for a socket address.
    let long = PathBuf::from(format!("/{}", "r".repeat(100)));
    assert_unavailable(&run(&[ORIGIN], Some(&long), &frame(REQUEST)));
}

#[test]
fn a_bad_origin_or_request_exits_1_without_output() {
    let runtime = Runtime::new();
    let listener = runtime.listen();
    listener.set_nonblocking(true).unwrap();
    let id = "a".repeat(32);
    for args in [
        vec![],
        vec!["https://example.com/".to_owned()],
        vec![format!("chrome-extension://{id}")],
        vec![format!("chrome-extension://{}/", "z".repeat(32))],
    ] {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = run(&args, Some(runtime.path()), &frame(REQUEST));
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
    }
    let mut truncated = frame(REQUEST);
    truncated.pop();
    for input in [
        vec![],
        vec![2, 0],
        frame(b"x"),
        frame(&[b' '; 4097]),
        u32::MAX.to_le_bytes().to_vec(),
        truncated,
    ] {
        let out = relay(&runtime, &input);
        assert_eq!(out.status.code(), Some(1), "{input:?}");
        assert!(out.stdout.is_empty());
    }
    // None of them reached the app.
    assert!(listener.accept().is_err());
}

#[test]
fn a_bad_reply_from_the_app_becomes_the_error() {
    for reply in [
        frame(b"x"),
        (512u32 * 1024 + 1).to_le_bytes().to_vec(),
        vec![0, 0],
        [&10u32.to_le_bytes()[..], b"{}"].concat(),
        vec![],
    ] {
        let runtime = Runtime::new();
        let _asked = serve_one(runtime.listen(), move |stream, _| {
            let _ = stream.write_all(&reply);
        });
        assert_unavailable(&relay(&runtime, &frame(REQUEST)));
    }
}

#[test]
fn refuses_a_socket_folder_open_to_others() {
    let runtime = Runtime::new();
    let listener = runtime.listen();
    listener.set_nonblocking(true).unwrap();
    fs::set_permissions(
        runtime.path().join("keyshoal"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    assert_unavailable(&relay(&runtime, &frame(REQUEST)));
    assert!(listener.accept().is_err(), "the relay connected anyway");
    // A symlink to a private folder is refused too.
    let other = Runtime::new();
    fs::rename(runtime.path().join("keyshoal"), other.path().join("real")).unwrap();
    fs::set_permissions(other.path().join("real"), fs::Permissions::from_mode(0o700)).unwrap();
    std::os::unix::fs::symlink(other.path().join("real"), runtime.path().join("keyshoal")).unwrap();
    assert_unavailable(&relay(&runtime, &frame(REQUEST)));
    assert!(listener.accept().is_err(), "the relay followed the symlink");
}

#[test]
fn an_app_that_does_not_answer_times_out_after_3_seconds() {
    let runtime = Runtime::new();
    let _asked = serve_one(runtime.listen(), |_, _| {
        thread::sleep(Duration::from_secs(8))
    });
    let started = Instant::now();
    assert_unavailable(&relay(&runtime, &frame(REQUEST)));
    let took = started.elapsed();
    assert!(
        took >= Duration::from_millis(2900) && took < Duration::from_secs(5),
        "{took:?}"
    );
}

#[test]
fn the_whole_relay_ends_with_sigalrm_after_6_seconds() {
    let runtime = Runtime::new();
    // One reply byte every 2 s never trips the 3-second read timeout.
    let _asked = serve_one(runtime.listen(), |stream, _| {
        for byte in frame(&[b' '; 16]) {
            if stream.write_all(&[byte]).is_err() {
                return;
            }
            thread::sleep(Duration::from_secs(2));
        }
    });
    let started = Instant::now();
    let out = relay(&runtime, &frame(REQUEST));
    let took = started.elapsed();
    assert_eq!(out.status.signal(), Some(14), "{:?}", out.status);
    assert!(out.stdout.is_empty());
    assert!(
        took >= Duration::from_millis(5900) && took < Duration::from_secs(8),
        "{took:?}"
    );
}
