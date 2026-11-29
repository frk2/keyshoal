//! Test vectors: fixed inputs and the exact bytes they give. Every value
//! printed here must appear verbatim in `docs/spec.md`, so the spec and the
//! code cannot drift apart. Run with `--nocapture` to print the block.

use std::collections::VecDeque;
use std::sync::Arc;

use keyshoal_core::{
    Passphrase, Random, RecoveryKey, Replica, Result, RootKey,
    crypto::{hex, sha256},
    keyring::{KeyFile, SetupCode, Wrap, pass_kek, recovery_kek},
    keys::VaultKeys,
    record::LoginFields,
    sync::Session,
};
use zeroize::Zeroizing;

/// Hands out the scripted byte strings in order and fails on any surprise.
struct Scripted(VecDeque<Vec<u8>>);

impl Random for Scripted {
    fn fill(&mut self, out: &mut [u8]) -> Result<()> {
        let next = self.0.pop_front().expect("the script ran out");
        assert_eq!(next.len(), out.len(), "scripted size");
        out.copy_from_slice(&next);
        Ok(())
    }
}

/// `n` bytes counting up from `start`.
fn seq(start: u8, n: usize) -> Vec<u8> {
    (0..n).map(|i| start.wrapping_add(i as u8)).collect()
}

fn arr<const N: usize>(v: Vec<u8>) -> [u8; N] {
    v.try_into().unwrap()
}

#[test]
fn spec_test_vectors() {
    let mut lines: Vec<(String, String)> = Vec::new();
    let mut put = |name: &str, value: String| lines.push((name.to_owned(), value));

    // Inputs.
    let vault_id: [u8; 16] = arr(seq(0x00, 16));
    let root = RootKey::from_bytes(arr(seq(0x20, 32)));
    let recovery = RecoveryKey::from_bytes(arr(seq(0x40, 32)));
    let passphrase = "correct horse battery staple";
    let changed_at: u64 = 1_767_225_600_000; // 2026-01-01T00:00:00Z
    let wrap_salt = seq(0x60, 16);
    let wrap_nonce = seq(0x70, 24);
    let recovery_nonce = seq(0x90, 24);

    // Recovery key format.
    put("recovery_key.digits", recovery.digits().to_string());
    put("recovery_key.formatted", recovery.formatted().to_string());
    put("recovery_key.qr", recovery.qr_payload().to_string());

    // Vault keys.
    let keys = Arc::new(VaultKeys::derive(&root, vault_id));
    for (name, key) in keys.expose_for_vectors() {
        put(&format!("key.{name}"), hex(key));
    }

    // Passphrase wrap and key file.
    let pass = Passphrase::new(passphrase).unwrap();
    put(
        "wrap.kek",
        hex(pass_kek(&vault_id, &pass, &arr(wrap_salt.clone()))
            .unwrap()
            .as_ref()),
    );
    put(
        "recovery.kek",
        hex(recovery_kek(&vault_id, &recovery).as_ref()),
    );
    let mut rng = Scripted(VecDeque::from([wrap_salt, wrap_nonce]));
    let wrap = Wrap::seal(&mut rng, &vault_id, &root, &recovery, &pass, changed_at).unwrap();
    put("wrap", hex(&wrap.bytes()));
    let mut rng = Scripted(VecDeque::from([recovery_nonce]));
    let key_file = KeyFile::new(&mut rng, vault_id, wrap.clone(), &root, &recovery).unwrap();
    put("key_file", hex(&key_file.encode()));
    let code = SetupCode {
        vault_id,
        wrap: wrap.clone(),
    }
    .encode();
    put("setup_code", code.clone());

    // The vectors open again.
    assert_eq!(
        wrap.open(&vault_id, &pass).unwrap().0.expose(),
        root.expose()
    );
    assert_eq!(SetupCode::decode(&code).unwrap().wrap, wrap);
    assert_eq!(KeyFile::decode(&key_file.encode()).unwrap(), key_file);

    // One login and its event.
    let mut replica = Replica::new(keys.clone());
    let mut rng = Scripted(VecDeque::from([
        seq(0xb0, 16),
        seq(0xc0, 24),
        seq(0xe0, 24),
    ]));
    let login = LoginFields {
        title: "Example".into(),
        origin: "https://example.com".into(),
        username: "alice".into(),
        password: Zeroizing::new("hunter2-hunter2".into()),
    };
    let id = replica.save(&mut rng, &login, None).unwrap();
    assert_eq!(id, hex(&seq(0xb0, 16)));
    let event = replica.journal().events().next().unwrap().clone();
    put("event", hex(event.bytes()));
    put("event.id", hex(event.id()));
    let store = replica.store_bytes();
    put("store", hex(&store));
    put("store.sha256", hex(&sha256(&[&store])));

    // A sync hello from that replica.
    let mut rng = Scripted(VecDeque::from([seq(0x10, 16), seq(0x30, 24)]));
    let mut session = Session::initiate(&replica, &mut rng).unwrap();
    put("sync.hello", hex(&session.poll_transmit().unwrap()));
    put("inventory.digest", hex(&replica.digest()));

    let mut block = String::new();
    for (name, value) in &lines {
        block.push_str(&format!("{name} = {value}\n"));
    }
    println!("{block}");
    let spec = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/spec.md"))
        .expect("docs/spec.md");
    for (name, value) in &lines {
        assert!(
            spec.contains(&format!("{name} = {value}")),
            "docs/spec.md lacks the vector {name} = {value}"
        );
    }
}
