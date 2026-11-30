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
        json!({"username": "fixture", "password": "fixture password never used", "form": null})
    );
    assert_eq!(
        answer_native(
            Some(&vault),
            &json!({"action": "list", "origin": "https://login.example.test"})
        ),
        json!({"entries": [{"id": id, "title": "Fixture", "username": "fixture"}], "canAdd": true, "hasIdentity": false})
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

// --- Chrome writes: create and learn -----------------------------------------

use keyshoal_core::fill::{
    Answer, Budget, Form, MAX_CREATES, MAX_LEARNS, MAX_UPDATES_PER_LOGIN, Written, answer,
    stored_form,
};
use serde_json::Value;

const SITE: &str = "https://new.example.test";

/// Answers like the app does: a write is applied to the replica.
fn ask(vault: &mut Replica, budget: &mut Budget, request: Value) -> (Value, Option<Written>) {
    match answer(Some(vault), &request, budget, 1_000) {
        Answer::Reply(reply) => (reply, None),
        Answer::Write(write) => match write.apply(vault, &mut OsRandom, 1_000) {
            Ok((reply, written)) => (reply, Some(written)),
            Err(error) => (json!({ "error": error.to_string() }), None),
        },
    }
}

fn signin_step(id: &str) -> Value {
    json!({
        "username": {"id": "user", "name": "login", "autocomplete": "username", "type": "email", "text": ""},
        "password": {"id": id, "name": "pass", "autocomplete": "current-password", "type": "password", "text": ""},
        "submit": {"id": "", "name": "", "autocomplete": "", "type": "submit", "text": "Sign in"},
    })
}

#[test]
fn create_generates_saves_and_returns_the_login_once() {
    let mut vault = Replica::new(keys(30));
    let mut budget = Budget::default();
    let (reply, written) = ask(
        &mut vault,
        &mut budget,
        json!({"action": "create", "origin": SITE, "title": " ", "username": "me@example.test"}),
    );
    assert_eq!(written, Some(Written::Login("new.example.test".into())));
    let id = reply["id"].as_str().unwrap();
    let password = reply["password"].as_str().unwrap();
    assert_eq!(password.len(), 28, "the core generator's default length");
    assert_eq!(vault.reveal(id, None).unwrap().as_str(), password);
    let entry = &vault.catalogue().unwrap()[0];
    assert_eq!(
        (
            entry.title.as_str(),
            entry.origin.as_str(),
            entry.username.as_str()
        ),
        ("new.example.test", SITE, "me@example.test")
    );
    assert!(
        stored_form(&vault, id).is_none(),
        "a sign-up form is not remembered"
    );
    // The same username again on the same origin is refused; another is fine.
    let (again, written) = ask(
        &mut vault,
        &mut budget,
        json!({"action": "create", "origin": SITE, "title": "x", "username": "me@example.test"}),
    );
    assert!(written.is_none());
    assert_eq!(
        again["error"],
        "Keyshoal already has a login with this username for this website."
    );
    let (other, _) = ask(
        &mut vault,
        &mut budget,
        json!({"action": "create", "origin": SITE, "title": "Second", "username": "other"}),
    );
    assert!(other["password"].is_string());
    let (known, _) = ask(
        &mut vault,
        &mut budget,
        json!({"action": "known", "origin": SITE}),
    );
    assert_eq!(known, json!({"count": 2}));
}

#[test]
fn create_follows_the_origin_rules_and_the_core_limits() {
    let mut vault = Replica::new(keys(31));
    let mut budget = Budget::default();
    for origin in [
        "http://new.example.test",
        "https://new.example.test/path",
        "https://NEW.example.test",
    ] {
        let (reply, written) = ask(
            &mut vault,
            &mut budget,
            json!({"action": "create", "origin": origin, "title": "t", "username": "u"}),
        );
        assert!(written.is_none(), "{origin}");
        assert_eq!(
            reply["error"],
            "Keyshoal can only fill an exact HTTPS origin."
        );
    }
    let (reply, _) = ask(
        &mut vault,
        &mut budget,
        json!({"action": "create", "origin": SITE, "title": "t".repeat(129), "username": "u"}),
    );
    assert_eq!(reply["error"], "Enter a title and a valid username.");
    let (reply, _) = ask(
        &mut vault,
        &mut budget,
        json!({"action": "create", "origin": SITE, "title": "t", "username": "u", "password": ""}),
    );
    assert_eq!(reply["error"], "Enter a password of 1–1024 characters.");
    for bad in [
        json!({"action": "create", "origin": SITE, "username": "u"}),
        json!({"action": "create", "origin": SITE, "title": "t", "username": "u", "password": 5}),
        json!({"action": "create", "origin": SITE, "title": "t", "username": "u", "form": {"extra": 1}}),
        json!({"action": "create", "origin": SITE, "title": "t", "username": "u", "form": {}}),
    ] {
        assert_eq!(
            ask(&mut vault, &mut budget, bad).0["error"],
            "Keyshoal rejected the request."
        );
    }
    assert!(vault.catalogue().unwrap().is_empty());
    // Locked: nothing is checked or written.
    assert!(matches!(
        answer(None, &json!({"action": "create", "origin": SITE, "title": "t", "username": "u"}), &mut budget, 0),
        Answer::Reply(reply) if reply["error"] == "Open and unlock the Keyshoal desktop app first."
    ));
    // The read-only entry point never writes.
    assert_eq!(
        answer_native(
            Some(&vault),
            &json!({"action": "create", "origin": SITE, "title": "t", "username": "u"})
        ),
        json!({"error": "Keyshoal rejected the request."})
    );
}

#[test]
fn saving_a_typed_login_keeps_its_password_and_form() {
    let mut vault = Replica::new(keys(32));
    let mut budget = Budget::default();
    let (reply, _) = ask(
        &mut vault,
        &mut budget,
        json!({"action": "create", "origin": SITE, "title": "Typed", "username": "me",
               "password": "typed on the page", "form": signin_step("pw")}),
    );
    let id = reply["id"].as_str().unwrap().to_owned();
    assert_eq!(reply["password"], "typed on the page");
    let (fill, _) = ask(
        &mut vault,
        &mut budget,
        json!({"action": "fill", "origin": SITE, "id": id}),
    );
    assert_eq!(fill["password"], "typed on the page");
    assert_eq!(
        fill["form"],
        json!({"identifier": null, "signin": signin_step("pw")})
    );
}

#[test]
fn learn_remembers_each_step_and_skips_unchanged_forms() {
    let mut vault = Replica::new(keys(33));
    let mut rng = TestRandom::new(33);
    let mut login = fields("Site", "pw");
    login.origin = SITE.into();
    let id = vault.save(&mut rng, &login, None).unwrap();
    let mut budget = Budget::default();
    let learn = |form: Value| json!({"action": "learn", "origin": SITE, "id": id, "form": form});
    let events = |vault: &Replica| vault.journal().len();

    let (reply, written) = ask(&mut vault, &mut budget, learn(signin_step("pw")));
    assert_eq!((reply, written), (json!({"ok": true}), Some(Written::Form)));
    let before = events(&vault);
    let (reply, written) = ask(&mut vault, &mut budget, learn(signin_step("pw")));
    assert_eq!((reply, written), (json!({"ok": true}), None));
    assert_eq!(events(&vault), before, "an unchanged form adds no event");

    let identifier =
        json!({"username": {"id": "identifierId", "type": "email"}, "submit": {"text": "Next"}});
    ask(&mut vault, &mut budget, learn(identifier.clone()));
    let form = stored_form(&vault, &id).unwrap();
    assert!(
        form.signin.is_some(),
        "learning the first step keeps the sign-in step"
    );
    assert_eq!(
        form.identifier
            .as_ref()
            .unwrap()
            .username
            .as_ref()
            .unwrap()
            .id,
        "identifierId"
    );
    assert_eq!(Form::decode(&form.encode()).unwrap(), form);

    // Another origin, an unknown login and a malformed step are refused.
    let wrong = json!({"action": "learn", "origin": "https://other.example.test", "id": id, "form": signin_step("x")});
    assert_eq!(
        ask(&mut vault, &mut budget, wrong).0["error"],
        "No login for this site."
    );
    let unknown =
        json!({"action": "learn", "origin": SITE, "id": "0".repeat(32), "form": signin_step("x")});
    assert_eq!(
        ask(&mut vault, &mut budget, unknown).0["error"],
        "No login for this site."
    );
    for bad in [
        json!({}),
        json!({"submit": {"text": "Go"}}),
        json!({"password": {"id": "a".repeat(257)}}),
        json!({"password": {"id": 1}}),
        json!({"password": {"value": "secret"}}),
    ] {
        assert_eq!(
            ask(&mut vault, &mut budget, learn(bad)).0["error"],
            "Keyshoal rejected the request."
        );
    }
    // A deleted login's form memory is not used and cannot be written.
    vault.delete(&id).unwrap();
    assert_eq!(
        ask(&mut vault, &mut budget, learn(signin_step("new"))).0["error"],
        "No login for this site."
    );
}

#[test]
fn chrome_writes_are_capped_and_can_be_turned_off() {
    let mut vault = Replica::new(keys(34));
    let mut rng = TestRandom::new(34);
    let mut budget = Budget::default();
    let create = |n: usize| json!({"action": "create", "origin": SITE, "title": "t", "username": format!("user {n}")});
    for n in 0..MAX_CREATES {
        assert!(ask(&mut vault, &mut budget, create(n)).1.is_some());
    }
    let (reply, written) = ask(&mut vault, &mut budget, create(99));
    assert!(written.is_none());
    assert!(
        reply["error"]
            .as_str()
            .unwrap()
            .starts_with("Chrome saved several logins")
    );
    // The window is ten minutes.
    let later = answer(
        Some(&vault),
        &create(99),
        &mut budget,
        1_000 + 10 * 60 * 1000,
    );
    assert!(matches!(later, Answer::Write(_)));

    let id = vault.catalogue().unwrap()[0].id.clone();
    for n in 0..MAX_LEARNS {
        let request = json!({"action": "learn", "origin": SITE, "id": id, "form": signin_step(&format!("pw{n}"))});
        assert!(ask(&mut vault, &mut budget, request).1.is_some());
    }
    let request =
        json!({"action": "learn", "origin": SITE, "id": id, "form": signin_step("one more")});
    assert!(
        ask(&mut vault, &mut budget, request).0["error"]
            .as_str()
            .unwrap()
            .starts_with("Chrome saved several")
    );

    vault.set_chrome_writes_allowed(&mut rng, false, 5).unwrap();
    assert!(!vault.chrome_writes_allowed());
    let mut fresh = Budget::default();
    let off = "Saving logins from Chrome is turned off in Keyshoal’s settings.";
    assert_eq!(ask(&mut vault, &mut fresh, create(200)).0["error"], off);
    let learn = json!({"action": "learn", "origin": SITE, "id": id, "form": signin_step("off")});
    assert_eq!(ask(&mut vault, &mut fresh, learn).0["error"], off);
    let (list, _) = ask(
        &mut vault,
        &mut fresh,
        json!({"action": "list", "origin": SITE}),
    );
    assert_eq!(list["canAdd"], false);
    // Reads still work.
    let (fill, _) = ask(
        &mut vault,
        &mut fresh,
        json!({"action": "fill", "origin": SITE, "id": id}),
    );
    assert!(fill["password"].is_string());
    vault.set_chrome_writes_allowed(&mut rng, true, 6).unwrap();
    assert!(vault.chrome_writes_allowed());
}

#[test]
fn update_changes_the_password_and_keeps_the_old_one_in_history() {
    let mut vault = Replica::new(keys(35));
    let mut rng = TestRandom::new(35);
    let mut login = fields("Site", "first password");
    login.origin = SITE.into();
    let id = vault.save(&mut rng, &login, None).unwrap();
    let mut budget = Budget::default();

    // Generated, as on a change-password page.
    let (reply, written) = ask(
        &mut vault,
        &mut budget,
        json!({"action": "update", "origin": SITE, "id": id}),
    );
    assert_eq!(written, Some(Written::Password("Site".into())));
    assert_eq!(
        written.unwrap().notice().unwrap(),
        "Chrome changed the password of “Site”."
    );
    assert_eq!(reply["previous"], "first password");
    let generated = reply["password"].as_str().unwrap().to_owned();
    assert_eq!(generated.len(), 28);
    assert_eq!(vault.reveal(&id, None).unwrap().as_str(), generated);
    let history = vault.history(&id, None).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].password.as_str(), "first password");
    assert_eq!(history[0].replaced_at_ms, 1_000);
    let entry = &vault.catalogue().unwrap()[0];
    assert_eq!(
        (
            entry.title.as_str(),
            entry.username.as_str(),
            entry.origin.as_str()
        ),
        ("Site", "fixture", SITE)
    );

    // Typed on a sign-in form: the same password writes nothing.
    let before = vault.journal().len();
    let (reply, written) = ask(
        &mut vault,
        &mut budget,
        json!({"action": "update", "origin": SITE, "id": id, "password": generated}),
    );
    assert_eq!(
        (reply, written),
        (json!({"id": id, "unchanged": true}), None)
    );
    assert_eq!(vault.journal().len(), before);
    let (reply, _) = ask(
        &mut vault,
        &mut budget,
        json!({"action": "update", "origin": SITE, "id": id, "password": "typed new"}),
    );
    assert_eq!(reply["previous"], generated);
    let history: Vec<String> = vault
        .history(&id, None)
        .unwrap()
        .iter()
        .map(|p| p.password.to_string())
        .collect();
    assert_eq!(history, [generated.as_str(), "first password"]);

    // At most three changes per login in ten minutes.
    let (_, written) = ask(
        &mut vault,
        &mut budget,
        json!({"action": "update", "origin": SITE, "id": id}),
    );
    assert!(written.is_some());
    assert_eq!(MAX_UPDATES_PER_LOGIN, 3);
    let (reply, written) = ask(
        &mut vault,
        &mut budget,
        json!({"action": "update", "origin": SITE, "id": id}),
    );
    assert!(written.is_none());
    assert!(
        reply["error"]
            .as_str()
            .unwrap()
            .starts_with("Chrome changed this password several times")
    );
    assert_eq!(vault.history(&id, None).unwrap().len(), 3);

    // Another origin, an unknown login, a bad password and writes off are refused.
    let mut fresh = Budget::default();
    let other = json!({"action": "update", "origin": "https://other.example.test", "id": id});
    assert_eq!(
        ask(&mut vault, &mut fresh, other).0["error"],
        "No login for this site."
    );
    let unknown = json!({"action": "update", "origin": SITE, "id": "0".repeat(32)});
    assert_eq!(
        ask(&mut vault, &mut fresh, unknown).0["error"],
        "No login for this site."
    );
    let bad = json!({"action": "update", "origin": SITE, "id": id, "password": 5});
    assert_eq!(
        ask(&mut vault, &mut fresh, bad).0["error"],
        "Keyshoal rejected the request."
    );
    let empty = json!({"action": "update", "origin": SITE, "id": id, "password": ""});
    assert_eq!(
        ask(&mut vault, &mut fresh, empty).0["error"],
        "Enter a password of 1–1024 characters."
    );
    vault.set_chrome_writes_allowed(&mut rng, false, 5).unwrap();
    let off = json!({"action": "update", "origin": SITE, "id": id});
    assert_eq!(
        ask(&mut vault, &mut fresh, off).0["error"],
        "Saving logins from Chrome is turned off in Keyshoal’s settings."
    );
}

#[test]
fn a_login_without_a_website_is_never_offered_to_chrome() {
    let mut vault = Replica::new(keys(36));
    let mut rng = TestRandom::new(36);
    let mut login = fields("Local login", "local password");
    login.origin = String::new();
    login.username = "me".into();
    let id = vault.save(&mut rng, &login, None).unwrap();
    assert_eq!(vault.catalogue().unwrap()[0].origin, "");
    let mut budget = Budget::default();
    let (known, _) = ask(
        &mut vault,
        &mut budget,
        json!({"action": "known", "origin": SITE}),
    );
    assert_eq!(known, json!({"count": 0}));
    let (list, _) = ask(
        &mut vault,
        &mut budget,
        json!({"action": "list", "origin": SITE}),
    );
    assert_eq!(list["entries"], json!([]));
    for request in [
        json!({"action": "fill", "origin": SITE, "id": id}),
        json!({"action": "update", "origin": SITE, "id": id}),
        json!({"action": "update", "origin": SITE, "id": id, "password": "typed"}),
        json!({"action": "learn", "origin": SITE, "id": id, "form": signin_step("pw")}),
    ] {
        let (reply, written) = ask(&mut vault, &mut budget, request);
        assert_eq!(reply["error"], "No login for this site.");
        assert!(written.is_none());
    }
    // An empty origin is never a request's origin.
    let (reply, _) = ask(
        &mut vault,
        &mut budget,
        json!({"action": "list", "origin": ""}),
    );
    assert_eq!(
        reply["error"],
        "Keyshoal can only fill an exact HTTPS origin."
    );
    // The same username on a website is a different login.
    let (created, _) = ask(
        &mut vault,
        &mut budget,
        json!({"action": "create", "origin": SITE, "title": "Site", "username": "me"}),
    );
    assert!(created["password"].is_string());
    assert_eq!(vault.reveal(&id, None).unwrap().as_str(), "local password");
    assert!(vault.history(&id, None).unwrap().is_empty());
}

#[test]
fn identity_goes_only_to_an_https_request_while_unlocked() {
    use keyshoal_core::Identity;
    let mut rng = TestRandom::new(80);
    let mut vault = Replica::new(keys(80));
    let ask = |vault: &Replica, origin: &str| {
        answer_native(
            Some(vault),
            &json!({"action": "identity", "origin": origin}),
        )
    };
    assert_eq!(
        ask(&vault, SITE),
        json!({"error": "Add your name and email in Keyshoal first."})
    );
    let list = answer_native(Some(&vault), &json!({"action": "list", "origin": SITE}));
    assert_eq!(list["hasIdentity"], false);
    vault
        .set_identity(
            &mut rng,
            Identity::new("Sam", "", "sam@example.test").unwrap(),
            1,
        )
        .unwrap();
    assert_eq!(
        ask(&vault, SITE),
        json!({"given": "Sam", "family": "", "email": "sam@example.test"})
    );
    let list = answer_native(Some(&vault), &json!({"action": "list", "origin": SITE}));
    assert_eq!(list["hasIdentity"], true);
    for origin in [
        "http://new.example.test",
        "https://new.example.test/path",
        "chrome://settings",
    ] {
        assert_eq!(
            ask(&vault, origin),
            json!({"error": "Keyshoal can only fill an exact HTTPS origin."}),
            "{origin}"
        );
    }
    assert_eq!(
        answer_native(None, &json!({"action": "identity", "origin": SITE})),
        json!({"error": "Open and unlock the Keyshoal desktop app first."})
    );
    let known = answer_native(Some(&vault), &json!({"action": "known", "origin": SITE}));
    assert_eq!(known, json!({"count": 0}), "the badge never hears of it");
}
