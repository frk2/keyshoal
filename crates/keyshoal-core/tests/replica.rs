//! Ports `tests/replica.test.mjs` and the record parts of `tests/vault.test.mjs`.

mod common;

use common::{TestRandom, exchange, fields, keys, sync};
use keyshoal_core::{
    Error, Replica,
    fill::answer_native,
    journal::{Event, decode_store},
    sync::Session,
};
use serde_json::json;

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn store_reopens_exactly_hides_plaintext_and_detects_tampering() {
    let mut rng = TestRandom::new(1);
    let k = keys(1);
    let mut a = Replica::new(k.clone());
    let id = a
        .save(
            &mut rng,
            &fields("Fixture private catalogue", "fixture password never used"),
            None,
        )
        .unwrap();
    let store = a.store_bytes();
    for text in [
        "Fixture private catalogue",
        "fixture password never used",
        "fixture.example.test",
        "fixture",
    ] {
        assert!(!contains(&store, text.as_bytes()), "{text} leaked");
    }
    let reopened = Replica::open(k.clone(), &store).unwrap();
    assert_eq!(reopened.store_bytes(), store);
    assert_eq!(
        reopened.reveal(&id, None).unwrap().as_str(),
        "fixture password never used"
    );
    let entry = &reopened.catalogue().unwrap()[0];
    assert_eq!(
        (entry.title.as_str(), entry.origin.as_str(), entry.conflict),
        (
            "Fixture private catalogue",
            "https://fixture.example.test",
            false
        )
    );

    for at in [0, 10, store.len() / 2, store.len() - 40, store.len() - 1] {
        let mut altered = store.clone();
        altered[at] ^= 1;
        assert!(Replica::open(k.clone(), &altered).is_err(), "byte {at}");
    }
    assert!(Replica::open(k.clone(), &store[..store.len() - 1]).is_err());
    assert!(matches!(
        Replica::open(keys(2), &store),
        Err(Error::Damaged(_))
    ));
}

#[test]
fn website_is_optional_in_the_vault_but_required_for_chrome() {
    let mut rng = TestRandom::new(10);
    let k = keys(12);
    let mut a = Replica::new(k.clone());
    let mut b = Replica::new(k.clone());
    let mut login = fields("Fixture", "fixture password");
    login.origin = " \t ".into();
    let id = a.save(&mut rng, &login, None).unwrap();
    let site = "https://fixture.example.test";
    let list = json!({"action": "list", "origin": site});
    let fill = json!({"action": "fill", "origin": site, "id": id});
    assert_eq!(
        answer_native(Some(&a), &list),
        json!({"entries": [], "canAdd": true, "hasIdentity": false})
    );

    login.origin = "https://Fixture.example.test:443/signin".into();
    assert_eq!(a.save(&mut rng, &login, Some(&id)).unwrap(), id);
    assert_eq!(
        answer_native(Some(&a), &list),
        json!({"entries": [{"id": id, "title": "Fixture", "username": login.username}], "canAdd": true, "hasIdentity": false})
    );
    assert_eq!(
        answer_native(Some(&a), &fill),
        json!({"username": login.username, "password": "fixture password", "form": null})
    );

    // Clearing an existing website must also remove the Chrome match on peers.
    sync(&mut b, &mut a, &mut rng);
    assert_eq!(
        answer_native(Some(&b), &list),
        answer_native(Some(&a), &list)
    );
    login.origin.clear();
    a.save(&mut rng, &login, Some(&id)).unwrap();
    sync(&mut b, &mut a, &mut rng);
    let b = Replica::open(k, &b.store_bytes()).unwrap();
    let entry = &b.catalogue().unwrap()[0];
    assert_eq!(entry.id, id);
    assert_eq!(entry.title, "Fixture");
    assert!(entry.origin.is_empty());
    assert_eq!(b.reveal(&id, None).unwrap().as_str(), "fixture password");
    assert_eq!(
        answer_native(Some(&b), &list),
        json!({"entries": [], "canAdd": true, "hasIdentity": false})
    );
    assert_eq!(
        answer_native(Some(&b), &fill),
        json!({"error": "No login for this site."})
    );
    for action in ["list", "fill"] {
        assert_eq!(
            answer_native(Some(&b), &json!({"action": action, "origin": "", "id": id})),
            json!({"error": "Keyshoal can only fill an exact HTTPS origin."})
        );
    }

    login.origin = "javascript:alert(1)".into();
    assert!(matches!(
        a.save(&mut rng, &login, Some(&id)),
        Err(Error::Input(_))
    ));
}

#[test]
fn listing_and_sync_never_open_a_password_box() {
    let mut rng = TestRandom::new(2);
    let k = keys(3);
    let mut a = Replica::new(k.clone());
    let id = a
        .save(&mut rng, &fields("Fixture", "secret"), None)
        .unwrap();
    // Re-sign an event whose password box fails AEAD but whose event tag is valid.
    let event = a.journal().events().next().unwrap().clone();
    let mut password = event.password_box().to_vec();
    password[30] ^= 1;
    let parents = Default::default();
    let broken = Event::new(
        &k,
        keyshoal_core::journal::Kind::Login,
        *event.record(),
        &parents,
        event.catalogue_box(),
        &password,
    )
    .unwrap();
    let mut b = Replica::new(k.clone());
    b.merge(vec![broken]).unwrap();
    assert_eq!(b.catalogue().unwrap()[0].title, "Fixture");
    let listed = answer_native(
        Some(&b),
        &json!({"action": "list", "origin": "https://fixture.example.test"}),
    );
    assert_eq!(
        listed,
        json!({"entries": [{"id": id, "title": "Fixture", "username": "fixture"}], "canAdd": true, "hasIdentity": false})
    );
    assert!(b.reveal(&id, None).is_err());
    let mut c = Replica::new(k);
    sync(&mut c, &mut b, &mut rng);
    assert_eq!(c.catalogue().unwrap()[0].title, "Fixture");
    assert!(c.reveal(&id, None).is_err());
    // Store files round-trip it too, still unopened.
    decode_store(c.keys(), &c.store_bytes()).unwrap();
}

#[test]
fn inventory_transfers_missing_events_only_and_works_after_the_creator_leaves() {
    let mut rng = TestRandom::new(3);
    let k = keys(4);
    let (mut a, mut b, mut c) = (
        Replica::new(k.clone()),
        Replica::new(k.clone()),
        Replica::new(k.clone()),
    );
    let one = a
        .save(&mut rng, &fields("One", "fixture original"), None)
        .unwrap();
    sync(&mut b, &mut a, &mut rng);
    drop(a);
    let two = c
        .save(
            &mut rng,
            &fields("Independent login", "fixture original"),
            None,
        )
        .unwrap();
    let both = exchange(&mut b, &mut c, &mut rng).unwrap();
    assert_eq!((both.initiator.added, both.responder.added), (1, 1));
    assert!(both.initiator.matched && both.responder.matched);
    assert_eq!(b.store_bytes(), c.store_bytes());
    assert_eq!(b.reveal(&two, None).unwrap().as_str(), "fixture original");
    assert_eq!(c.reveal(&one, None).unwrap().as_str(), "fixture original");

    let idle = exchange(&mut c, &mut b, &mut rng).unwrap();
    assert_eq!((idle.initiator.added, idle.responder.added), (0, 0));
    assert!(idle.initiator.matched);
    // An idle offer carries no events: type, random, digest, two empty lists.
    assert_eq!(idle.sizes[1], 24 + 16 + 1 + 16 + 32 + 4 + 4);
    assert_eq!(idle.sizes[2], 24 + 16 + 1 + 4);

    let full = b.store_bytes().len();
    assert_eq!(
        b.save(&mut rng, &fields("One", "new value"), Some(&one))
            .unwrap(),
        one
    );
    let small = exchange(&mut c, &mut b, &mut rng).unwrap();
    assert_eq!(small.initiator.added, 1);
    assert!(small.sizes[1] < full);
    assert_eq!(b.store_bytes(), c.store_bytes());
    assert_eq!(c.reveal(&one, None).unwrap().as_str(), "new value");
}

#[test]
fn concurrent_edits_conflict_and_choosing_a_version_converges_all_peers() {
    let mut rng = TestRandom::new(4);
    let k = keys(5);
    let (mut a, mut b, mut c) = (
        Replica::new(k.clone()),
        Replica::new(k.clone()),
        Replica::new(k.clone()),
    );
    let id = a
        .save(&mut rng, &fields("Fixture", "fixture original"), None)
        .unwrap();
    sync(&mut b, &mut a, &mut rng);
    sync(&mut c, &mut a, &mut rng);
    a.save(&mut rng, &fields("Version on A", "version A"), Some(&id))
        .unwrap();
    b.save(&mut rng, &fields("Version on B", "version B"), Some(&id))
        .unwrap();
    sync(&mut a, &mut b, &mut rng);
    let entry = &b.catalogue().unwrap()[0];
    assert!(entry.conflict);
    assert_eq!(
        b.reveal(&id, None).unwrap_err(),
        Error::Conflict("Resolve or select a specific conflicting version.")
    );
    assert!(b.save(&mut rng, &fields("x", "y"), Some(&id)).is_err());
    assert!(b.delete(&id).is_err());
    let fill = answer_native(
        Some(&b),
        &json!({"action": "fill", "origin": "https://fixture.example.test", "id": id}),
    );
    assert_eq!(
        fill,
        json!({"error": "Resolve this login’s conflict in Keyshoal before filling it."})
    );
    let variants = b.variants(&id).unwrap();
    assert_eq!(variants.len(), 2);
    let chosen = variants
        .iter()
        .find(|v| v.catalogue.as_ref().unwrap().title == "Version on B")
        .unwrap();
    assert_eq!(
        b.reveal(&id, Some(&chosen.version)).unwrap().as_str(),
        "version B"
    );
    assert!(b.resolve(&id, &chosen.version, "stale").is_err());
    let stamp = b.stamp(&id).unwrap();
    assert_eq!(stamp, entry.stamp);
    b.resolve(&id, &chosen.version, &stamp).unwrap();
    assert_eq!(b.reveal(&id, None).unwrap().as_str(), "version B");
    sync(&mut b, &mut c, &mut rng);
    sync(&mut a, &mut c, &mut rng);
    for node in [&a, &b, &c] {
        assert_eq!(node.reveal(&id, None).unwrap().as_str(), "version B");
        assert_eq!(node.catalogue().unwrap()[0].title, "Version on B");
    }
    assert_eq!(a.store_bytes(), c.store_bytes());
}

#[test]
fn delete_versus_edit_is_a_choice_and_stale_peers_cannot_resurrect_a_deletion() {
    let mut rng = TestRandom::new(5);
    let k = keys(6);
    let (mut a, mut b, mut c) = (
        Replica::new(k.clone()),
        Replica::new(k.clone()),
        Replica::new(k.clone()),
    );
    let id = a
        .save(&mut rng, &fields("Fixture", "fixture original"), None)
        .unwrap();
    sync(&mut b, &mut a, &mut rng);
    sync(&mut c, &mut a, &mut rng);
    a.delete(&id).unwrap();
    assert!(a.catalogue().unwrap().is_empty());
    assert_eq!(a.reveal(&id, None).unwrap_err(), Error::NotFound);
    b.save(
        &mut rng,
        &fields("Fixture", "edit on offline peer"),
        Some(&id),
    )
    .unwrap();
    sync(&mut a, &mut b, &mut rng);
    let deletion = a
        .variants(&id)
        .unwrap()
        .into_iter()
        .find(|v| v.catalogue.is_none())
        .unwrap();
    assert!(a.reveal(&id, Some(&deletion.version)).is_err());
    a.resolve(&id, &deletion.version, &a.stamp(&id).unwrap())
        .unwrap();
    assert!(a.catalogue().unwrap().is_empty());
    sync(&mut a, &mut c, &mut rng); // c has no new edit, so it cannot undo the deletion
    assert!(a.catalogue().unwrap().is_empty());
    assert!(c.catalogue().unwrap().is_empty());

    let mut d = Replica::new(k.clone());
    sync(&mut d, &mut b, &mut rng); // d saw the conflict but not the resolution
    d.save(
        &mut rng,
        &fields("Fixture", "edit unseen when resolving"),
        Some(&id),
    )
    .unwrap_err();
    let mut e = Replica::new(k.clone());
    let original = {
        let mut f = Replica::new(k.clone());
        f.merge(vec![
            a.journal()
                .events()
                .find(|ev| ev.parents().is_empty())
                .unwrap()
                .clone(),
        ])
        .unwrap();
        f
    };
    sync(&mut e, &mut original.clone(), &mut rng);
    e.save(
        &mut rng,
        &fields("Fixture", "edit unseen when resolving"),
        Some(&id),
    )
    .unwrap();
    sync(&mut a, &mut e, &mut rng);
    assert!(a.catalogue().unwrap()[0].conflict);
    let again = a
        .variants(&id)
        .unwrap()
        .into_iter()
        .find(|v| v.catalogue.is_none())
        .unwrap();
    a.resolve(&id, &again.version, &a.stamp(&id).unwrap())
        .unwrap();
    for other in [&mut b, &mut c, &mut d, &mut e] {
        sync(other, &mut a, &mut rng);
    }
    for node in [&a, &b, &c, &d, &e] {
        assert!(node.catalogue().unwrap().is_empty());
    }
}

#[test]
fn packets_are_bound_to_their_exchange_and_foreign_or_altered_packets_fail() {
    let mut rng = TestRandom::new(6);
    let k = keys(7);
    let mut a = Replica::new(k.clone());
    let mut b = Replica::new(k.clone());
    let mut outsider = Replica::new(keys(8));
    a.save(&mut rng, &fields("Fixture", "fixture original"), None)
        .unwrap();

    let mut client = Session::initiate(&b, &mut rng).unwrap();
    let hello = client.poll_transmit().unwrap();
    let mut server = Session::respond(&a);
    server.receive(&mut a, &hello, &mut rng).unwrap();
    let offer = server.poll_transmit().unwrap();

    // An offer for another hello is refused.
    let mut other = Session::initiate(&b, &mut rng).unwrap();
    assert!(other.receive(&mut b, &offer, &mut rng).is_err());
    assert!(other.is_finished());
    // An outsider can neither answer nor read.
    let mut foreign = Session::respond(&outsider);
    assert!(foreign.receive(&mut outsider, &hello, &mut rng).is_err());
    // A flipped bit fails, and the session ends.
    let mut altered = offer.clone();
    let at = altered.len() - 8;
    altered[at] ^= 1;
    let mut fresh = Session::initiate(&b, &mut rng).unwrap();
    let _ = fresh.poll_transmit();
    assert!(fresh.receive(&mut b, &altered, &mut rng).is_err());
    assert!(b.catalogue().unwrap().is_empty());
    // A session refuses another vault's replica and packets after it ends.
    assert!(client.receive(&mut outsider, &offer, &mut rng).is_err());
    let mut client = Session::initiate(&b, &mut rng).unwrap();
    let hello = client.poll_transmit().unwrap();
    let mut server = Session::respond(&a);
    server.receive(&mut a, &hello, &mut rng).unwrap();
    let offer = server.poll_transmit().unwrap();
    client.receive(&mut b, &offer, &mut rng).unwrap();
    assert!(client.receive(&mut b, &offer, &mut rng).is_err());
    // Replaying the fill into a new responder session fails.
    let fill = client.poll_transmit().unwrap();
    let mut replay = Session::respond(&a);
    assert!(replay.receive(&mut a, &fill, &mut rng).is_err());
    assert_eq!(b.catalogue().unwrap().len(), 1);
}

#[test]
fn oversized_packets_are_refused_before_decryption() {
    let mut rng = TestRandom::new(7);
    let mut a = Replica::new(keys(9));
    let mut server = Session::respond(&a);
    assert_eq!(server.max_incoming(), keyshoal_core::sync::MAX_HELLO);
    let huge = vec![0u8; keyshoal_core::sync::MAX_HELLO + 1];
    assert_eq!(
        server.receive(&mut a, &huge, &mut rng).unwrap_err(),
        Error::Protocol("Invalid sync packet size.")
    );
    let mut server = Session::respond(&a);
    assert!(server.receive(&mut a, &[0u8; 10], &mut rng).is_err());
}

#[test]
fn field_rules_match_the_js_core() {
    let mut rng = TestRandom::new(8);
    let mut a = Replica::new(keys(10));
    let mut bad = fields("  ", "x");
    assert!(a.save(&mut rng, &bad, None).is_err());
    bad = fields(&"t".repeat(129), "x");
    assert!(a.save(&mut rng, &bad, None).is_err());
    bad = fields("ok", "");
    assert!(a.save(&mut rng, &bad, None).is_err());
    bad = fields("ok", &"p".repeat(1025));
    assert!(a.save(&mut rng, &bad, None).is_err());
    bad = fields("ok", "x");
    bad.origin = "ftp://example.test".into();
    assert!(a.save(&mut rng, &bad, None).is_err());
    let mut good = fields("  Trimmed  ", &"🐟".repeat(1024));
    good.origin = "https://Example.TEST:443/path?q".into();
    let id = a.save(&mut rng, &good, None).unwrap();
    let entry = &a.catalogue().unwrap()[0];
    assert_eq!(
        (entry.title.as_str(), entry.origin.as_str()),
        ("Trimmed", "https://example.test")
    );
    assert_eq!(a.reveal(&id, None).unwrap().chars().count(), 1024);
    assert_eq!(a.reveal("not-an-id", None).unwrap_err(), Error::NotFound);
    assert_eq!(
        a.reveal(&id.to_uppercase(), None).unwrap_err(),
        Error::NotFound
    );
    assert_eq!(a.search("trim").unwrap().len(), 1);
    assert_eq!(a.search("EXAMPLE").unwrap().len(), 1);
    assert_eq!(a.search("nothing").unwrap().len(), 0);
    assert_eq!(a.search("").unwrap().len(), 1);
}

#[test]
fn one_damaged_record_does_not_hide_the_others_or_block_rotation() {
    let mut rng = TestRandom::new(9);
    let k = keys(11);
    let mut a = Replica::new(k.clone());
    a.save(&mut rng, &fields("Healthy", "fine"), None).unwrap();
    // A record whose catalogue box does not open, under a valid event MAC.
    let broken = Event::new(
        &k,
        keyshoal_core::journal::Kind::Login,
        [0x42; 16],
        &Default::default(),
        &[9u8; 60],
        &[9u8; 60],
    )
    .unwrap();
    a.merge(vec![broken]).unwrap();
    let list = a.catalogue().unwrap();
    assert_eq!(list.len(), 2);
    let damaged = list.iter().find(|e| e.title == "Damaged login").unwrap();
    assert!(a.reveal(&damaged.id, None).is_err());
    assert_eq!(
        a.current_logins().unwrap().len(),
        1,
        "rotation moves the healthy login and skips the damaged one"
    );
    a.delete(&damaged.id).unwrap();
    assert_eq!(a.catalogue().unwrap().len(), 1);
}

#[test]
fn canonical_origins_are_idempotent() {
    for input in [
        "https://EXAMPLE.com:443/x",
        "http://[::ffff:1.2.3.4]:80",
        "https://ëxample.com",
        "http://0x7f.1",
        "https://a%2eb.com",
        "https://example.com.",
        "https://例え.テスト",
        "https://%65xample.com",
        "https://EXAMPLE.com:0443",
    ] {
        let once = keyshoal_core::fill::allowed_origin(input).unwrap();
        assert_eq!(
            keyshoal_core::fill::allowed_origin(&once).unwrap(),
            once,
            "{input}"
        );
    }
}

#[test]
fn form_memory_syncs_and_concurrent_values_resolve_without_a_login_conflict() {
    let mut rng = TestRandom::new(60);
    let k = keys(60);
    let mut a = Replica::new(k.clone());
    let id = a.save(&mut rng, &fields("Site", "pw"), None).unwrap();
    let mut b = Replica::new(k.clone());
    sync(&mut a, &mut b, &mut rng);
    assert!(a.form(&id).is_none());
    a.put_form(&mut rng, &id, 100, b"from A").unwrap();
    b.put_form(&mut rng, &id, 200, b"from B").unwrap();
    sync(&mut a, &mut b, &mut rng);
    assert_eq!(a.digest(), b.digest());
    for replica in [&a, &b] {
        assert_eq!(
            replica.form(&id).unwrap().as_slice(),
            b"from B",
            "latest change wins"
        );
        let entry = &replica.catalogue().unwrap()[0];
        assert!(!entry.conflict, "form memory never conflicts the login");
        assert_eq!(replica.reveal(&id, None).unwrap().as_str(), "pw");
    }
    assert_eq!(
        a.journal().forms()[&keyshoal_core::replica::parse_record_id(&id).unwrap()].len(),
        2
    );
    // The next value replaces both.
    a.put_form(&mut rng, &id, 150, b"merged").unwrap();
    assert_eq!(a.form(&id).unwrap().as_slice(), b"merged");
    // It survives the store file, and is sealed.
    let store = a.store_bytes();
    assert!(!contains(&store, b"merged"));
    let reopened = Replica::open(k.clone(), &store).unwrap();
    assert_eq!(reopened.form(&id).unwrap().as_slice(), b"merged");
    // A form value is not a setting, and the other vault's key cannot read it.
    assert!(
        reopened
            .setting(&keyshoal_core::replica::parse_record_id(&id).unwrap())
            .is_none()
    );
    assert!(a.put_form(&mut rng, &"0".repeat(32), 1, b"x").is_err());
    a.delete(&id).unwrap();
    assert!(
        a.put_form(&mut rng, &id, 1, b"x").is_err(),
        "no form memory for a deleted login"
    );
}

fn past(replica: &Replica, id: &str) -> Vec<String> {
    replica
        .history(id, None)
        .unwrap()
        .iter()
        .map(|p| p.password.to_string())
        .collect()
}

#[test]
fn history_keeps_the_five_newest_replaced_passwords() {
    let mut rng = TestRandom::new(70);
    let k = keys(70);
    let mut a = Replica::new(k.clone());
    let id = a.save(&mut rng, &fields("Site", "p0"), None).unwrap();
    assert!(past(&a, &id).is_empty());
    for n in 1..8u64 {
        a.save_at(
            &mut rng,
            &fields("Site", &format!("p{n}")),
            Some(&id),
            100 + n,
        )
        .unwrap();
    }
    assert_eq!(a.reveal(&id, None).unwrap().as_str(), "p7");
    assert_eq!(past(&a, &id), ["p6", "p5", "p4", "p3", "p2"]);
    assert_eq!(a.history(&id, None).unwrap()[0].replaced_at_ms, 107);
    // A title change keeps the history; going back to an old password moves
    // it out of the history and keeps the replaced one.
    a.save(&mut rng, &fields("Renamed", "p7"), Some(&id))
        .unwrap();
    assert_eq!(past(&a, &id), ["p6", "p5", "p4", "p3", "p2"]);
    a.save_at(&mut rng, &fields("Renamed", "p4"), Some(&id), 200)
        .unwrap();
    assert_eq!(past(&a, &id), ["p7", "p6", "p5", "p3", "p2"]);
    // It is sealed in the store, survives reopening, and syncs.
    let store = a.store_bytes();
    assert!(!contains(&store, b"p6"));
    let reopened = Replica::open(k.clone(), &store).unwrap();
    assert_eq!(past(&reopened, &id), ["p7", "p6", "p5", "p3", "p2"]);
    let mut b = Replica::new(k);
    sync(&mut a, &mut b, &mut rng);
    assert_eq!(past(&b, &id), ["p7", "p6", "p5", "p3", "p2"]);
    // Large passwords: the oldest history is dropped until the box fits.
    let big = |c: char| "𝄞".repeat(1023) + &c.to_string();
    for c in ['a', 'b', 'c', 'd', 'e'] {
        a.save(&mut rng, &fields("Renamed", &big(c)), Some(&id))
            .unwrap();
    }
    let kept = a.history(&id, None).unwrap();
    assert!(!kept.is_empty() && kept.len() < 5, "{}", kept.len());
    assert_eq!(kept[0].password.as_str(), big('d'));
    assert_eq!(a.reveal(&id, None).unwrap().as_str(), big('e'));
}

#[test]
fn resolving_a_conflict_keeps_the_other_versions_passwords() {
    let mut rng = TestRandom::new(71);
    let k = keys(71);
    let mut a = Replica::new(k.clone());
    let id = a.save(&mut rng, &fields("Site", "base"), None).unwrap();
    let mut b = Replica::new(k);
    sync(&mut a, &mut b, &mut rng);
    a.save_at(&mut rng, &fields("Site", "from A"), Some(&id), 10)
        .unwrap();
    b.save_at(&mut rng, &fields("Site", "from B"), Some(&id), 20)
        .unwrap();
    sync(&mut a, &mut b, &mut rng);
    assert!(a.history(&id, None).is_err(), "a conflict needs a version");
    let chosen = a
        .variants(&id)
        .unwrap()
        .into_iter()
        .find(|v| a.reveal(&id, Some(&v.version)).unwrap().as_str() == "from B")
        .unwrap();
    assert_eq!(
        a.history(&id, Some(&chosen.version)).unwrap()[0]
            .password
            .as_str(),
        "base"
    );
    let stamp = a.stamp(&id).unwrap();
    a.resolve_at(&mut rng, &id, &chosen.version, &stamp, 30)
        .unwrap();
    assert_eq!(a.reveal(&id, None).unwrap().as_str(), "from B");
    assert_eq!(past(&a, &id), ["from A", "base"]);
    assert_eq!(a.history(&id, None).unwrap()[0].replaced_at_ms, 30);
}

#[test]
fn identity_syncs_is_sealed_and_skips_damaged_values() {
    use keyshoal_core::{Identity, replica::SETTING_IDENTITY};
    let mut rng = TestRandom::new(70);
    let k = keys(70);
    let mut a = Replica::new(k.clone());
    let mut b = Replica::new(k.clone());
    assert!(a.identity().is_empty());
    let sam = Identity::new("Sam", "Rivera", "sam@example.test").unwrap();
    assert!(a.set_identity(&mut rng, sam.clone(), 100).unwrap());
    let events = a.journal().len();
    assert!(
        !a.set_identity(&mut rng, sam.clone(), 150).unwrap(),
        "an unchanged identity writes nothing"
    );
    assert_eq!(a.journal().len(), events);
    sync(&mut a, &mut b, &mut rng);
    assert_eq!(b.identity(), sam);
    // Concurrent changes: the later one wins on both.
    let work = Identity::new("Sam", "Rivera", "sam@work.example.test").unwrap();
    let alex = Identity::new("Alex", "Rivera", "sam@example.test").unwrap();
    a.set_identity(&mut rng, work.clone(), 300).unwrap();
    b.set_identity(&mut rng, alex, 200).unwrap();
    sync(&mut a, &mut b, &mut rng);
    assert_eq!(a.identity(), work);
    assert_eq!(b.identity(), work);
    // Sealed in the store, and it reopens.
    let store = a.store_bytes();
    assert!(!contains(&store, b"sam@work.example.test"));
    assert_eq!(Replica::open(k.clone(), &store).unwrap().identity(), work);
    // A newer value that does not decode is skipped; the older one stays.
    b.put_setting(&mut rng, &SETTING_IDENTITY, 400, b"{\"given\":1}")
        .unwrap();
    let mut c = Replica::new(k.clone());
    c.put_setting(
        &mut rng,
        &SETTING_IDENTITY,
        50,
        br#"{"email":"","family":"","given":"Old"}"#,
    )
    .unwrap();
    assert_eq!(
        b.identity(),
        Identity::default(),
        "the new value replaced every older one"
    );
    sync(&mut b, &mut c, &mut rng);
    assert_eq!(
        c.identity().given,
        "Old",
        "a newer head that does not decode is skipped"
    );
    // Clearing writes an empty identity.
    a.set_identity(&mut rng, Identity::default(), 600).unwrap();
    assert!(a.identity().is_empty());
}
