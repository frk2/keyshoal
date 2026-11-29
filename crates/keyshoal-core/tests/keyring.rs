//! The key hierarchy: key file, recovery key, setup code, passphrase change
//! and its sync, forgot passphrase without a rejoin, and rotation.

mod common;

use common::{TestRandom, fields, sync};
use keyshoal_core::{
    Error, OsRandom, RecoveryKey,
    keyring::{self, KEY_FILE, KeyFile, SetupCode, check_positions},
};

const PASS: &str = "Fixture passphrase, never in use 🐟";
const DAY: u64 = 86_400_000;
const T0: u64 = 1_790_000_000_000;

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn a_new_vault_unlocks_with_the_passphrase_alone_and_stores_no_secret_in_the_clear() {
    let mut rng = OsRandom;
    for short in [
        "123456789",
        "12345678🐟",
        "e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}",
    ] {
        assert_eq!(
            keyring::create(&mut rng, short, "Home", T0).unwrap_err(),
            Error::Input("Use a passphrase with at least 10 characters.")
        );
    }
    assert!(keyring::create(&mut rng, PASS, "  ", T0).is_err());
    let mut session = keyring::create(&mut rng, PASS, " Home ", T0).unwrap();
    let id = session
        .replica
        .save(
            &mut rng,
            &fields("Fixture", "fixture password never used"),
            None,
        )
        .unwrap();
    let store = session.store_bytes();
    let key_file = session.key_file_bytes();
    assert_eq!(key_file.len(), KEY_FILE);
    let recovery = session.recovery_key().clone();
    for secret in [
        PASS.as_bytes(),
        recovery.expose(),
        recovery.digits().as_bytes(),
        b"fixture password never used",
        b"Home",
    ] {
        assert!(!contains(&key_file, secret) && !contains(&store, secret));
    }
    assert_eq!(
        session.info().unwrap().unwrap(),
        keyring::VaultInfo {
            name: "Home".into(),
            created_at_ms: T0
        }
    );

    let opened = keyring::unlock(&store, &key_file, PASS).unwrap();
    assert_eq!(
        opened.replica.reveal(&id, None).unwrap().as_str(),
        "fixture password never used"
    );
    assert_eq!(opened.recovery_key().expose(), recovery.expose());
    // NFC: the decomposed spelling of the same passphrase opens it too.
    let accented = keyring::create(&mut rng, "Café crème brûlée", "x", T0).unwrap();
    keyring::unlock(
        &accented.store_bytes(),
        &accented.key_file_bytes(),
        "Cafe\u{301} cre\u{300}me bru\u{302}le\u{301}e",
    )
    .unwrap();

    assert_eq!(
        keyring::unlock(&store, &key_file, &format!("{PASS}!")).unwrap_err(),
        Error::WrongPassphrase
    );
    assert!(keyring::unlock(&store, &key_file, "").is_err());
    let other = keyring::create(&mut rng, PASS, "Other", T0).unwrap();
    assert_eq!(
        keyring::unlock(&other.store_bytes(), &key_file, PASS).unwrap_err(),
        Error::Damaged("This key file belongs to a different vault.")
    );
    drop(session);
}

#[test]
fn recovery_key_format_ignores_case_spaces_and_dashes_and_catches_typos() {
    let key = RecoveryKey::generate(&mut OsRandom).unwrap();
    let groups = key.groups();
    assert_eq!(groups.len(), 14);
    assert!(groups.iter().all(|g| g.len() == 4));
    let formatted = key.formatted();
    assert_eq!(formatted.len(), 56 + 13);
    for text in [
        formatted.to_string(),
        formatted.to_lowercase(),
        formatted.replace('-', " "),
        key.digits().to_string(),
        key.qr_payload().to_string(),
        format!("  {}  ", key.qr_payload().to_uppercase()),
    ] {
        assert_eq!(
            RecoveryKey::parse(&text).unwrap().expose(),
            key.expose(),
            "{text}"
        );
    }
    // Lookalikes read as digits.
    let zero_one = RecoveryKey::from_bytes([0u8; 32]);
    let typed = zero_one
        .digits()
        .replacen('0', "o", 3)
        .replacen('1', "l", 1);
    assert_eq!(RecoveryKey::parse(&typed).unwrap().expose(), &[0u8; 32]);
    // Every single-digit substitution is caught by the 24-bit checksum.
    let digits = key.digits();
    let mut caught = 0;
    for at in 0..digits.len() {
        for replacement in keyshoal_core::base32::ALPHABET {
            if digits.as_bytes()[at] == *replacement {
                continue;
            }
            let mut typo = digits.as_bytes().to_vec();
            typo[at] = *replacement;
            assert!(RecoveryKey::parse(core::str::from_utf8(&typo).unwrap()).is_err());
            caught += 1;
        }
    }
    assert_eq!(caught, 56 * 31);
    // Swapping two adjacent different digits is caught too.
    let mut swapped = digits.as_bytes().to_vec();
    let at = (0..55).find(|&i| swapped[i] != swapped[i + 1]).unwrap();
    swapped.swap(at, at + 1);
    assert!(RecoveryKey::parse(core::str::from_utf8(&swapped).unwrap()).is_err());
    for bad in [
        "",
        "keyshoal-recovery:",
        &digits[..55],
        &format!("{}0", digits.as_str()),
        &digits.replacen(&digits[..1], "U", 1),
    ] {
        assert!(RecoveryKey::parse(bad).is_err(), "{bad}");
    }

    // The save check.
    let positions = check_positions(&mut OsRandom).unwrap();
    assert_ne!(positions[0], positions[1]);
    assert!(positions.iter().all(|p| *p < 14));
    let answers: Vec<(usize, String)> = positions
        .iter()
        .map(|&p| (p, groups[p].to_lowercase()))
        .collect();
    let answers: Vec<(usize, &str)> = answers.iter().map(|(p, s)| (*p, s.as_str())).collect();
    assert!(key.check_groups(&answers));
    assert!(!key.check_groups(&[
        (positions[0], &groups[positions[0]]),
        (positions[1], "ZZZZ")
    ]));
    assert!(!key.check_groups(&[(3, &groups[3]), (3, &groups[3])]));
    assert!(!key.check_groups(&[(14, "0000")]));
    assert!(!key.check_groups(&[]));
}

#[test]
fn a_wrong_recovery_key_and_any_tampered_key_file_byte_are_refused() {
    let mut rng = OsRandom;
    let session = keyring::create(&mut rng, PASS, "Home", T0).unwrap();
    let (store, key_file) = (session.store_bytes(), session.key_file_bytes());
    let wrong = RecoveryKey::generate(&mut rng).unwrap();
    assert_eq!(
        keyring::recover(
            &mut rng,
            &store,
            &key_file,
            &wrong.formatted(),
            "A new fixture passphrase",
            T0
        )
        .unwrap_err(),
        Error::WrongRecoveryKey
    );
    assert!(matches!(
        keyring::recover(
            &mut rng,
            &store,
            &key_file,
            "not a key",
            "A new fixture passphrase",
            T0
        ),
        Err(Error::Input(_))
    ));
    let good = session.recovery_key().formatted();
    assert_eq!(
        keyring::recover(&mut rng, &store, &key_file, &good, "short", T0).unwrap_err(),
        Error::Input("Use a passphrase with at least 10 characters.")
    );

    // Magic, vault ID, change time, salt, passphrase box, recovery box.
    for at in [0, 12, 30, 40, 70, 150, KEY_FILE - 40, KEY_FILE - 1] {
        let mut altered = key_file.clone();
        altered[at] ^= 1;
        assert!(
            keyring::unlock(&store, &altered, PASS).is_err(),
            "unlock with byte {at} changed"
        );
        if at >= 24 + 128 {
            assert_eq!(
                keyring::recover(
                    &mut rng,
                    &store,
                    &altered,
                    &good,
                    "A new fixture passphrase",
                    T0
                )
                .unwrap_err(),
                Error::WrongRecoveryKey
            );
            assert_eq!(
                keyring::unlock(&store, &altered, PASS).unwrap_err(),
                Error::Damaged("Damaged Keyshoal key file.")
            );
        } else if at >= 24 {
            assert_eq!(
                keyring::unlock(&store, &altered, PASS).unwrap_err(),
                Error::WrongPassphrase
            );
            // The recovery box is independent, so recovery still works.
            keyring::recover(
                &mut rng,
                &store,
                &altered,
                &good,
                "A new fixture passphrase",
                T0,
            )
            .unwrap();
        }
    }
    assert!(KeyFile::decode(&key_file[1..]).is_err());
    assert!(keyring::unlock(&store, &[key_file.clone(), vec![0]].concat(), PASS).is_err());
}

#[test]
fn setup_codes_carry_no_recovery_key_and_join_with_the_passphrase() {
    let mut rng = TestRandom::new(30);
    let mut a = keyring::create(&mut rng, PASS, "Home", T0).unwrap();
    let id = a
        .replica
        .save(&mut rng, &fields("Fixture", "shared secret"), None)
        .unwrap();
    let code = a.setup_code();
    assert!(code.starts_with("keyshoal-v3:"));
    assert_eq!(code.len(), 12 + 237);
    assert!(!code.contains(a.recovery_key().digits().as_str()));
    let decoded = SetupCode::decode(&code).unwrap();
    assert_eq!(&decoded.vault_id, a.replica.vault_id());
    assert!(SetupCode::decode(&code.to_lowercase()).is_ok());

    for at in [12, 40, 100, 200, code.len() - 1] {
        let mut altered = code.clone().into_bytes();
        altered[at] = if altered[at] == b'2' { b'3' } else { b'2' };
        assert_eq!(
            keyring::join(&mut rng, core::str::from_utf8(&altered).unwrap(), PASS).unwrap_err(),
            Error::Input("This setup code is damaged. Scan or copy it again."),
            "digit {at}"
        );
    }
    assert_eq!(
        keyring::join(&mut rng, "keyshoal-v2:abc", PASS).unwrap_err(),
        Error::Input("This is not a Keyshoal setup code.")
    );
    assert_eq!(
        keyring::join(&mut rng, &code, "Another fixture passphrase").unwrap_err(),
        Error::WrongPassphrase
    );

    let mut b = keyring::join(&mut rng, &code, PASS).unwrap();
    assert_eq!(b.recovery_key().expose(), a.recovery_key().expose());
    assert!(b.replica.catalogue().unwrap().is_empty());
    sync(&mut b.replica, &mut a.replica, &mut rng);
    assert!(
        !b.reconcile().unwrap(),
        "the joined device already has the current wrap"
    );
    assert_eq!(
        b.replica.reveal(&id, None).unwrap().as_str(),
        "shared secret"
    );
    assert_eq!(b.info().unwrap().unwrap().name, "Home");
    // The joined device has its own key file, with the same passphrase and recovery key.
    assert_ne!(b.key_file_bytes(), a.key_file_bytes());
    let reopened = keyring::unlock(&b.store_bytes(), &b.key_file_bytes(), PASS).unwrap();
    keyring::recover(
        &mut rng,
        &reopened.store_bytes(),
        &b.key_file_bytes(),
        &a.recovery_key().formatted(),
        "A new fixture passphrase",
        T0,
    )
    .unwrap();
}

#[test]
fn a_passphrase_change_syncs_and_concurrent_changes_pick_the_same_winner() {
    let mut rng = TestRandom::new(31);
    let mut a = keyring::create(&mut rng, PASS, "Home", T0).unwrap();
    let mut b = keyring::join(&mut rng, &a.setup_code(), PASS).unwrap();
    sync(&mut b.replica, &mut a.replica, &mut rng);

    assert_eq!(
        a.change_passphrase(
            &mut rng,
            "wrong current passphrase",
            "Second fixture passphrase",
            T0 + DAY
        )
        .unwrap_err(),
        Error::WrongPassphrase
    );
    assert!(
        a.change_passphrase(&mut rng, PASS, "too short", T0 + DAY)
            .is_err()
    );
    a.change_passphrase(&mut rng, PASS, "Second fixture passphrase", T0 + DAY)
        .unwrap();
    assert_eq!(
        keyring::unlock(&a.store_bytes(), &a.key_file_bytes(), PASS).unwrap_err(),
        Error::WrongPassphrase
    );
    keyring::unlock(
        &a.store_bytes(),
        &a.key_file_bytes(),
        "Second fixture passphrase",
    )
    .unwrap();

    sync(&mut b.replica, &mut a.replica, &mut rng);
    assert!(b.reconcile().unwrap());
    assert!(!b.reconcile().unwrap());
    assert_eq!(
        keyring::unlock(&b.store_bytes(), &b.key_file_bytes(), PASS).unwrap_err(),
        Error::WrongPassphrase
    );
    keyring::unlock(
        &b.store_bytes(),
        &b.key_file_bytes(),
        "Second fixture passphrase",
    )
    .unwrap();
    assert_eq!(
        b.passphrase_status().unwrap(),
        keyring::PassphraseStatus {
            changed_at_ms: T0 + DAY,
            superseded: vec![]
        }
    );
    // New setup codes carry the new wrap.
    keyring::join(&mut rng, &b.setup_code(), "Second fixture passphrase").unwrap();

    // Concurrent changes: the later change time wins on every device.
    a.change_passphrase(
        &mut rng,
        "Second fixture passphrase",
        "Third, from device A",
        T0 + 2 * DAY,
    )
    .unwrap();
    b.change_passphrase(
        &mut rng,
        "Second fixture passphrase",
        "Third, from device B",
        T0 + 3 * DAY,
    )
    .unwrap();
    sync(&mut a.replica, &mut b.replica, &mut rng);
    assert!(a.reconcile().unwrap());
    assert!(!b.reconcile().unwrap());
    for device in [&a, &b] {
        assert_eq!(
            device.passphrase_status().unwrap(),
            keyring::PassphraseStatus {
                changed_at_ms: T0 + 3 * DAY,
                superseded: vec![T0 + 2 * DAY]
            }
        );
        keyring::unlock(
            &device.store_bytes(),
            &device.key_file_bytes(),
            "Third, from device B",
        )
        .unwrap();
        assert_eq!(
            keyring::unlock(
                &device.store_bytes(),
                &device.key_file_bytes(),
                "Third, from device A"
            )
            .unwrap_err(),
            Error::WrongPassphrase
        );
    }
    // A change made after seeing both wins, even with a clock that is behind.
    a.change_passphrase(
        &mut rng,
        "Third, from device B",
        "Fourth fixture passphrase",
        T0,
    )
    .unwrap();
    sync(&mut b.replica, &mut a.replica, &mut rng);
    assert!(b.reconcile().unwrap());
    let status = b.passphrase_status().unwrap();
    assert_eq!(status.superseded, Vec::<u64>::new());
    assert!(status.changed_at_ms > T0 + 3 * DAY);
    keyring::unlock(
        &b.store_bytes(),
        &b.key_file_bytes(),
        "Fourth fixture passphrase",
    )
    .unwrap();

    // Equal change times: the greater event ID wins, the same on both sides.
    let mut c = keyring::join(&mut rng, &b.setup_code(), "Fourth fixture passphrase").unwrap();
    sync(&mut c.replica, &mut b.replica, &mut rng);
    let at = b.passphrase_status().unwrap().changed_at_ms + DAY;
    b.change_passphrase(
        &mut rng,
        "Fourth fixture passphrase",
        "Tie fixture passphrase B",
        at,
    )
    .unwrap();
    c.change_passphrase(
        &mut rng,
        "Fourth fixture passphrase",
        "Tie fixture passphrase C",
        at,
    )
    .unwrap();
    sync(&mut b.replica, &mut c.replica, &mut rng);
    b.reconcile().unwrap();
    c.reconcile().unwrap();
    assert_eq!(b.key_file().wrap(), c.key_file().wrap());
}

#[test]
fn forgot_passphrase_keeps_the_vault_and_no_device_rejoins() {
    let mut rng = TestRandom::new(32);
    let mut a = keyring::create(&mut rng, PASS, "Home", T0).unwrap();
    let id = a
        .replica
        .save(&mut rng, &fields("Fixture", "kept secret"), None)
        .unwrap();
    let mut b = keyring::join(&mut rng, &a.setup_code(), PASS).unwrap();
    sync(&mut b.replica, &mut a.replica, &mut rng);
    let recovery = a.recovery_key().formatted();
    let vault_id = *a.replica.vault_id();
    let (store, key_file) = (a.store_bytes(), a.key_file_bytes());
    drop(a);

    let mut a = keyring::recover(
        &mut rng,
        &store,
        &key_file,
        &recovery,
        "Recovered fixture passphrase",
        T0 + DAY,
    )
    .unwrap();
    assert_eq!(a.replica.vault_id(), &vault_id);
    assert_eq!(a.replica.reveal(&id, None).unwrap().as_str(), "kept secret");
    keyring::unlock(
        &a.store_bytes(),
        &a.key_file_bytes(),
        "Recovered fixture passphrase",
    )
    .unwrap();
    // The other device keeps syncing and takes the new passphrase.
    b.replica
        .save(&mut rng, &fields("From B", "b secret"), None)
        .unwrap();
    sync(&mut b.replica, &mut a.replica, &mut rng);
    assert!(b.reconcile().unwrap());
    assert_eq!(a.replica.catalogue().unwrap().len(), 2);
    keyring::unlock(
        &b.store_bytes(),
        &b.key_file_bytes(),
        "Recovered fixture passphrase",
    )
    .unwrap();
    assert_eq!(
        keyring::unlock(&b.store_bytes(), &b.key_file_bytes(), PASS).unwrap_err(),
        Error::WrongPassphrase
    );
}

#[test]
fn rotation_makes_a_new_vault_moves_logins_and_old_devices_must_rejoin() {
    let mut rng = TestRandom::new(33);
    let mut a = keyring::create(&mut rng, PASS, "Home", T0).unwrap();
    let mut b = keyring::join(&mut rng, &a.setup_code(), PASS).unwrap();
    let kept = a
        .replica
        .save(&mut rng, &fields("Kept login", "kept secret"), None)
        .unwrap();
    let removed = a
        .replica
        .save(&mut rng, &fields("Removed login", "x"), None)
        .unwrap();
    let shared = a
        .replica
        .save(&mut rng, &fields("Shared login", "base"), None)
        .unwrap();
    sync(&mut b.replica, &mut a.replica, &mut rng);
    a.replica.delete(&removed).unwrap();
    a.replica
        .save(
            &mut rng,
            &fields("Shared login", "edited on A"),
            Some(&shared),
        )
        .unwrap();
    b.replica
        .save(
            &mut rng,
            &fields("Shared login", "edited on B"),
            Some(&shared),
        )
        .unwrap();
    sync(&mut a.replica, &mut b.replica, &mut rng);
    assert!(a.replica.catalogue().unwrap().iter().any(|e| e.conflict));

    assert_eq!(
        a.rotate(&mut rng, "wrong fixture passphrase", T0 + DAY)
            .unwrap_err(),
        Error::WrongPassphrase
    );
    let (mut fresh, moved) = a.rotate(&mut rng, PASS, T0 + DAY).unwrap();
    assert_eq!(moved, 3);
    assert_ne!(fresh.replica.vault_id(), a.replica.vault_id());
    assert_ne!(fresh.recovery_key().expose(), a.recovery_key().expose());
    assert_eq!(
        fresh.info().unwrap().unwrap(),
        keyring::VaultInfo {
            name: "Home".into(),
            created_at_ms: T0 + DAY
        }
    );
    let mut titles: Vec<(String, String)> = fresh
        .replica
        .catalogue()
        .unwrap()
        .into_iter()
        .map(|e| {
            (
                e.title.clone(),
                fresh.replica.reveal(&e.id, None).unwrap().to_string(),
            )
        })
        .collect();
    titles.sort();
    let mut shared_pw: Vec<String> = titles
        .iter()
        .filter(|(t, _)| t.starts_with("Shared login (version"))
        .map(|(_, p)| p.clone())
        .collect();
    shared_pw.sort();
    assert_eq!(shared_pw, ["edited on A", "edited on B"]);
    assert!(titles.contains(&("Kept login".into(), "kept secret".into())));
    assert!(
        fresh
            .replica
            .catalogue()
            .unwrap()
            .iter()
            .all(|e| e.id != kept)
    );
    // The old recovery key does not open the new vault, and old devices cannot sync with it.
    assert_eq!(
        keyring::recover(
            &mut rng,
            &fresh.store_bytes(),
            &fresh.key_file_bytes(),
            &a.recovery_key().formatted(),
            "Another fixture passphrase",
            T0
        )
        .unwrap_err(),
        Error::WrongRecoveryKey
    );
    assert!(common::exchange(&mut b.replica, &mut fresh.replica, &mut rng).is_err());
    // Rejoining with the new setup code works.
    let mut rejoined = keyring::join(&mut rng, &fresh.setup_code(), PASS).unwrap();
    sync(&mut rejoined.replica, &mut fresh.replica, &mut rng);
    assert_eq!(rejoined.replica.catalogue().unwrap().len(), 3);
}
