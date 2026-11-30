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
    assert_eq!(answer_native(Some(&a), &list), json!({"entries": []}));

    login.origin = "https://Fixture.example.test:443/signin".into();
    assert_eq!(a.save(&mut rng, &login, Some(&id)).unwrap(), id);
    assert_eq!(
        answer_native(Some(&a), &list),
        json!({"entries": [{"id": id, "title": "Fixture"}]})
    );
    assert_eq!(
        answer_native(Some(&a), &fill),
        json!({"username": login.username, "password": "fixture password"})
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
    assert_eq!(answer_native(Some(&b), &list), json!({"entries": []}));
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
    assert_eq!(listed, json!({"entries": [{"id": id, "title": "Fixture"}]}));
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
