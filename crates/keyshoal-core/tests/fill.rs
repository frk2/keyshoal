//! Ports the origin, generator and bridge checks of `tests/vault.test.mjs`.

mod common;

use common::{TestRandom, fields, keys};
use keyshoal_core::{
    OsRandom, Replica,
    fill::{allowed_origin, answer_native, answer_native_json},
    password::generate,
};
use serde_json::json;

#[test]
fn origins_are_canonical_and_credentials_or_other_schemes_are_refused() {
    assert_eq!(
        allowed_origin("https://example.test:444/path").unwrap(),
        "https://example.test:444"
    );
    assert_eq!(
        allowed_origin("HTTPS://EXAMPLE.test:443/").unwrap(),
        "https://example.test"
    );
    assert_eq!(
        allowed_origin("http://example.test:80").unwrap(),
        "http://example.test"
    );
    assert_eq!(
        allowed_origin("https://bücher.example/").unwrap(),
        "https://xn--bcher-kva.example"
    );
    assert_eq!(
        allowed_origin("https://[::1]:8443/x").unwrap(),
        "https://[::1]:8443"
    );
    for bad in [
        "https://user:secret@example.test",
        "https://user@example.test",
        "javascript:alert(1)",
        "ftp://example.test",
        "example.test",
        "https://",
        "",
    ] {
        assert!(allowed_origin(bad).is_err(), "{bad}");
    }
    assert!(allowed_origin(&format!("https://example.test/{}", "a".repeat(2048))).is_err());
}

#[test]
fn generated_passwords_follow_the_rules() {
    let mut rng = OsRandom;
    assert!(generate(&mut rng, 19).is_err());
    assert!(generate(&mut rng, 129).is_err());
    assert_eq!(generate(&mut rng, 128).unwrap().len(), 128);
    let samples: std::collections::BTreeSet<String> = (0..50)
        .map(|_| generate(&mut rng, 28).unwrap().to_string())
        .collect();
    assert_eq!(samples.len(), 50);
    for password in &samples {
        assert_eq!(password.len(), 28);
        assert!(password.chars().any(|c| c.is_ascii_uppercase()));
        assert!(password.chars().any(|c| c.is_ascii_lowercase()));
        assert!(password.chars().any(|c| c.is_ascii_digit()));
        assert!(password.chars().any(|c| !c.is_ascii_alphanumeric()));
        assert!(
            password
                .bytes()
                .all(|b| keyshoal_core::password::ALPHABET.contains(&b))
        );
    }
}

#[test]
fn bridge_fills_only_the_exact_https_origin() {
    let mut rng = TestRandom::new(20);
    let mut vault = Replica::new(keys(20));
    let mut login = fields("Fixture", "fixture password never used");
    login.origin = "https://login.example.test/signin".into();
    let id = vault.save(&mut rng, &login, None).unwrap();
    for origin in [
        "http://login.example.test",
        "https://evil.test",
        "https://sub.login.example.test",
        "https://login.example.test:444",
        "https://login.example.test/signin",
        "https://LOGIN.example.test",
    ] {
        let reply = answer_native(
            Some(&vault),
            &json!({"action": "fill", "origin": origin, "id": id}),
        );
        assert!(reply.get("password").is_none(), "{origin}");
    }
    assert_eq!(
        answer_native(
            None,
            &json!({"action": "fill", "origin": "https://login.example.test", "id": id})
        ),
        json!({"error": "Open and unlock the Keyshoal desktop app first."})
    );
    assert_eq!(
        answer_native(
            Some(&vault),
            &json!({"action": "fill", "origin": "https://login.example.test", "id": id})
        ),
        json!({"username": "fixture", "password": "fixture password never used"})
    );
    assert_eq!(
        answer_native(
            Some(&vault),
            &json!({"action": "list", "origin": "https://login.example.test"})
        ),
        json!({"entries": [{"id": id, "title": "Fixture"}]})
    );
    assert_eq!(
        answer_native(
            Some(&vault),
            &json!({"action": "fill", "origin": "https://login.example.test", "id": "0".repeat(32)})
        ),
        json!({"error": "No login for this site."})
    );
    assert_eq!(
        answer_native(
            Some(&vault),
            &json!({"action": "other", "origin": "https://login.example.test"})
        ),
        json!({"error": "No login for this site."})
    );
    assert_eq!(
        answer_native(Some(&vault), &json!("text")),
        json!({"error": "Keyshoal can only fill an exact HTTPS origin."})
    );
    assert_eq!(
        answer_native_json(Some(&vault), "{not json"),
        r#"{"error":"Keyshoal rejected the request."}"#
    );
    // The list caps at 100 entries.
    for n in 0..105 {
        let mut more = fields(&format!("Login {n}"), "x");
        more.origin = "https://many.example.test".into();
        vault.save(&mut rng, &more, None).unwrap();
    }
    let listed = answer_native(
        Some(&vault),
        &json!({"action": "list", "origin": "https://many.example.test"}),
    );
    assert_eq!(listed["entries"].as_array().unwrap().len(), 100);
}
