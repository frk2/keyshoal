//! Chrome fill rules: what the app answers to the extension's requests, as
//! `docs/spec.md` ("Chrome fill rules") sets them.
//!
//! Reads (`known`, `list`, `fill`, `identity`) are answered from the open
//! replica.
//! Writes (`create`, `update`, `learn`) are checked here and come back as a
//! [`PendingWrite`], which the app applies to a copy of its session and
//! saves. The browser can add a login, change a login's password (the old one
//! goes into the login's history) and write a login's form memory. It never
//! deletes a login.

use std::collections::VecDeque;

use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use crate::{
    Error, Random, Replica, Result,
    limits::{DEFAULT_GENERATED, MAX_ORIGIN_BYTES},
    password,
    record::LoginFields,
};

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
/// Most logins Chrome may add, and form memories it may write, per window.
pub const MAX_CREATES: usize = 10;
pub const MAX_LEARNS: usize = 30;
/// Most password changes Chrome may make per window, in all and per login.
/// Five changes would push every earlier password out of the history.
pub const MAX_UPDATES: usize = 10;
pub const MAX_UPDATES_PER_LOGIN: usize = 3;
pub const WRITE_WINDOW_MS: u64 = 10 * 60 * 1000;
/// Longest value of one form memory field, in bytes.
pub const MAX_FORM_TEXT: usize = 256;

const LOCKED: &str = "Open and unlock the Keyshoal desktop app first.";
const REJECTED: &str = "Keyshoal rejected the request.";
const NOT_HTTPS: &str = "Keyshoal can only fill an exact HTTPS origin.";
const NO_LOGIN: &str = "No login for this site.";
const CONFLICT: &str = "Resolve this login’s conflict in Keyshoal before filling it.";
const WRITES_OFF: &str = "Saving logins from Chrome is turned off in Keyshoal’s settings.";
const DUPLICATE: &str = "Keyshoal already has a login with this username for this website.";
const TOO_MANY: &str = "Chrome saved several logins in the last few minutes. Wait a few minutes, or save this login in Keyshoal.";
const NO_IDENTITY: &str = "Add your name and email in Keyshoal first.";
const TOO_MANY_CHANGES: &str = "Chrome changed this password several times in the last few minutes. Wait a few minutes, or change it in Keyshoal.";

fn error(message: &str) -> Value {
    json!({ "error": message })
}

/// `{"error":"…"}` as JSON, for a write that failed while it was saved.
pub fn error_json(message: &str) -> String {
    error(message).to_string()
}

// ---------------------------------------------------------------------------
// Form memory

/// How the extension finds one field or button again: its `id`, `name`,
/// `autocomplete` and `type` attributes, and for a button its label. Any of
/// them may be empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Field {
    pub id: String,
    pub name: String,
    pub autocomplete: String,
    pub kind: String,
    pub text: String,
}

/// One step of a sign-in: the fields filled and the button that submits it.
/// A step with a password field is the sign-in step; a step with only a
/// username field is the first page of a two-step sign-in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Step {
    pub username: Option<Field>,
    pub password: Option<Field>,
    pub submit: Option<Field>,
}

/// A login's form memory.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Form {
    /// The username-only first step of a two-step sign-in.
    pub identifier: Option<Step>,
    /// The step with the password field.
    pub signin: Option<Step>,
}

fn strict_object<'a>(value: &'a Value, keys: &[&str]) -> Result<&'a Map<String, Value>> {
    let bad = Error::Input("Keyshoal rejected the form memory.");
    let object = value.as_object().ok_or(bad.clone())?;
    if object.keys().any(|key| !keys.contains(&key.as_str())) {
        return Err(bad);
    }
    Ok(object)
}

fn optional<T>(
    object: &Map<String, Value>,
    key: &str,
    parse: impl Fn(&Value) -> Result<T>,
) -> Result<Option<T>> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => parse(value).map(Some),
    }
}

impl Field {
    const KEYS: [&'static str; 5] = ["id", "name", "autocomplete", "type", "text"];

    fn parse(value: &Value) -> Result<Self> {
        let object = strict_object(value, &Self::KEYS)?;
        let text = |key: &str| -> Result<String> {
            match object.get(key) {
                None => Ok(String::new()),
                Some(Value::String(text)) if text.len() <= MAX_FORM_TEXT => Ok(text.clone()),
                Some(_) => Err(Error::Input("Keyshoal rejected the form memory.")),
            }
        };
        Ok(Self {
            id: text("id")?,
            name: text("name")?,
            autocomplete: text("autocomplete")?,
            kind: text("type")?,
            text: text("text")?,
        })
    }

    fn to_json(&self) -> Value {
        json!({
            "id": self.id, "name": self.name, "autocomplete": self.autocomplete,
            "type": self.kind, "text": self.text,
        })
    }
}

impl Step {
    /// Parses a step: it needs a password field, or else a username field.
    pub fn parse(value: &Value) -> Result<Self> {
        let object = strict_object(value, &["username", "password", "submit"])?;
        let step = Self {
            username: optional(object, "username", Field::parse)?,
            password: optional(object, "password", Field::parse)?,
            submit: optional(object, "submit", Field::parse)?,
        };
        if step.password.is_none() && step.username.is_none() {
            return Err(Error::Input("Keyshoal rejected the form memory."));
        }
        Ok(step)
    }

    fn to_json(&self) -> Value {
        let field = |f: &Option<Field>| f.as_ref().map_or(Value::Null, Field::to_json);
        json!({
            "username": field(&self.username),
            "password": field(&self.password),
            "submit": field(&self.submit),
        })
    }
}

impl Form {
    pub fn parse(value: &Value) -> Result<Self> {
        let object = strict_object(value, &["identifier", "signin"])?;
        let form = Self {
            identifier: optional(object, "identifier", Step::parse)?,
            signin: optional(object, "signin", Step::parse)?,
        };
        let bad = Error::Input("Keyshoal rejected the form memory.");
        if form
            .identifier
            .as_ref()
            .is_some_and(|step| step.password.is_some())
            || form
                .signin
                .as_ref()
                .is_some_and(|step| step.password.is_none())
        {
            return Err(bad);
        }
        Ok(form)
    }

    pub fn to_json(&self) -> Value {
        let step = |s: &Option<Step>| s.as_ref().map_or(Value::Null, Step::to_json);
        json!({ "identifier": step(&self.identifier), "signin": step(&self.signin) })
    }

    /// The stored bytes: compact JSON with sorted keys.
    pub fn encode(&self) -> Vec<u8> {
        self.to_json().to_string().into_bytes()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let value: Value =
            serde_json::from_slice(bytes).map_err(|_| Error::Damaged("Damaged form memory."))?;
        Self::parse(&value).map_err(|_| Error::Damaged("Damaged form memory."))
    }

    /// This form with `step` remembered in its place.
    pub fn with(&self, step: Step) -> Self {
        let mut next = self.clone();
        if step.password.is_some() {
            next.signin = Some(step);
        } else {
            next.identifier = Some(step);
        }
        next
    }
}

/// A login's form memory, or none if it has none or it does not open.
pub fn stored_form(replica: &Replica, id: &str) -> Option<Form> {
    replica.form(id).and_then(|bytes| Form::decode(&bytes).ok())
}

// ---------------------------------------------------------------------------
// Requests

enum Action {
    Known,
    List,
    Identity,
    Fill {
        id: String,
    },
    Create {
        title: String,
        username: String,
        /// `None`: Keyshoal generates one.
        password: Option<Zeroizing<String>>,
        form: Option<Step>,
    },
    Learn {
        id: String,
        step: Step,
    },
    Update {
        id: String,
        /// `None`: Keyshoal generates one.
        password: Option<Zeroizing<String>>,
    },
}

struct Request {
    origin: String,
    action: Action,
}

fn exact_https(origin: Option<&str>) -> Option<String> {
    origin
        .filter(|origin| {
            origin.starts_with("https://")
                && allowed_origin(origin).ok().as_deref() == Some(*origin)
        })
        .map(str::to_owned)
}

fn text(request: &Value, key: &str) -> Option<String> {
    request.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// Parses a request, or gives the reply that refuses it.
fn parse(request: &Value) -> std::result::Result<Request, Value> {
    let Some(origin) = exact_https(request.get("origin").and_then(Value::as_str)) else {
        return Err(error(NOT_HTTPS));
    };
    let rejected = || error(REJECTED);
    let action = match request.get("action").and_then(Value::as_str) {
        Some("known") => Action::Known,
        Some("list") => Action::List,
        Some("identity") => Action::Identity,
        Some("fill") => Action::Fill {
            id: text(request, "id").unwrap_or_default(),
        },
        Some("create") => Action::Create {
            title: text(request, "title").ok_or_else(rejected)?,
            username: text(request, "username").ok_or_else(rejected)?,
            password: match request.get("password") {
                None | Some(Value::Null) => None,
                Some(Value::String(password)) => Some(Zeroizing::new(password.clone())),
                Some(_) => return Err(rejected()),
            },
            form: match request.get("form") {
                None | Some(Value::Null) => None,
                Some(value) => Some(Step::parse(value).map_err(|_| rejected())?),
            },
        },
        Some("update") => Action::Update {
            id: text(request, "id").ok_or_else(rejected)?,
            password: match request.get("password") {
                None | Some(Value::Null) => None,
                Some(Value::String(password)) => Some(Zeroizing::new(password.clone())),
                Some(_) => return Err(rejected()),
            },
        },
        Some("learn") => Action::Learn {
            id: text(request, "id").ok_or_else(rejected)?,
            step: Step::parse(request.get("form").unwrap_or(&Value::Null))
                .map_err(|_| rejected())?,
        },
        _ => return Err(error(NO_LOGIN)),
    };
    Ok(Request { origin, action })
}

/// The logins saved for exactly this origin, and which of them can fill.
fn at_origin(replica: &Replica, origin: &str) -> Result<Vec<crate::Entry>> {
    Ok(replica
        .catalogue()?
        .into_iter()
        .filter(|item| item.origin == origin)
        .collect())
}

/// Answers one read-only request from the Chrome extension's native host, as
/// JSON. A write request gets `{"error":"Keyshoal rejected the request."}`:
/// writes go through [`answer`].
///
/// A login with competing versions is never filled. Errors come back as
/// `{"error":"…"}`. `replica` is `None` while the vault is locked.
pub fn answer_native(replica: Option<&Replica>, request: &Value) -> Value {
    match answer(replica, request, &mut Budget::default(), 0) {
        Answer::Reply(reply) => reply,
        Answer::Write(_) => error(REJECTED),
    }
}

/// Same as [`answer_native`] for a raw JSON request.
pub fn answer_native_json(replica: Option<&Replica>, request: &str) -> String {
    let reply = match serde_json::from_str::<Value>(request) {
        Ok(value) => answer_native(replica, &value),
        Err(_) => error(REJECTED),
    };
    reply.to_string()
}

/// How many writes Chrome made recently, to cap them.
#[derive(Debug, Clone, Default)]
pub struct Budget {
    creates: VecDeque<u64>,
    learns: VecDeque<u64>,
    /// Each password change: when, and which login.
    updates: VecDeque<(u64, String)>,
}

impl Budget {
    fn take(times: &mut VecDeque<u64>, limit: usize, now_ms: u64) -> bool {
        while times
            .front()
            .is_some_and(|&at| now_ms.saturating_sub(at) >= WRITE_WINDOW_MS || at > now_ms)
        {
            times.pop_front();
        }
        if times.len() >= limit {
            return false;
        }
        times.push_back(now_ms);
        true
    }

    fn take_update(&mut self, id: &str, now_ms: u64) -> std::result::Result<(), &'static str> {
        let updates = &mut self.updates;
        updates.retain(|(at, _)| now_ms.saturating_sub(*at) < WRITE_WINDOW_MS && *at <= now_ms);
        if updates.iter().filter(|(_, login)| login == id).count() >= MAX_UPDATES_PER_LOGIN {
            return Err(TOO_MANY_CHANGES);
        }
        if updates.len() >= MAX_UPDATES {
            return Err(TOO_MANY);
        }
        updates.push_back((now_ms, id.to_owned()));
        Ok(())
    }
}

/// What [`answer`] decided.
pub enum Answer {
    /// Send this back.
    Reply(Value),
    /// Apply this to a copy of the session, save it, then send its reply.
    Write(Box<PendingWrite>),
}

/// A checked `create`, `update` or `learn`.
pub struct PendingWrite {
    origin: String,
    kind: WriteKind,
}

enum WriteKind {
    Create {
        title: String,
        username: String,
        password: Option<Zeroizing<String>>,
        form: Option<Box<Step>>,
    },
    Learn {
        id: String,
        form: Box<Form>,
    },
    Update {
        id: String,
        password: Option<Zeroizing<String>>,
    },
}

/// What a write changed, for the app to tell the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Written {
    /// A new login, with its title.
    Login(String),
    /// A login's new password, with the login's title.
    Password(String),
    /// A login's form memory.
    Form,
}

impl Written {
    /// What the app shows, so no login is added or changed unseen.
    pub fn notice(&self) -> Option<String> {
        match self {
            Self::Login(title) => Some(format!("Chrome added “{title}”.")),
            Self::Password(title) => Some(format!("Chrome changed the password of “{title}”.")),
            Self::Form => None,
        }
    }
}

/// Answers one request from the Chrome extension, with the rules in
/// `docs/spec.md` ("Chrome fill rules"). Writes are checked against the
/// replica as it is now and against `budget`, and come back as
/// [`Answer::Write`].
pub fn answer(
    replica: Option<&Replica>,
    request: &Value,
    budget: &mut Budget,
    now_ms: u64,
) -> Answer {
    let Some(replica) = replica else {
        return Answer::Reply(error(LOCKED));
    };
    let request = match parse(request) {
        Ok(request) => request,
        Err(reply) => return Answer::Reply(reply),
    };
    match decide(replica, request, budget, now_ms) {
        Ok(answer) => answer,
        Err(_) => Answer::Reply(error(REJECTED)),
    }
}

/// Same as [`answer`] for a raw JSON request.
pub fn answer_json(
    replica: Option<&Replica>,
    request: &str,
    budget: &mut Budget,
    now_ms: u64,
) -> Answer {
    match serde_json::from_str::<Value>(request) {
        Ok(value) => answer(replica, &value, budget, now_ms),
        Err(_) => Answer::Reply(error(REJECTED)),
    }
}

fn decide(replica: &Replica, request: Request, budget: &mut Budget, now_ms: u64) -> Result<Answer> {
    let reply = |value| Ok(Answer::Reply(value));
    let same = at_origin(replica, &request.origin)?;
    let matching: Vec<_> = same.iter().filter(|item| !item.conflict).collect();
    let only_conflicts = matching.is_empty() && same.iter().any(|item| item.conflict);
    match request.action {
        Action::Known => reply(json!({ "count": same.len() })),
        Action::List if only_conflicts => reply(error(CONFLICT)),
        Action::List => reply(json!({
            "entries": matching.iter().take(MAX_LIST).map(|item| json!({
                "id": item.id, "title": item.title, "username": item.username
            })).collect::<Vec<_>>(),
            "canAdd": replica.chrome_writes_allowed(),
            "hasIdentity": !replica.identity().is_empty(),
        })),
        Action::Identity => {
            let identity = replica.identity();
            if identity.is_empty() {
                return reply(error(NO_IDENTITY));
            }
            reply(
                json!({ "given": identity.given, "family": identity.family, "email": identity.email }),
            )
        }
        Action::Fill { .. } if only_conflicts => reply(error(CONFLICT)),
        Action::Fill { id } => {
            let Some(item) = matching.iter().find(|item| item.id == id) else {
                return reply(error(NO_LOGIN));
            };
            let password = replica.reveal(&item.id, None)?;
            let form = stored_form(replica, &item.id).map_or(Value::Null, |form| form.to_json());
            reply(json!({ "username": item.username, "password": password.as_str(), "form": form }))
        }
        Action::Create {
            title,
            username,
            password,
            form,
        } => {
            if !replica.chrome_writes_allowed() {
                return reply(error(WRITES_OFF));
            }
            if same.iter().any(|item| item.username == username) {
                return reply(error(DUPLICATE));
            }
            if !Budget::take(&mut budget.creates, MAX_CREATES, now_ms) {
                return reply(error(TOO_MANY));
            }
            Ok(Answer::Write(Box::new(PendingWrite {
                origin: request.origin,
                kind: WriteKind::Create {
                    title,
                    username,
                    password,
                    form: form.map(Box::new),
                },
            })))
        }
        Action::Update { id, password } => {
            if !replica.chrome_writes_allowed() {
                return reply(error(WRITES_OFF));
            }
            if !matching.iter().any(|item| item.id == id) {
                return reply(error(NO_LOGIN));
            }
            if let Some(password) = &password {
                let current = replica.reveal(&id, None)?;
                if current.as_str() == password.as_str() {
                    return reply(json!({ "id": id, "unchanged": true }));
                }
            }
            if let Err(message) = budget.take_update(&id, now_ms) {
                return reply(error(message));
            }
            Ok(Answer::Write(Box::new(PendingWrite {
                origin: request.origin,
                kind: WriteKind::Update { id, password },
            })))
        }
        Action::Learn { id, step } => {
            if !replica.chrome_writes_allowed() {
                return reply(error(WRITES_OFF));
            }
            if !matching.iter().any(|item| item.id == id) {
                return reply(error(NO_LOGIN));
            }
            let current = stored_form(replica, &id).unwrap_or_default();
            let form = current.with(step);
            if form == current {
                return reply(json!({ "ok": true }));
            }
            if !Budget::take(&mut budget.learns, MAX_LEARNS, now_ms) {
                return reply(error(TOO_MANY));
            }
            Ok(Answer::Write(Box::new(PendingWrite {
                origin: request.origin,
                kind: WriteKind::Learn {
                    id,
                    form: Box::new(form),
                },
            })))
        }
    }
}

impl PendingWrite {
    /// Applies the write to `replica` (a copy the caller saves afterwards).
    /// Returns the reply for the extension and what changed. An `Err`
    /// message can be shown as it is.
    pub fn apply(
        &self,
        replica: &mut Replica,
        rng: &mut dyn Random,
        now_ms: u64,
    ) -> Result<(Value, Written)> {
        match &self.kind {
            WriteKind::Create {
                title,
                username,
                password,
                form,
            } => {
                let password = match password {
                    Some(password) => password.clone(),
                    None => password::generate(rng, DEFAULT_GENERATED)?,
                };
                let title = match title.trim() {
                    "" => self.origin.trim_start_matches("https://").to_owned(),
                    title => title.to_owned(),
                };
                let login = LoginFields {
                    title,
                    origin: self.origin.clone(),
                    username: username.clone(),
                    password,
                };
                let id = replica.save_at(rng, &login, None, now_ms)?;
                if let Some(step) = form {
                    replica.put_form(
                        rng,
                        &id,
                        now_ms,
                        &Form::default().with(step.as_ref().clone()).encode(),
                    )?;
                }
                let reply = json!({
                    "id": id, "title": login.title, "username": login.username,
                    "password": login.password.as_str(),
                });
                Ok((reply, Written::Login(login.title.clone())))
            }
            WriteKind::Learn { id, form } => {
                replica.put_form(rng, id, now_ms, &form.encode())?;
                Ok((json!({ "ok": true }), Written::Form))
            }
            WriteKind::Update { id, password } => {
                let entry = replica
                    .catalogue()?
                    .into_iter()
                    .find(|item| &item.id == id && item.origin == self.origin && !item.conflict)
                    .ok_or(crate::Error::NotFound)?;
                let previous = replica.reveal(id, None)?;
                let password = match password {
                    Some(password) => password.clone(),
                    None => password::generate(rng, DEFAULT_GENERATED)?,
                };
                let login = LoginFields {
                    title: entry.title,
                    origin: entry.origin,
                    username: entry.username,
                    password,
                };
                replica.save_at(rng, &login, Some(id), now_ms)?;
                let reply = json!({
                    "id": id, "title": login.title, "username": login.username,
                    "password": login.password.as_str(), "previous": previous.as_str(),
                });
                Ok((reply, Written::Password(login.title.clone())))
            }
        }
    }
}
