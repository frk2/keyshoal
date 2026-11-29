//! Chrome fill rules: what the app answers to the extension's requests, as
//! `docs/spec.md` ("Chrome fill rules") sets them.

use serde_json::{Value, json};

use crate::{Error, Replica, Result, limits::MAX_ORIGIN_BYTES};

/// The canonical origin of a website address: `https://` or `http://`, no
/// embedded credentials. Paths, queries and default ports are dropped.
pub fn allowed_origin(value: &str) -> Result<String> {
    let lower = value.get(..8).unwrap_or(value).to_ascii_lowercase();
    if value.len() > MAX_ORIGIN_BYTES
        || !(lower.starts_with("https://") || lower.starts_with("http://"))
    {
        return Err(Error::Input(
            "Enter a website address starting with https:// or http://.",
        ));
    }
    let url = url::Url::parse(value)
        .map_err(|_| Error::Input("Enter a website address starting with https:// or http://."))?;
    if !matches!(url.scheme(), "https" | "http")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.host_str().is_none_or(str::is_empty)
    {
        return Err(Error::Input(
            "Enter a website address without embedded credentials.",
        ));
    }
    Ok(url.origin().ascii_serialization())
}

const MAX_LIST: usize = 100;

fn error(message: &str) -> Value {
    json!({ "error": message })
}

/// Answers one request from the Chrome extension's native host, as JSON.
///
/// - `{"action":"list","origin":"https://…"}` lists up to 100 `{id,title}`
///   for logins saved for exactly that HTTPS origin.
/// - `{"action":"fill","origin":"https://…","id":"…"}` returns
///   `{username,password}` for one of them.
///
/// A login with competing versions is never filled. Errors come back as
/// `{"error":"…"}`. `replica` is `None` while the vault is locked.
pub fn answer_native(replica: Option<&Replica>, request: &Value) -> Value {
    match answer(replica, request) {
        Ok(value) => value,
        Err(_) => error("Keyshoal rejected the request."),
    }
}

/// Same as [`answer_native`] for a raw JSON request.
pub fn answer_native_json(replica: Option<&Replica>, request: &str) -> String {
    let reply = match serde_json::from_str::<Value>(request) {
        Ok(value) => answer_native(replica, &value),
        Err(_) => error("Keyshoal rejected the request."),
    };
    reply.to_string()
}

fn answer(replica: Option<&Replica>, request: &Value) -> Result<Value> {
    let Some(replica) = replica else {
        return Ok(error("Open and unlock the Keyshoal desktop app first."));
    };
    let origin = request.get("origin").and_then(Value::as_str);
    let Some(origin) = origin.filter(|origin| {
        origin.starts_with("https://") && allowed_origin(origin).ok().as_deref() == Some(*origin)
    }) else {
        return Ok(error("Keyshoal can only fill an exact HTTPS origin."));
    };
    let same: Vec<_> = replica
        .catalogue()?
        .into_iter()
        .filter(|item| item.origin == origin)
        .collect();
    let matching: Vec<_> = same.iter().filter(|item| !item.conflict).collect();
    if matching.is_empty() && same.iter().any(|item| item.conflict) {
        return Ok(error(
            "Resolve this login’s conflict in Keyshoal before filling it.",
        ));
    }
    match request.get("action").and_then(Value::as_str) {
        Some("list") => Ok(json!({
            "entries": matching.iter().take(MAX_LIST).map(|item| json!({ "id": item.id, "title": item.title })).collect::<Vec<_>>()
        })),
        Some("fill") => {
            let id = request.get("id").and_then(Value::as_str);
            if let Some(item) = matching.iter().find(|item| Some(item.id.as_str()) == id) {
                let password = replica.reveal(&item.id, None)?;
                return Ok(json!({ "username": item.username, "password": password.as_str() }));
            }
            Ok(error("No login for this site."))
        }
        _ => Ok(error("No login for this site.")),
    }
}
