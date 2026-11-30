//! The built program on Windows: the broker as the WinUI app starts it, the
//! relay as Chrome starts it, and the vault folder checks. The WinUI UI tests
//! (`apps/windows/tests/Keyshoal.UiTests`) run it against the real app.
#![cfg(windows)]

use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const HOST: &str = env!("CARGO_BIN_EXE_keyshoal-chrome-host");
const ORIGIN: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop/";
const UNAVAILABLE: &[u8] =
    br#"{"error":"Open the Keyshoal desktop app and check that its Chrome bridge is running."}"#;
const REQUEST: &[u8] = br#"{"action":"list","origin":"https://example.com"}"#;

fn frame(body: &[u8]) -> Vec<u8> {
    [&(body.len() as u32).to_le_bytes()[..], body].concat()
}

fn run(args: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(HOST)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let _ = stdin.write_all(input);
    drop(stdin);
    child.wait_with_output().unwrap()
}

fn code(args: &[&str]) -> Option<i32> {
    run(args, b"").status.code()
}

/// A broker whose parent is this test process; its requests reach `answer`.
struct Broker {
    child: Child,
    requests: mpsc::Receiver<Vec<u8>>,
}

impl Broker {
    fn start(answer: impl Fn(&[u8]) -> Vec<u8> + Send + 'static) -> Broker {
        let mut child = Command::new(HOST)
            .args(["--broker", &std::process::id().to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut output = child.stdout.take().unwrap();
        let mut input = child.stdin.take().unwrap();
        let mut ready = [0u8];
        output.read_exact(&mut ready).unwrap();
        assert_eq!(&ready, b"R", "the broker did not say it listens");
        let (sent, requests) = mpsc::channel();
        thread::spawn(move || {
            loop {
                let mut header = [0u8; 4];
                if output.read_exact(&mut header).is_err() {
                    return;
                }
                let mut body = vec![0u8; u32::from_le_bytes(header) as usize];
                if output.read_exact(&mut body).is_err() {
                    return;
                }
                let reply = answer(&body);
                let _ = sent.send(body);
                if input.write_all(&reply).is_err() || input.flush().is_err() {
                    return;
                }
            }
        });
        Broker { child, requests }
    }
}

impl Drop for Broker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// One test: the pipe name is per user and session, so only one broker may
/// run at a time.
#[test]
fn broker_and_relay() {
    // No broker yet: the relay's own error.
    let out = run(&[ORIGIN], &frame(REQUEST));
    assert!(out.status.success(), "{:?}", out.status);
    assert_eq!(out.stdout, frame(UNAVAILABLE));

    // Bad parent IDs.
    for parent in ["", "0", "abc", "12x", "-1", "+5", " 5", "99999999999"] {
        let start = Instant::now();
        assert_eq!(code(&["--broker", parent]), Some(1), "{parent:?}");
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    let broker = Broker::start(|request| {
        if request == b"{\"big\":1}" {
            frame(&vec![b' '; 512 * 1024])
        } else {
            if request == b"{\"busy\":1}" {
                thread::sleep(Duration::from_millis(400));
            }
            frame(br#"{"entries":[]}"#)
        }
    });
    // A request and its reply, also with Chrome's --parent-window argument.
    for args in [&[ORIGIN][..], &[ORIGIN, "--parent-window=0"]] {
        let out = run(args, &frame(REQUEST));
        assert!(out.status.success(), "{args:?}: {:?}", out.status);
        assert_eq!(out.stdout, frame(br#"{"entries":[]}"#));
        assert!(out.stderr.is_empty());
        assert_eq!(broker.requests.recv().unwrap(), REQUEST);
    }
    // The largest request and reply.
    let out = run(&[ORIGIN], &frame(&vec![b' '; 4096]));
    assert_eq!(out.stdout, frame(br#"{"entries":[]}"#));
    assert_eq!(broker.requests.recv().unwrap().len(), 4096);
    let out = run(&[ORIGIN], &frame(b"{\"big\":1}"));
    assert_eq!(out.stdout.len(), 4 + 512 * 1024);
    broker.requests.recv().unwrap();

    // Several Chrome requests can wait for the same single-instance pipe.
    // Hold the first reply so the other relays contend for it on release.
    let clients: Vec<_> = (0..6)
        .map(|_| thread::spawn(|| run(&[ORIGIN], &frame(b"{\"busy\":1}"))))
        .collect();
    for client in clients {
        let out = client.join().unwrap();
        assert!(out.status.success(), "{:?}", out.status);
        assert_eq!(out.stdout, frame(br#"{"entries":[]}"#));
        assert_eq!(broker.requests.recv().unwrap(), b"{\"busy\":1}");
    }

    // Bad origins and requests never reach the broker.
    for args in [
        &["https://example.com/"][..],
        &[&ORIGIN[..ORIGIN.len() - 1]],
    ] {
        let out = run(args, &frame(REQUEST));
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(out.stdout.is_empty());
    }
    let mut truncated = frame(REQUEST);
    truncated.pop();
    for input in [vec![], frame(b"x"), frame(&[b' '; 4097]), truncated] {
        let out = run(&[ORIGIN], &input);
        assert_eq!(out.status.code(), Some(1), "{input:?}");
        assert!(out.stdout.is_empty());
    }
    assert!(broker.requests.try_recv().is_err());

    // A second broker cannot take the pipe.
    let second = run(&["--broker", &std::process::id().to_string()], b"");
    assert_eq!(second.status.code(), Some(1));
    assert!(second.stdout.is_empty());

    // The broker still serves after all that.
    let out = run(&[ORIGIN], &frame(REQUEST));
    assert_eq!(out.stdout, frame(br#"{"entries":[]}"#));
    drop(broker);

    // A broker whose app breaks the framing ends; the relay reports it.
    let broken = Broker::start(|_| frame(b"x"));
    let out = run(&[ORIGIN], &frame(REQUEST));
    assert_eq!(out.stdout, frame(UNAVAILABLE));
    drop(broken);

    // A broker ends with its parent, the app.
    let mut parent = Command::new("cmd")
        .args(["/c", "ping -n 3 127.0.0.1 >nul"])
        .spawn()
        .unwrap();
    let mut orphan = Command::new(HOST)
        .args(["--broker", &parent.id().to_string()])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    parent.wait().unwrap();
    let start = Instant::now();
    loop {
        if let Some(status) = orphan.try_wait().unwrap() {
            assert_eq!(status.code(), Some(1));
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the broker outlived its parent"
        );
        thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn private_directory_and_check_vault() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("Keyshoal with spaces");
    let dir_arg = dir.to_str().unwrap();
    // Created private, then accepted as it is.
    assert_eq!(code(&["--private-directory", dir_arg]), Some(0));
    assert!(dir.is_dir());
    assert_eq!(code(&["--private-directory", dir_arg]), Some(0));
    // A file written inside inherits the private ACL.
    let vault = dir.join("keyshoal-v3.vault");
    fs::write(&vault, b"x").unwrap();
    let vault_arg = vault.to_str().unwrap();
    assert_eq!(code(&["--check-vault", vault_arg]), Some(0));
    // A folder for --check-vault, a file for --private-directory, nothing.
    assert_eq!(code(&["--check-vault", dir_arg]), Some(1));
    assert_eq!(code(&["--private-directory", vault_arg]), Some(1));
    let missing = dir.join("missing");
    assert_eq!(code(&["--check-vault", missing.to_str().unwrap()]), Some(1));
    // Granting the Users group read access makes the file not private.
    let status = Command::new("icacls")
        .arg(&vault)
        .arg("/grant")
        .arg("*S-1-5-32-545:(R)")
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(code(&["--check-vault", vault_arg]), Some(1));
    // An existing ordinary folder is refused and left as it is.
    let shared = temp.path().join("Existing non-Keyshoal directory");
    fs::create_dir(&shared).unwrap();
    let before = acl(&shared);
    assert_eq!(
        code(&["--private-directory", shared.to_str().unwrap()]),
        Some(1)
    );
    assert_eq!(acl(&shared), before);
    // A junction to the private folder is refused.
    let junction = temp.path().join("junction");
    let status = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(&junction)
        .arg(&dir)
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(
        code(&["--private-directory", junction.to_str().unwrap()]),
        Some(1)
    );
    // Wrong argument counts fall through to the origin check.
    assert_eq!(code(&["--private-directory"]), Some(1));
    assert_eq!(code(&["--check-vault", vault_arg, "extra"]), Some(1));
    assert_eq!(code(&[]), Some(1));
}

fn acl(path: &Path) -> String {
    let out = Command::new("icacls").arg(path).output().unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}
