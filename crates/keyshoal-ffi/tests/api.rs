//! The app-facing API end to end, with real files in temporary directories.

use std::sync::Arc;

use keyshoal_ffi::*;

const PASS: &str = "Fixture passphrase, never in use";

fn dir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn open(dir: &tempfile::TempDir) -> Arc<Keyshoal> {
    Keyshoal::new(dir.path().join("vault").to_str().unwrap().to_owned()).unwrap()
}

fn login(title: &str, password: &str) -> LoginInput {
    LoginInput {
        title: title.into(),
        origin: "https://login.example.test/signin".into(),
        username: "fixture".into(),
        password: password.into(),
    }
}

/// One exchange between two app instances, moving the packets by hand as a mobile app would.
fn exchange(a: &Keyshoal, b: &Keyshoal, peer: &str) {
    let client = a.sync_initiate(peer.into()).unwrap();
    let server = b.sync_respond().unwrap();
    while !client.is_finished() || !server.is_finished() {
        if let Some(packet) = client.next_packet() {
            assert!(packet.len() as u64 <= server.max_incoming());
            server.receive(packet).unwrap();
        }
        if let Some(packet) = server.next_packet() {
            client.receive(packet).unwrap();
        }
    }
}

#[test]
fn lifecycle_kit_logins_and_files() {
    let d = dir();
    let app = open(&d);
    assert_eq!(app.state(), VaultState::NoVault);
    assert!(matches!(
        app.unlock(PASS.into()),
        Err(KeyshoalError::NoVault)
    ));
    assert!(matches!(
        app.create("short".into(), "Home".into()),
        Err(KeyshoalError::Input(_))
    ));
    let kit = app.create(PASS.into(), "Home".into()).unwrap();
    assert!(matches!(
        app.create(PASS.into(), "Again".into()),
        Err(KeyshoalError::VaultExists)
    ));
    assert_eq!(app.state(), VaultState::Unlocked);
    assert_eq!(kit.vault_name, "Home");
    assert_eq!(kit.groups.len(), 14);
    assert_eq!(kit.recovery_key, kit.groups.join("-"));
    assert!(kit.qr_payload.starts_with("keyshoal-recovery:"));
    check_recovery_key(kit.qr_payload.clone()).unwrap();
    let positions = app.kit_check_positions().unwrap();
    let typed: Vec<String> = positions
        .iter()
        .map(|&p| kit.groups[p as usize].to_lowercase())
        .collect();
    assert!(app.check_kit_groups(positions.clone(), typed).unwrap());
    assert!(
        !app.check_kit_groups(positions, vec!["0000".into(), "0000".into()])
            .unwrap()
    );

    let id = app
        .save(login("Fixture", "fixture password"), None)
        .unwrap();
    assert!(matches!(
        app.save(login("", "x"), None),
        Err(KeyshoalError::Input(_))
    ));
    let list = app.list().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].origin, "https://login.example.test");
    assert_eq!(app.search("FIXTURE".into()).unwrap().len(), 1);
    assert_eq!(app.reveal(id.clone(), None).unwrap(), "fixture password");
    let fill = app.fill_answer(format!(
        r#"{{"action":"fill","origin":"https://login.example.test","id":"{id}"}}"#
    ));
    assert_eq!(
        fill,
        r#"{"password":"fixture password","username":"fixture"}"#
    );

    // Files on disk hold no plaintext.
    let vault_dir = d.path().join("vault");
    for entry in std::fs::read_dir(&vault_dir).unwrap() {
        let bytes = std::fs::read(entry.unwrap().path()).unwrap();
        for secret in [
            "fixture password",
            "Fixture",
            PASS,
            &kit.recovery_key.replace('-', ""),
        ] {
            assert!(!bytes.windows(secret.len()).any(|w| w == secret.as_bytes()));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&vault_dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        for name in ["keyshoal-v3.vault", "keyshoal-v3.keys"] {
            assert_eq!(
                std::fs::metadata(vault_dir.join(name))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
    }

    app.lock();
    assert_eq!(app.state(), VaultState::Locked);
    assert!(matches!(app.list(), Err(KeyshoalError::Locked)));
    assert!(
        app.fill_answer(r#"{"action":"list","origin":"https://login.example.test"}"#.into())
            .contains("unlock")
    );
    assert!(matches!(
        app.unlock("wrong fixture passphrase".into()),
        Err(KeyshoalError::WrongPassphrase)
    ));
    // A fresh object on the same directory unlocks with the passphrase alone.
    let again = open(&d);
    again.unlock(PASS.into()).unwrap();
    assert_eq!(again.reveal(id.clone(), None).unwrap(), "fixture password");
    assert_eq!(
        again.emergency_kit().unwrap().recovery_key,
        kit.recovery_key
    );
    again.delete_login(id.clone()).unwrap();
    assert!(again.list().unwrap().is_empty());

    again.delete_vault().unwrap();
    assert_eq!(again.state(), VaultState::NoVault);
    assert_eq!(std::fs::read_dir(&vault_dir).unwrap().count(), 0);
}

#[test]
fn join_sync_conflict_and_passphrase_change_between_two_apps() {
    let (da, db) = (dir(), dir());
    let (a, b) = (open(&da), open(&db));
    a.create(PASS.into(), "Home".into()).unwrap();
    let id = a.save(login("Shared", "base"), None).unwrap();
    let code = a.setup_code().unwrap();
    check_setup_code(code.clone()).unwrap();
    assert!(matches!(
        b.join(code.clone(), "wrong fixture passphrase".into()),
        Err(KeyshoalError::WrongPassphrase)
    ));
    b.join(code, PASS.into()).unwrap();
    assert!(b.list().unwrap().is_empty());
    assert_eq!(b.sync_status().mode, SyncMode::Offline);
    let revision = b.sync_status().revision;
    exchange(&b, &a, "a");
    assert!(b.sync_status().revision > revision);
    assert_eq!(b.reveal(id.clone(), None).unwrap(), "base");
    let status = b.sync_status();
    assert_eq!(
        (status.mode, status.peers, status.matched),
        (SyncMode::Synced, 1, 1)
    );
    b.save(login("Local", "x"), None).unwrap();
    assert_eq!(b.sync_status().mode, SyncMode::Pending);

    // A conflict and its resolution.
    a.save(login("Shared", "from A"), Some(id.clone())).unwrap();
    b.save(login("Shared", "from B"), Some(id.clone())).unwrap();
    exchange(&a, &b, "b");
    let entry = a.list().unwrap().into_iter().find(|e| e.id == id).unwrap();
    assert!(entry.conflict);
    assert!(matches!(
        a.reveal(id.clone(), None),
        Err(KeyshoalError::Conflict(_))
    ));
    let versions = a.versions(id.clone()).unwrap();
    assert_eq!(versions.len(), 2);
    let pick = versions
        .iter()
        .find(|v| a.reveal(id.clone(), Some(v.version.clone())).unwrap() == "from B")
        .unwrap();
    assert!(matches!(
        a.resolve_conflict(id.clone(), pick.version.clone(), "stale".into()),
        Err(KeyshoalError::Conflict(_))
    ));
    a.resolve_conflict(id.clone(), pick.version.clone(), entry.stamp)
        .unwrap();
    exchange(&b, &a, "a");
    assert_eq!(b.reveal(id.clone(), None).unwrap(), "from B");

    // A passphrase change on A reaches B, which rewrites its key file.
    a.change_passphrase(PASS.into(), "Second fixture passphrase".into())
        .unwrap();
    exchange(&b, &a, "a");
    let status = b.passphrase_status().unwrap();
    assert!(status.updated_from_sync);
    b.lock();
    assert!(matches!(
        b.unlock(PASS.into()),
        Err(KeyshoalError::WrongPassphrase)
    ));
    b.unlock("Second fixture passphrase".into()).unwrap();
    assert!(!b.passphrase_status().unwrap().updated_from_sync);

    // Forgot passphrase on B: same vault, A keeps syncing and takes the new one.
    b.lock();
    let kit = a.emergency_kit().unwrap();
    assert!(matches!(
        b.recover("0000".into(), "Recovered fixture passphrase".into()),
        Err(KeyshoalError::Input(_))
    ));
    b.recover(
        kit.recovery_key.to_lowercase().replace('-', " "),
        "Recovered fixture passphrase".into(),
    )
    .unwrap();
    exchange(&a, &b, "b");
    a.lock();
    a.unlock("Recovered fixture passphrase".into()).unwrap();
    assert_eq!(a.reveal(id, None).unwrap(), "from B");
}

#[test]
fn rotation_replaces_the_vault_and_old_peers_are_refused() {
    let (da, db) = (dir(), dir());
    let (a, b) = (open(&da), open(&db));
    let old_kit = a.create(PASS.into(), "Home".into()).unwrap();
    let mut input = login("Kept", "kept secret");
    input.origin.clear();
    a.save(input, None).unwrap();
    b.join(a.setup_code().unwrap(), PASS.into()).unwrap();
    exchange(&b, &a, "a");
    assert!(matches!(
        a.rotate_recovery_key("wrong fixture passphrase".into()),
        Err(KeyshoalError::WrongPassphrase)
    ));
    let rotated = a.rotate_recovery_key(PASS.into()).unwrap();
    assert_eq!(rotated.moved, 1);
    assert_ne!(rotated.kit.recovery_key, old_kit.recovery_key);
    assert_eq!(a.list().unwrap()[0].title, "Kept");
    // The old peer's packets no longer authenticate.
    let client = b.sync_initiate("a".into()).unwrap();
    let server = a.sync_respond().unwrap();
    assert!(matches!(
        server.receive(client.next_packet().unwrap()),
        Err(KeyshoalError::Sync(_))
    ));
    // After a reopen the rotated vault is the one on disk.
    a.lock();
    let reopened = open(&da);
    reopened.unlock(PASS.into()).unwrap();
    assert_eq!(
        reopened.emergency_kit().unwrap().recovery_key,
        rotated.kit.recovery_key
    );
    // B deletes its old vault and joins the new one.
    b.delete_vault().unwrap();
    b.join(reopened.setup_code().unwrap(), PASS.into()).unwrap();
    exchange(&b, &reopened, "a");
    let kept = &b.list().unwrap()[0];
    assert_eq!(kept.title, "Kept");
    assert!(kept.origin.is_empty());
    assert_eq!(b.reveal(kept.id.clone(), None).unwrap(), "kept secret");
}

#[test]
fn an_interrupted_rotation_is_finished_on_the_next_open() {
    let d = dir();
    let app = open(&d);
    app.create(PASS.into(), "Home".into()).unwrap();
    app.save(login("Kept", "kept"), None).unwrap();
    let vault_dir = d.path().join("vault");
    let old_keys = std::fs::read(vault_dir.join("keyshoal-v3.keys")).unwrap();
    app.rotate_recovery_key(PASS.into()).unwrap();
    // Simulate a crash after the store was written but before the key file moved.
    let new_keys = std::fs::read(vault_dir.join("keyshoal-v3.keys")).unwrap();
    std::fs::write(vault_dir.join("keyshoal-v3.keys.pending"), &new_keys).unwrap();
    std::fs::write(vault_dir.join("keyshoal-v3.keys"), &old_keys).unwrap();
    let reopened = open(&d);
    reopened.unlock(PASS.into()).unwrap();
    assert_eq!(reopened.list().unwrap()[0].title, "Kept");
    assert!(!vault_dir.join("keyshoal-v3.keys.pending").exists());
    // A stale pending file that matches nothing is discarded.
    std::fs::write(vault_dir.join("keyshoal-v3.keys.pending"), &old_keys).unwrap();
    open(&d).unlock(PASS.into()).unwrap();
    assert!(!vault_dir.join("keyshoal-v3.keys.pending").exists());
}

#[test]
fn free_functions() {
    assert_eq!(generate_password(28).unwrap().len(), 28);
    assert!(generate_password(19).is_err());
    assert_eq!(
        normalize_origin("https://Example.test:443/x".into()).unwrap(),
        "https://example.test"
    );
    assert!(normalize_origin("javascript:alert(1)".into()).is_err());
    assert!(check_setup_code("keyshoal-v2:00".into()).is_err());
    assert!(check_recovery_key("ABCD".into()).is_err());
    assert!(!core_version().is_empty());
    assert!(Keyshoal::new("relative/path".into()).is_err());
}

#[cfg(feature = "lan")]
#[test]
fn lan_starts_and_stops() {
    let d = dir();
    let app = open(&d);
    app.create(PASS.into(), "Home".into()).unwrap();
    app.lan_start().unwrap();
    assert!(app.sync_status().lan_running);
    app.lan_sync_now();
    app.lan_stop();
    app.lan_sync_now();
    assert!(!app.sync_status().lan_running);
}

#[test]
fn debug_output_never_shows_a_password_or_the_recovery_key() {
    let d = dir();
    let app = open(&d);
    let kit = app.create(PASS.into(), "Home".into()).unwrap();
    let input = login("Fixture", "debug-secret-password");
    let printed = format!("{input:?} {kit:?}");
    assert!(!printed.contains("debug-secret-password"));
    for group in &kit.groups {
        assert!(!printed.contains(group.as_str()), "{printed}");
    }
    assert!(printed.contains("Fixture") && printed.contains("Home"));
}

#[cfg(unix)]
#[test]
fn a_sync_step_that_cannot_be_written_leaves_memory_and_disk_unchanged() {
    use std::os::unix::fs::PermissionsExt;
    let (da, db) = (dir(), dir());
    let (a, b) = (open(&da), open(&db));
    a.create(PASS.into(), "Home".into()).unwrap();
    b.join(a.setup_code().unwrap(), PASS.into()).unwrap();
    exchange(&b, &a, "a");
    a.save(login("Arrives by sync", "x"), None).unwrap();
    let vault = db.path().join("vault");
    std::fs::set_permissions(&vault, std::fs::Permissions::from_mode(0o500)).unwrap();
    if std::fs::write(vault.join("probe"), b"x").is_ok() {
        std::fs::set_permissions(&vault, std::fs::Permissions::from_mode(0o700)).unwrap();
        eprintln!("skipped: running as a user who can write a read-only directory");
        return;
    }
    let client = b.sync_initiate("a".into()).unwrap();
    let server = a.sync_respond().unwrap();
    server.receive(client.next_packet().unwrap()).unwrap();
    let failed = client.receive(server.next_packet().unwrap());
    std::fs::set_permissions(&vault, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(
        matches!(failed, Err(KeyshoalError::Storage(_))),
        "{failed:?}"
    );
    assert!(
        b.list().unwrap().is_empty(),
        "the merge was rolled back in memory"
    );
    // The next local save must not write the rolled-back events either.
    b.save(login("Local", "y"), None).unwrap();
    b.lock();
    let reopened = open(&db);
    reopened.unlock(PASS.into()).unwrap();
    let titles: Vec<String> = reopened
        .list()
        .unwrap()
        .into_iter()
        .map(|e| e.title)
        .collect();
    assert_eq!(titles, ["Local"]);
}

#[test]
fn temporary_files_never_follow_a_planted_link_and_are_cleaned_up() {
    let d = dir();
    let app = open(&d);
    app.create(PASS.into(), "Home".into()).unwrap();
    let vault = d.path().join("vault");
    let outside = d.path().join("outside.txt");
    std::fs::write(&outside, b"untouched").unwrap();
    #[cfg(unix)]
    for name in ["keyshoal-v3.vault.tmp", "keyshoal-v3.keys.tmp"] {
        std::os::unix::fs::symlink(&outside, vault.join(name)).unwrap();
    }
    app.save(login("Fixture", "x"), None).unwrap();
    app.change_passphrase(PASS.into(), "Second fixture passphrase".into())
        .unwrap();
    assert_eq!(std::fs::read(&outside).unwrap(), b"untouched");
    // A leftover temporary file from an interrupted write is removed on open.
    std::fs::write(
        vault.join(".keyshoal-v3.vault.0011223344556677.tmp"),
        b"partial",
    )
    .unwrap();
    open(&d).unlock("Second fixture passphrase".into()).unwrap();
    let left: Vec<String> = std::fs::read_dir(&vault)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with('.'))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[cfg(feature = "lan")]
#[test]
fn lan_runs_only_while_unlocked_and_stops_on_delete() {
    let d = dir();
    let app = open(&d);
    app.lan_start().unwrap();
    assert!(
        !app.sync_status().lan_running,
        "nothing to advertise without a vault"
    );
    app.create(PASS.into(), "Home".into()).unwrap();
    assert!(app.sync_status().lan_running, "starts once unlocked");
    app.lock();
    assert!(
        !app.sync_status().lan_running,
        "stops advertising while locked"
    );
    app.unlock(PASS.into()).unwrap();
    assert!(app.sync_status().lan_running, "restarts on unlock");
    app.delete_vault().unwrap();
    assert!(!app.sync_status().lan_running);
    assert_eq!(app.state(), VaultState::NoVault);
}

#[cfg(feature = "lan")]
#[test]
fn polling_status_while_starting_and_stopping_lan_does_not_deadlock() {
    let d = dir();
    let app = open(&d);
    app.create(PASS.into(), "Home".into()).unwrap();
    let (done, finished) = std::sync::mpsc::channel();
    let poller = app.clone();
    let done_poll = done.clone();
    std::thread::spawn(move || {
        for _ in 0..20_000 {
            let _ = poller.sync_status();
        }
        done_poll.send("poll").unwrap();
    });
    let toggler = app.clone();
    std::thread::spawn(move || {
        for _ in 0..8 {
            toggler.lan_start().unwrap();
            let _ = toggler.sync_status();
            toggler.lan_stop();
        }
        done.send("toggle").unwrap();
    });
    for _ in 0..2 {
        finished
            .recv_timeout(std::time::Duration::from_secs(60))
            .expect("deadlock: a thread did not finish");
    }
}

#[cfg(feature = "lan")]
#[test]
fn lock_and_delete_drop_the_keys_at_once_and_stop_lan_in_the_background() {
    let d = dir();
    let app = open(&d);
    app.create(PASS.into(), "Home".into()).unwrap();
    app.lan_start().unwrap();
    assert!(app.sync_status().lan_running);
    let started = std::time::Instant::now();
    app.lock();
    assert!(
        started.elapsed() < std::time::Duration::from_millis(300),
        "lock blocked for {:?}",
        started.elapsed()
    );
    assert!(
        app.fill_answer(r#"{"action":"list","origin":"https://login.example.test"}"#.into())
            .contains("unlock")
    );
    assert!(!app.sync_status().lan_running);
    // Unlocking right away starts a new transport while the old one stops.
    app.unlock(PASS.into()).unwrap();
    assert!(app.sync_status().lan_running);
    let started = std::time::Instant::now();
    app.delete_vault().unwrap();
    assert!(
        started.elapsed() < std::time::Duration::from_millis(300),
        "delete blocked for {:?}",
        started.elapsed()
    );
    assert_eq!(app.state(), VaultState::NoVault);
    assert!(!app.sync_status().lan_running);
}

#[test]
fn vault_files_are_never_read_through_a_link_or_from_a_non_regular_file() {
    let d = dir();
    let app = open(&d);
    app.create(PASS.into(), "Home".into()).unwrap();
    app.lock();
    let vault = d.path().join("vault");
    #[cfg(unix)]
    {
        let moved = d.path().join("elsewhere.vault");
        std::fs::rename(vault.join("keyshoal-v3.vault"), &moved).unwrap();
        std::os::unix::fs::symlink(&moved, vault.join("keyshoal-v3.vault")).unwrap();
        assert!(matches!(
            app.unlock(PASS.into()),
            Err(KeyshoalError::Storage(_))
        ));
        std::fs::remove_file(vault.join("keyshoal-v3.vault")).unwrap();
        std::fs::rename(&moved, vault.join("keyshoal-v3.vault")).unwrap();
        app.unlock(PASS.into()).unwrap();
        app.lock();
    }
    // A directory where the key file belongs is refused too.
    let keys = std::fs::read(vault.join("keyshoal-v3.keys")).unwrap();
    std::fs::remove_file(vault.join("keyshoal-v3.keys")).unwrap();
    std::fs::create_dir(vault.join("keyshoal-v3.keys")).unwrap();
    assert!(matches!(
        app.unlock(PASS.into()),
        Err(KeyshoalError::Storage(_))
    ));
    std::fs::remove_dir(vault.join("keyshoal-v3.keys")).unwrap();
    std::fs::write(vault.join("keyshoal-v3.keys"), keys).unwrap();
    app.unlock(PASS.into()).unwrap();
}

#[cfg(feature = "lan")]
#[test]
#[ignore = "needs multicast on the host; run with --ignored"]
fn pausing_and_resuming_lan_is_counted_as_the_same_peer() {
    use std::time::{Duration, Instant};
    let (da, db) = (dir(), dir());
    let (a, b) = (open(&da), open(&db));
    a.create(PASS.into(), "Home".into()).unwrap();
    b.join(a.setup_code().unwrap(), PASS.into()).unwrap();
    a.lan_start().unwrap();
    b.lan_start().unwrap();
    let wait = |what: &str, done: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(40);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            a.lan_sync_now();
            std::thread::sleep(Duration::from_millis(200));
        }
    };
    wait("A to sync with B", &|| {
        a.sync_status().peers == 1 && a.sync_status().mode == SyncMode::Synced
    });
    // Pause and resume B: A must still count one peer, not two.
    b.lan_stop();
    b.lan_start().unwrap();
    b.save(login("After resume", "x"), None).unwrap();
    wait("A to get B's change after the resume", &|| {
        a.list().unwrap().len() == 1
    });
    let until = Instant::now() + Duration::from_secs(5);
    while Instant::now() < until {
        let peers = a.sync_status().peers;
        assert!(
            peers <= 1,
            "B counted {peers} times after a pause and resume"
        );
        a.lan_sync_now();
        std::thread::sleep(Duration::from_millis(200));
    }
    a.lan_stop();
    b.lan_stop();
}

#[test]
fn state_and_lock_never_wait_for_a_kdf_and_a_lock_during_it_wins() {
    use std::time::{Duration, Instant};
    let d = dir();
    let app = open(&d);
    app.create(PASS.into(), "Home".into()).unwrap();
    app.lock();
    // How long one unlock takes here, to know the next one is mid-KDF.
    let started = Instant::now();
    app.unlock(PASS.into()).unwrap();
    let kdf = started.elapsed();
    app.lock();
    assert!(
        kdf > Duration::from_millis(60),
        "the KDF is too fast to test against: {kdf:?}"
    );

    let worker = app.clone();
    let unlocking = std::thread::spawn(move || worker.unlock(PASS.into()));
    std::thread::sleep(kdf / 4);
    let started = Instant::now();
    assert_eq!(app.state(), VaultState::Locked);
    let _ = app.sync_status();
    app.lock();
    let waited = started.elapsed();
    assert!(
        waited < kdf / 4,
        "state/lock waited {waited:?} for a {kdf:?} KDF"
    );
    assert!(
        matches!(unlocking.join().unwrap(), Err(KeyshoalError::Locked)),
        "the lock must cancel the unlock"
    );
    assert_eq!(app.state(), VaultState::Locked);
    assert!(matches!(app.list(), Err(KeyshoalError::Locked)));

    // The same for a passphrase change: the lock wins, and nothing changes on disk.
    app.unlock(PASS.into()).unwrap();
    let worker = app.clone();
    let changing = std::thread::spawn(move || {
        worker.change_passphrase(PASS.into(), "Second fixture passphrase".into())
    });
    std::thread::sleep(kdf / 4);
    let started = Instant::now();
    app.lock();
    assert!(started.elapsed() < kdf / 4);
    assert!(matches!(
        changing.join().unwrap(),
        Err(KeyshoalError::Locked)
    ));
    app.unlock(PASS.into()).unwrap();

    // And create: a delete during its KDF wins.
    let fresh_dir = dir();
    let fresh = open(&fresh_dir);
    let worker = fresh.clone();
    let creating = std::thread::spawn(move || worker.create(PASS.into(), "Home".into()));
    std::thread::sleep(kdf / 4);
    let started = Instant::now();
    assert_eq!(fresh.state(), VaultState::NoVault);
    fresh.delete_vault().unwrap();
    assert!(started.elapsed() < kdf / 4);
    assert!(matches!(
        creating.join().unwrap(),
        Err(KeyshoalError::Locked)
    ));
    assert_eq!(fresh.state(), VaultState::NoVault);
}

#[test]
fn a_passphrase_change_applies_to_changes_synced_during_its_kdf() {
    let (da, db) = (dir(), dir());
    let (a, b) = (open(&da), open(&db));
    a.create(PASS.into(), "Home".into()).unwrap();
    b.join(a.setup_code().unwrap(), PASS.into()).unwrap();
    exchange(&b, &a, "a");
    let worker = a.clone();
    let changing = std::thread::spawn(move || {
        worker.change_passphrase(PASS.into(), "Second fixture passphrase".into())
    });
    // Sync a new login into A while its KDF runs.
    b.save(login("Synced meanwhile", "x"), None).unwrap();
    exchange(&a, &b, "b");
    changing.join().unwrap().unwrap();
    assert_eq!(a.list().unwrap().len(), 1, "the synced login is kept");
    a.lock();
    a.unlock("Second fixture passphrase".into()).unwrap();
    assert_eq!(a.list().unwrap()[0].title, "Synced meanwhile");
}
