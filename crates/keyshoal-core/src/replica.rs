//! One device's copy of a vault: its keys and its journal.

use std::collections::BTreeSet;
use std::sync::Arc;

use zeroize::Zeroizing;

use crate::{
    Error, Identity, Random, Result,
    crypto::{self, hex, sha256, unhex},
    journal::{self, Event, EventId, Journal, Kind},
    keys::{VaultId, VaultKeys},
    limits::{MAX_LOGINS, MAX_TITLE_CHARS},
    random::array,
    record::{self, Catalogue, LoginFields, PastPassword, RecordId},
};

/// One login as a list shows it. It never holds the password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// 32 lowercase hex digits.
    pub id: String,
    pub title: String,
    pub origin: String,
    pub username: String,
    /// The login has more than one current version.
    pub conflict: bool,
    /// Changes whenever the login's current versions change. A conflict
    /// resolution must name the stamp the user saw.
    pub stamp: String,
}

/// One current version of a conflicted login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    /// 64 lowercase hex digits: the event ID.
    pub version: String,
    /// `None` when this version deletes the login.
    pub catalogue: Option<Catalogue>,
}

/// The synced passphrase wrap (see `keyring`).
pub const SETTING_PASSPHRASE: RecordId = setting_id(1);
/// The vault's name and creation time.
pub const SETTING_INFO: RecordId = setting_id(2);
/// Whether Chrome may add logins and form memory: one byte, 0 for no.
/// Absent means yes.
pub const SETTING_CHROME_WRITES: RecordId = setting_id(3);
/// The owner's name and email ([`Identity`]): compact JSON.
pub const SETTING_IDENTITY: RecordId = setting_id(4);

const fn setting_id(n: u8) -> RecordId {
    let mut id = [0u8; 16];
    id[15] = n;
    id
}

/// The current value of a vault setting.
#[derive(Debug, Clone)]
pub struct SettingValue {
    /// The event that holds it.
    pub event: EventId,
    pub changed_at_ms: u64,
    pub payload: Zeroizing<Vec<u8>>,
    /// Change times of competing valid values that lost to this one.
    pub superseded: Vec<u64>,
    /// Current values that did not decrypt or that the caller rejected.
    pub invalid: usize,
}

#[derive(Debug, Clone)]
pub struct Replica {
    keys: Arc<VaultKeys>,
    journal: Journal,
}

fn value_aad(kind: &str, vault: &VaultId, id: &RecordId) -> Vec<u8> {
    let mut out = crypto::label(kind);
    out.extend_from_slice(vault);
    out.extend_from_slice(id);
    out
}

fn aad_label(kind: Kind) -> &'static str {
    if kind == Kind::Form {
        "form"
    } else {
        "setting"
    }
}

pub fn parse_record_id(id: &str) -> Result<RecordId> {
    unhex::<16>(id)
        .filter(|_| id.bytes().all(|b| !b.is_ascii_uppercase()))
        .ok_or(Error::NotFound)
}

fn parse_version(id: &str) -> Result<EventId> {
    unhex::<32>(id)
        .filter(|_| id.bytes().all(|b| !b.is_ascii_uppercase()))
        .ok_or(Error::Conflict("This version is no longer current."))
}

impl Replica {
    /// An empty replica of the vault these keys belong to.
    pub fn new(keys: Arc<VaultKeys>) -> Self {
        Self {
            keys,
            journal: Journal::default(),
        }
    }

    /// Opens a store file. Fails if the keys are for another vault or the file was changed.
    pub fn open(keys: Arc<VaultKeys>, store: &[u8]) -> Result<Self> {
        let journal = journal::decode_store(&keys, store)?;
        Ok(Self { keys, journal })
    }

    /// The store file to write to disk.
    pub fn store_bytes(&self) -> Vec<u8> {
        journal::encode_store(&self.keys, &self.journal)
    }

    pub fn vault_id(&self) -> &VaultId {
        self.keys.vault_id()
    }
    pub fn keys(&self) -> &Arc<VaultKeys> {
        &self.keys
    }
    pub fn journal(&self) -> &Journal {
        &self.journal
    }
    /// SHA-256 of the event inventory. Equal digests mean equal replicas.
    pub fn digest(&self) -> [u8; 32] {
        self.journal.digest()
    }

    fn heads(&self, id: &RecordId) -> Result<&BTreeSet<EventId>> {
        self.journal.heads().get(id).ok_or(Error::NotFound)
    }

    fn event(&self, id: &EventId) -> &Event {
        self.journal
            .get(id)
            .expect("heads only name events in the journal")
    }

    fn stamp_of(heads: &BTreeSet<EventId>) -> String {
        let joined: Vec<u8> = heads.iter().flatten().copied().collect();
        hex(&sha256(&[&joined]))
    }

    /// The stamp of a login's current versions.
    pub fn stamp(&self, id: &str) -> Result<String> {
        Ok(Self::stamp_of(self.heads(&parse_record_id(id)?)?))
    }

    /// Every visible login, sorted by title and then ID. Deleted logins are
    /// hidden unless a deletion competes with another version.
    pub fn catalogue(&self) -> Result<Vec<Entry>> {
        let mut items = Vec::new();
        for (record, heads) in self.journal.heads() {
            let visible = heads
                .iter()
                .map(|head| self.event(head))
                .find(|event| !event.is_deletion());
            if visible.is_none() && heads.len() == 1 {
                continue;
            }
            let meta = match visible {
                // One damaged record must not hide every other login: it is
                // listed as damaged, so the user can delete it.
                Some(event) => record::open_catalogue(&self.keys, record, event.catalogue_box())
                    .unwrap_or_else(|_| Catalogue {
                        title: "Damaged login".into(),
                        origin: String::new(),
                        username: String::new(),
                    }),
                None => Catalogue {
                    title: "Deleted login".into(),
                    origin: String::new(),
                    username: String::new(),
                },
            };
            items.push(Entry {
                id: hex(record),
                title: meta.title,
                origin: meta.origin,
                username: meta.username,
                conflict: heads.len() > 1,
                stamp: Self::stamp_of(heads),
            });
        }
        items.sort_by(|a, b| {
            a.title
                .to_lowercase()
                .cmp(&b.title.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(items)
    }

    /// Logins whose title, origin or username contains the query, ignoring case.
    pub fn search(&self, query: &str) -> Result<Vec<Entry>> {
        let needle = query.trim().to_lowercase();
        let mut items = self.catalogue()?;
        if !needle.is_empty() {
            items.retain(|item| {
                [&item.title, &item.origin, &item.username]
                    .iter()
                    .any(|field| field.to_lowercase().contains(&needle))
            });
        }
        Ok(items)
    }

    /// A login's current versions, without passwords.
    pub fn variants(&self, id: &str) -> Result<Vec<Variant>> {
        let record = parse_record_id(id)?;
        self.heads(&record)?
            .iter()
            .map(|head| {
                let event = self.event(head);
                Ok(Variant {
                    version: hex(head),
                    catalogue: if event.is_deletion() {
                        None
                    } else {
                        Some(record::open_catalogue(
                            &self.keys,
                            &record,
                            event.catalogue_box(),
                        )?)
                    },
                })
            })
            .collect()
    }

    /// The live event `version` names, or the login's only current version.
    fn chosen(&self, record: &RecordId, version: Option<&str>) -> Result<&Event> {
        let heads = self.heads(record)?;
        let chosen = match version {
            Some(version) => {
                let version = parse_version(version)?;
                if !heads.contains(&version) {
                    return Err(Error::Conflict("This version is no longer current."));
                }
                version
            }
            None if heads.len() == 1 => *heads.first().expect("one head"),
            None => {
                return Err(Error::Conflict(
                    "Resolve or select a specific conflicting version.",
                ));
            }
        };
        let event = self.event(&chosen);
        if event.is_deletion() {
            return Err(if version.is_some() {
                Error::Conflict("This version deletes the login.")
            } else {
                Error::NotFound
            });
        }
        Ok(event)
    }

    /// Opens a password. Without `version` the login must have one current version.
    pub fn reveal(&self, id: &str, version: Option<&str>) -> Result<Zeroizing<String>> {
        let record = parse_record_id(id)?;
        record::open_password(
            &self.keys,
            &record,
            self.chosen(&record, version)?.password_box(),
        )
    }

    /// The passwords a login replaced, newest first (at most five). Opens the
    /// password box, like [`Self::reveal`].
    pub fn history(&self, id: &str, version: Option<&str>) -> Result<Vec<PastPassword>> {
        let record = parse_record_id(id)?;
        record::open_password_box(
            &self.keys,
            &record,
            self.chosen(&record, version)?.password_box(),
        )
        .map(|(_, history)| history)
    }

    fn single_live_head(&self, record: &RecordId, verb: &'static str) -> Result<BTreeSet<EventId>> {
        let heads = self.heads(record)?;
        if heads.len() != 1 {
            return Err(Error::Conflict(verb));
        }
        if self.event(heads.first().expect("one head")).is_deletion() {
            return Err(Error::NotFound);
        }
        Ok(heads.clone())
    }

    fn append(&mut self, event: Event) -> Result<()> {
        self.journal.merge([event]).map(|_| ())
    }

    /// Saves a new login (`id = None`) or a new version of one. Returns its ID.
    /// A new password moves the old one into the login's history, with an
    /// unknown time; apps use [`Self::save_at`].
    pub fn save(
        &mut self,
        rng: &mut dyn Random,
        fields: &LoginFields,
        id: Option<&str>,
    ) -> Result<String> {
        self.save_at(rng, fields, id, 0)
    }

    /// [`Self::save`], recording `now_ms` as when a replaced password was
    /// replaced.
    pub fn save_at(
        &mut self,
        rng: &mut dyn Random,
        fields: &LoginFields,
        id: Option<&str>,
        now_ms: u64,
    ) -> Result<String> {
        self.save_with(rng, fields, id, true, now_ms, None)
    }

    /// Saves a new login with its history even past the login limit. Only
    /// rotation uses it, so that splitting conflicts into separate logins
    /// cannot block it. The event and storage limits still apply.
    pub fn save_uncapped(
        &mut self,
        rng: &mut dyn Random,
        fields: &LoginFields,
        history: Vec<PastPassword>,
    ) -> Result<String> {
        self.save_with(rng, fields, None, false, 0, Some(history))
    }

    fn save_with(
        &mut self,
        rng: &mut dyn Random,
        fields: &LoginFields,
        id: Option<&str>,
        capped: bool,
        now_ms: u64,
        history: Option<Vec<PastPassword>>,
    ) -> Result<String> {
        let (record, parents) = match id {
            Some(id) => {
                let record = parse_record_id(id)?;
                (
                    record,
                    self.single_live_head(
                        &record,
                        "Resolve the conflicting login before editing.",
                    )?,
                )
            }
            None => {
                if capped && self.catalogue_len() >= MAX_LOGINS {
                    return Err(Error::Limit("The vault has too many logins."));
                }
                let mut record: RecordId = array(rng)?;
                while self.journal.heads().contains_key(&record) {
                    record = array(rng)?;
                }
                (record, BTreeSet::new())
            }
        };
        let history = match (history, parents.first()) {
            (Some(history), _) => history,
            (None, None) => Vec::new(),
            // A version that does not open passes on no history; it must
            // not block the edit that replaces it.
            (None, Some(parent)) => {
                record::open_password_box(&self.keys, &record, self.event(parent).password_box())
                    .map(|(old, earlier)| {
                        let replaced = PastPassword {
                            password: old,
                            replaced_at_ms: now_ms,
                        };
                        record::next_history(&fields.password, [replaced], earlier)
                    })
                    .unwrap_or_default()
            }
        };
        let sealed = self.seal_fitting(rng, &record, fields, history)?;
        self.append(Event::new(
            &self.keys,
            Kind::Login,
            record,
            &parents,
            &sealed.catalogue,
            &sealed.password,
        )?)?;
        Ok(hex(&record))
    }

    /// Seals a login, dropping its oldest history until the box fits.
    fn seal_fitting(
        &self,
        rng: &mut dyn Random,
        record: &RecordId,
        fields: &LoginFields,
        mut history: Vec<PastPassword>,
    ) -> Result<record::SealedLogin> {
        loop {
            match record::seal_with_history(rng, &self.keys, record, fields, &history) {
                Err(Error::Limit(_)) if !history.is_empty() => {
                    history.pop();
                }
                sealed => return sealed,
            }
        }
    }

    fn catalogue_len(&self) -> usize {
        self.journal
            .heads()
            .values()
            .filter(|heads| {
                heads.len() > 1 || !self.event(heads.first().expect("non-empty")).is_deletion()
            })
            .count()
    }

    /// Deletes a login by appending a deletion of its current version.
    pub fn delete(&mut self, id: &str) -> Result<()> {
        let record = parse_record_id(id)?;
        let parents =
            self.single_live_head(&record, "Resolve the conflicting login before deleting.")?;
        self.append(Event::new(
            &self.keys,
            Kind::Login,
            record,
            &parents,
            &[],
            &[],
        )?)
    }

    /// Keeps one version of a conflicted login, which may be a deletion.
    /// `stamp` must be the stamp the user saw, so a version that arrived
    /// meanwhile is not dropped unseen. The chosen version is copied as it is.
    pub fn resolve(&mut self, id: &str, version: &str, stamp: &str) -> Result<()> {
        self.resolve_with(id, version, stamp, None)
    }

    /// [`Self::resolve`], keeping the passwords of the versions not chosen:
    /// they go into the kept version's history (replaced at `now_ms`), ahead
    /// of the histories of all the versions.
    pub fn resolve_at(
        &mut self,
        rng: &mut dyn Random,
        id: &str,
        version: &str,
        stamp: &str,
        now_ms: u64,
    ) -> Result<()> {
        self.resolve_with(id, version, stamp, Some((rng, now_ms)))
    }

    fn resolve_with(
        &mut self,
        id: &str,
        version: &str,
        stamp: &str,
        reseal: Option<(&mut dyn Random, u64)>,
    ) -> Result<()> {
        let record = parse_record_id(id)?;
        let stale = Error::Conflict("These versions changed. Review the conflict again.");
        let heads = self.heads(&record)?.clone();
        let version = parse_version(version).map_err(|_| stale.clone())?;
        if heads.len() < 2 || !heads.contains(&version) || Self::stamp_of(&heads) != stamp {
            return Err(stale);
        }
        let chosen = self.event(&version);
        let (catalogue, mut password) = (
            chosen.catalogue_box().to_vec(),
            chosen.password_box().to_vec(),
        );
        if let Some((rng, now_ms)) = reseal
            && !chosen.is_deletion()
            && let Some(sealed) = self.merged_password_box(rng, &record, &heads, &version, now_ms)
        {
            password = sealed;
        }
        self.append(Event::new(
            &self.keys,
            Kind::Login,
            record,
            &heads,
            &catalogue,
            &password,
        )?)
    }

    /// The chosen version's password box again, with the other versions'
    /// passwords in its history. `None` when a box does not open: the chosen
    /// box is then copied as it is.
    fn merged_password_box(
        &self,
        rng: &mut dyn Random,
        record: &RecordId,
        heads: &BTreeSet<EventId>,
        version: &EventId,
        now_ms: u64,
    ) -> Option<Vec<u8>> {
        let chosen = self.event(version);
        let meta = record::open_catalogue(&self.keys, record, chosen.catalogue_box()).ok()?;
        let (current, own) =
            record::open_password_box(&self.keys, record, chosen.password_box()).ok()?;
        let mut others = Vec::new();
        let mut earlier = own;
        for head in heads.iter().filter(|head| *head != version) {
            let event = self.event(head);
            if event.is_deletion() {
                continue;
            }
            let (password, history) =
                record::open_password_box(&self.keys, record, event.password_box()).ok()?;
            others.push(PastPassword {
                password,
                replaced_at_ms: now_ms,
            });
            earlier.extend(history);
        }
        earlier.sort_by_key(|past| std::cmp::Reverse(past.replaced_at_ms));
        let fields = LoginFields {
            title: meta.title,
            origin: meta.origin,
            username: meta.username,
            password: current,
        };
        let history = record::next_history(&fields.password, others, earlier);
        self.seal_fitting(rng, record, &fields, history)
            .ok()
            .map(|sealed| sealed.password)
    }

    /// Opens a setting or form value: its change time and payload.
    fn open_value(
        &self,
        kind: Kind,
        id: &RecordId,
        event: &Event,
    ) -> Option<(u64, Zeroizing<Vec<u8>>)> {
        let plain = crypto::open(
            &self.keys.setting,
            &value_aad(aad_label(kind), self.keys.vault_id(), id),
            event.catalogue_box(),
        )?;
        if plain.len() < 8 {
            return None;
        }
        let changed = u64::from_be_bytes(plain[..8].try_into().expect("8 bytes"));
        Some((changed, Zeroizing::new(plain[8..].to_vec())))
    }

    fn value_heads(&self, kind: Kind, id: &RecordId) -> Vec<(EventId, u64, Zeroizing<Vec<u8>>)> {
        let map = if kind == Kind::Form {
            self.journal.forms()
        } else {
            self.journal.settings()
        };
        let Some(heads) = map.get(id) else {
            return Vec::new();
        };
        heads
            .iter()
            .filter_map(|head| {
                self.open_value(kind, id, self.event(head))
                    .map(|(changed, payload)| (*head, changed, payload))
            })
            .collect()
    }

    /// Every current value of a setting that decrypts: event, change time, payload.
    /// Values that do not decrypt are left out; they never fail the call.
    pub fn setting_heads(&self, id: &RecordId) -> Vec<(EventId, u64, Zeroizing<Vec<u8>>)> {
        self.value_heads(Kind::Setting, id)
    }

    /// The current value of a setting among those `valid` accepts. When
    /// changes were concurrent, the one with the latest change time wins, and
    /// then the greatest event ID. Values that do not decrypt or that `valid`
    /// rejects are skipped and counted in `invalid`.
    pub fn setting_where(
        &self,
        id: &RecordId,
        valid: impl Fn(u64, &[u8]) -> bool,
    ) -> Option<SettingValue> {
        let total = self.journal.settings().get(id).map_or(0, BTreeSet::len);
        let mut values: Vec<_> = self
            .setting_heads(id)
            .into_iter()
            .filter(|(_, changed, payload)| valid(*changed, payload))
            .collect();
        let invalid = total - values.len();
        values.sort_by_key(|(event, changed, _)| (*changed, *event));
        let (event, changed_at_ms, payload) = values.pop()?;
        Some(SettingValue {
            event,
            changed_at_ms,
            payload,
            superseded: values.iter().map(|value| value.1).collect(),
            invalid,
        })
    }

    /// The current value of a setting, skipping values that do not decrypt.
    pub fn setting(&self, id: &RecordId) -> Option<SettingValue> {
        self.setting_where(id, |_, _| true)
    }

    /// Records a new value of a setting that replaces every current one.
    pub fn put_setting(
        &mut self,
        rng: &mut dyn Random,
        id: &RecordId,
        changed_at_ms: u64,
        payload: &[u8],
    ) -> Result<()> {
        self.put_value(rng, Kind::Setting, id, changed_at_ms, payload)
    }

    fn put_value(
        &mut self,
        rng: &mut dyn Random,
        kind: Kind,
        id: &RecordId,
        changed_at_ms: u64,
        payload: &[u8],
    ) -> Result<()> {
        let mut plain = Zeroizing::new(changed_at_ms.to_be_bytes().to_vec());
        plain.extend_from_slice(payload);
        let sealed = crypto::seal(
            rng,
            &self.keys.setting,
            &value_aad(aad_label(kind), self.keys.vault_id(), id),
            &plain,
        )?;
        if sealed.len() > crate::limits::MAX_BOX {
            return Err(Error::Limit("This setting is too large."));
        }
        let map = if kind == Kind::Form {
            self.journal.forms()
        } else {
            self.journal.settings()
        };
        let parents = map.get(id).cloned().unwrap_or_default();
        self.append(Event::new(&self.keys, kind, *id, &parents, &sealed, &[])?)
    }

    /// Whether Chrome may add logins and form memory (on unless turned off).
    pub fn chrome_writes_allowed(&self) -> bool {
        self.setting_where(&SETTING_CHROME_WRITES, |_, payload| payload.len() == 1)
            .is_none_or(|value| value.payload[0] != 0)
    }

    pub fn set_chrome_writes_allowed(
        &mut self,
        rng: &mut dyn Random,
        allowed: bool,
        changed_at_ms: u64,
    ) -> Result<()> {
        self.put_setting(
            rng,
            &SETTING_CHROME_WRITES,
            changed_at_ms,
            &[u8::from(allowed)],
        )
    }

    /// The owner's identity: the winning value that decodes, or an empty one.
    pub fn identity(&self) -> Identity {
        self.setting_where(&SETTING_IDENTITY, |_, payload| {
            Identity::decode(payload).is_ok()
        })
        .and_then(|value| Identity::decode(&value.payload).ok())
        .unwrap_or_default()
    }

    /// Records the owner's identity. Returns false, and writes nothing, when
    /// it equals the current one. Keys a newer app wrote are kept.
    pub fn set_identity(
        &mut self,
        rng: &mut dyn Random,
        identity: Identity,
        changed_at_ms: u64,
    ) -> Result<bool> {
        let current = self.identity();
        let next = current.updated(identity);
        if next == current {
            return Ok(false);
        }
        self.put_setting(rng, &SETTING_IDENTITY, changed_at_ms, &next.encode())?;
        Ok(true)
    }

    /// A login's form memory: the payload of its latest value that decrypts.
    /// Concurrent values resolve like settings: latest change time, then
    /// greatest event ID.
    pub fn form(&self, id: &str) -> Option<Zeroizing<Vec<u8>>> {
        let record = parse_record_id(id).ok()?;
        self.value_heads(Kind::Form, &record)
            .into_iter()
            .max_by_key(|(event, changed, _)| (*changed, *event))
            .map(|(_, _, payload)| payload)
    }

    /// Records a login's form memory, replacing every current value. The
    /// login must exist and must not be deleted.
    pub fn put_form(
        &mut self,
        rng: &mut dyn Random,
        id: &str,
        changed_at_ms: u64,
        payload: &[u8],
    ) -> Result<()> {
        let record = parse_record_id(id)?;
        let heads = self.heads(&record)?;
        if heads.iter().all(|head| self.event(head).is_deletion()) {
            return Err(Error::NotFound);
        }
        self.put_value(rng, Kind::Form, &record, changed_at_ms, payload)
    }

    /// Adds events from a peer. Returns how many were new.
    pub fn merge(&mut self, events: Vec<Event>) -> Result<usize> {
        self.journal.merge(events)
    }

    /// Every current, non-deleted version of every login, for recovery.
    /// Each side of a conflict becomes its own login, with "(version N)" added
    /// to its title. A version that does not open is skipped, so one damaged
    /// record cannot block a rotation.
    pub fn current_logins(&self) -> Result<Vec<LoginFields>> {
        Ok(self
            .current_logins_by_id()?
            .into_iter()
            .map(|(_, login, _)| login)
            .collect())
    }

    /// [`Self::current_logins`], each with the ID of the login it came from
    /// and its history.
    pub fn current_logins_by_id(&self) -> Result<Vec<(String, LoginFields, Vec<PastPassword>)>> {
        let mut out = Vec::new();
        for (record, heads) in self.journal.heads() {
            let live: Vec<&Event> = heads
                .iter()
                .map(|head| self.event(head))
                .filter(|event| !event.is_deletion())
                .collect();
            for (index, event) in live.iter().enumerate() {
                let (Ok(meta), Ok((password, history))) = (
                    record::open_catalogue(&self.keys, record, event.catalogue_box()),
                    record::open_password_box(&self.keys, record, event.password_box()),
                ) else {
                    continue;
                };
                let suffix = if live.len() > 1 {
                    format!(" (version {})", index + 1)
                } else {
                    String::new()
                };
                let keep = MAX_TITLE_CHARS - suffix.chars().count();
                let title: String = meta
                    .title
                    .chars()
                    .take(keep)
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
                    + &suffix;
                out.push((
                    hex(record),
                    LoginFields {
                        title,
                        origin: meta.origin,
                        username: meta.username,
                        password,
                    },
                    history,
                ));
            }
        }
        Ok(out)
    }
}
