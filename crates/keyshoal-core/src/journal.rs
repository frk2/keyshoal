//! The replica journal: an append-only, content-addressed set of events.
//!
//! An event is one version of a login, or its deletion, naming the versions it
//! replaces as parents. Merging two journals is set union, so any two replicas
//! that hold the same events show the same logins. A login's current versions
//! (its heads) are its events that no other event names as a parent; more than
//! one head is a conflict.
//!
//! Vault settings (the synced passphrase wrap and the vault's name) are a
//! second kind of event in the same journal, and each login's form memory
//! (how Chrome fills and submits its sign-in form) a third, so they all sync
//! the same way.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::{
    Error, Result,
    crypto::{self, MAC, MIN_SEALED, Reader, ct_eq, hmac_sha256, label, sha256},
    keys::{VaultId, VaultKeys},
    limits::{MAX_BOX, MAX_EVENTS, MAX_JOURNAL, MAX_PARENTS},
    record::RecordId,
};

pub type EventId = [u8; 32];

/// Fixed part of an event before the parents: kind, record, counts.
const EVENT_FIXED: usize = 1 + 16 + 2 + 4 + 4;

/// What an event changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// A version of a login (two sealed boxes), or its deletion (no boxes).
    Login = 1,
    /// A new value of a vault setting (one sealed box). The record ID names the setting.
    Setting = 2,
    /// A new value of a login's form memory (one sealed box). The record ID
    /// is the login's.
    Form = 3,
}
pub const MIN_EVENT: usize = EVENT_FIXED + 32 + MAC;
pub const MAX_EVENT: usize = EVENT_FIXED + 32 * MAX_PARENTS + 2 * MAX_BOX + MAC;
pub const STORE_MAGIC: &[u8; 8] = b"KSREPL03";
/// Magic, vault ID, event count, MAC.
pub const MIN_STORE: usize = 8 + 16 + 4 + MAC;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    bytes: Vec<u8>,
    id: EventId,
    kind: Kind,
    record: RecordId,
    parents: Vec<EventId>,
    catalogue: (usize, usize),
    password: (usize, usize),
}

impl Event {
    /// Builds and authenticates a new event. Pass empty boxes for a deletion.
    pub fn new(
        keys: &VaultKeys,
        kind: Kind,
        record: RecordId,
        parents: &BTreeSet<EventId>,
        catalogue: &[u8],
        password: &[u8],
    ) -> Result<Self> {
        if parents.len() > MAX_PARENTS {
            return Err(Error::Limit("Too many competing versions for this login."));
        }
        let mut body = Vec::with_capacity(
            EVENT_FIXED + 32 * parents.len() + catalogue.len() + password.len() + MAC,
        );
        body.push(kind as u8);
        body.extend_from_slice(&record);
        body.extend_from_slice(&(parents.len() as u16).to_be_bytes());
        body.extend_from_slice(&(catalogue.len() as u32).to_be_bytes());
        body.extend_from_slice(&(password.len() as u32).to_be_bytes());
        for parent in parents {
            body.extend_from_slice(parent);
        }
        body.extend_from_slice(catalogue);
        body.extend_from_slice(password);
        let tag = event_tag(keys, &body);
        body.extend_from_slice(&tag);
        Self::decode(keys, body)
    }

    /// Parses and authenticates an event.
    pub fn decode(keys: &VaultKeys, bytes: Vec<u8>) -> Result<Self> {
        let err = || Error::Damaged("Invalid change block.");
        if bytes.len() < MIN_EVENT || bytes.len() > MAX_EVENT {
            return Err(err());
        }
        let (body, tag) = bytes.split_at(bytes.len() - MAC);
        if !ct_eq(&event_tag(keys, body), tag) {
            return Err(Error::Damaged("Unauthenticated change block."));
        }
        let mut reader = Reader::new(body);
        let kind = match reader.u8(err())? {
            1 => Kind::Login,
            2 => Kind::Setting,
            3 => Kind::Form,
            _ => return Err(Error::Damaged("Unknown change kind.")),
        };
        let record: RecordId = reader.array(err())?;
        let count = reader.u16(err())? as usize;
        let cat_len = reader.u32(err())? as usize;
        let pass_len = reader.u32(err())? as usize;
        if count > MAX_PARENTS || cat_len > MAX_BOX || pass_len > MAX_BOX {
            return Err(err());
        }
        let mut parents: Vec<EventId> = Vec::with_capacity(count);
        for _ in 0..count {
            let parent: EventId = reader.array(err())?;
            if parents.last().is_some_and(|last| *last >= parent) {
                return Err(Error::Damaged("Invalid change ancestry."));
            }
            parents.push(parent);
        }
        let start = EVENT_FIXED + 32 * count;
        reader.take(cat_len, err())?;
        reader.take(pass_len, err())?;
        if !reader.is_empty() {
            return Err(err());
        }
        match kind {
            Kind::Login => {
                let deletion = cat_len == 0 && pass_len == 0;
                if deletion && parents.is_empty() {
                    return Err(Error::Damaged("A deletion needs a previous version."));
                }
                if !deletion && (cat_len < MIN_SEALED || pass_len < MIN_SEALED) {
                    return Err(err());
                }
            }
            Kind::Setting | Kind::Form => {
                if cat_len < MIN_SEALED || pass_len != 0 {
                    return Err(err());
                }
            }
        }
        let id = sha256(&[&bytes]);
        Ok(Self {
            id,
            kind,
            record,
            parents,
            catalogue: (start, start + cat_len),
            password: (start + cat_len, start + cat_len + pass_len),
            bytes,
        })
    }

    pub fn id(&self) -> &EventId {
        &self.id
    }
    pub fn kind(&self) -> Kind {
        self.kind
    }
    pub fn record(&self) -> &RecordId {
        &self.record
    }
    pub fn parents(&self) -> &[EventId] {
        &self.parents
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn is_deletion(&self) -> bool {
        self.catalogue.0 == self.catalogue.1
    }
    /// The catalogue box of a login version, or the sealed value of a setting.
    pub fn catalogue_box(&self) -> &[u8] {
        &self.bytes[self.catalogue.0..self.catalogue.1]
    }
    pub fn password_box(&self) -> &[u8] {
        &self.bytes[self.password.0..self.password.1]
    }
}

fn event_tag(keys: &VaultKeys, body: &[u8]) -> [u8; MAC] {
    hmac_sha256(keys.event.as_ref(), &[&label("event"), body])
}

/// `u32 count ‖ (u32 length ‖ event)*`, sorted by event ID with no repeats.
pub fn encode_events<'a>(events: impl ExactSizeIterator<Item = &'a Event>, out: &mut Vec<u8>) {
    out.extend_from_slice(&(events.len() as u32).to_be_bytes());
    for event in events {
        out.extend_from_slice(&(event.bytes.len() as u32).to_be_bytes());
        out.extend_from_slice(&event.bytes);
    }
}

pub fn decode_events(keys: &VaultKeys, bytes: &[u8]) -> Result<Vec<Event>> {
    let err = || Error::Damaged("Invalid change list.");
    if bytes.len() > MAX_JOURNAL {
        return Err(err());
    }
    let mut reader = Reader::new(bytes);
    let count = reader.u32(err())? as usize;
    if count > MAX_EVENTS {
        return Err(Error::Damaged("Invalid change count."));
    }
    let mut events: Vec<Event> = Vec::with_capacity(count);
    for _ in 0..count {
        let len = reader.u32(err())? as usize;
        if !(MIN_EVENT..=MAX_EVENT).contains(&len) {
            return Err(Error::Damaged("Invalid change size."));
        }
        let event = Event::decode(keys, reader.take(len, err())?.to_vec())?;
        if events.last().is_some_and(|last| last.id >= event.id) {
            return Err(Error::Damaged("Noncanonical change list."));
        }
        events.push(event);
    }
    if !reader.is_empty() {
        return Err(Error::Damaged("Unexpected change data."));
    }
    Ok(events)
}

/// `u32 count ‖ event IDs` in ascending order: what a replica holds.
pub fn inventory_bytes<'a>(ids: impl ExactSizeIterator<Item = &'a EventId>) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + 32 * ids.len());
    out.extend_from_slice(&(ids.len() as u32).to_be_bytes());
    for id in ids {
        out.extend_from_slice(id);
    }
    out
}

/// SHA-256 of the inventory. Two replicas with equal digests hold the same events.
pub fn inventory_digest<'a>(ids: impl ExactSizeIterator<Item = &'a EventId>) -> [u8; 32] {
    sha256(&[&inventory_bytes(ids)])
}

#[derive(Debug, Clone, Default)]
pub struct Journal {
    events: BTreeMap<EventId, Arc<Event>>,
    heads: Heads,
    settings: Heads,
    forms: Heads,
    encoded: usize,
}

type Heads = BTreeMap<RecordId, BTreeSet<EventId>>;

impl Journal {
    pub fn events(&self) -> impl ExactSizeIterator<Item = &Event> {
        self.events.values().map(|event| event.as_ref())
    }
    pub fn ids(&self) -> impl ExactSizeIterator<Item = &EventId> {
        self.events.keys()
    }
    pub fn get(&self, id: &EventId) -> Option<&Event> {
        self.events.get(id).map(|event| event.as_ref())
    }
    pub fn contains(&self, id: &EventId) -> bool {
        self.events.contains_key(id)
    }
    pub fn len(&self) -> usize {
        self.events.len()
    }
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
    /// Current versions of each login, by record ID.
    pub fn heads(&self) -> &BTreeMap<RecordId, BTreeSet<EventId>> {
        &self.heads
    }
    /// Current values of each vault setting, by setting ID.
    pub fn settings(&self) -> &BTreeMap<RecordId, BTreeSet<EventId>> {
        &self.settings
    }
    /// Current values of each login's form memory, by login record ID.
    pub fn forms(&self) -> &BTreeMap<RecordId, BTreeSet<EventId>> {
        &self.forms
    }
    pub fn digest(&self) -> [u8; 32] {
        inventory_digest(self.ids())
    }

    /// Adds events that are not here yet. Either all are added or, if the
    /// result would break a rule, none are. Returns how many were new.
    pub fn merge(&mut self, incoming: impl IntoIterator<Item = Event>) -> Result<usize> {
        let mut events = self.events.clone();
        let mut encoded = self.encoded;
        let mut added = 0;
        for event in incoming {
            if let std::collections::btree_map::Entry::Vacant(slot) = events.entry(event.id) {
                encoded += 4 + event.bytes.len();
                slot.insert(Arc::new(event));
                added += 1;
            }
        }
        if added == 0 {
            return Ok(0);
        }
        if events.len() > MAX_EVENTS {
            return Err(Error::Limit("The replica reached its change limit."));
        }
        if MIN_STORE + encoded > MAX_JOURNAL {
            return Err(Error::Limit("The replica reached its storage limit."));
        }
        let [heads, settings, forms] = heads_of(&events)?;
        self.events = events;
        self.heads = heads;
        self.settings = settings;
        self.forms = forms;
        self.encoded = encoded;
        Ok(added)
    }
}

/// The current events of each record, for logins, settings and forms.
fn heads_of(events: &BTreeMap<EventId, Arc<Event>>) -> Result<[Heads; 3]> {
    let slot = |kind: Kind| match kind {
        Kind::Login => 0,
        Kind::Setting => 1,
        Kind::Form => 2,
    };
    let mut all = [Heads::new(), Heads::new(), Heads::new()];
    for (id, event) in events {
        all[slot(event.kind)]
            .entry(event.record)
            .or_default()
            .insert(*id);
    }
    for event in events.values() {
        for parent in &event.parents {
            match events.get(parent) {
                Some(found) if found.record == event.record && found.kind == event.kind => {
                    all[slot(event.kind)]
                        .get_mut(&event.record)
                        .expect("record has an entry")
                        .remove(parent);
                }
                _ => return Err(Error::Damaged("Missing or unrelated change parent.")),
            }
        }
    }
    if all
        .iter()
        .flat_map(BTreeMap::values)
        .any(|set| set.is_empty() || set.len() > MAX_PARENTS)
    {
        return Err(Error::Damaged("Invalid or excessive change branches."));
    }
    Ok(all)
}

/// `KSREPL03 ‖ vault ID ‖ event list ‖ HMAC-SHA-256(store key, keyshoal/v3/store ‖ everything before)`.
pub fn encode_store(keys: &VaultKeys, journal: &Journal) -> Vec<u8> {
    let mut out = Vec::with_capacity(MIN_STORE + journal.encoded);
    out.extend_from_slice(STORE_MAGIC);
    out.extend_from_slice(keys.vault_id());
    encode_events(journal.events(), &mut out);
    let mac = hmac_sha256(keys.store.as_ref(), &[&label("store"), &out]);
    out.extend_from_slice(&mac);
    out
}

/// The vault ID of a store file, read without any key.
pub fn store_vault_id(bytes: &[u8]) -> Result<VaultId> {
    if bytes.len() < MIN_STORE || bytes.len() > MAX_JOURNAL || &bytes[..8] != STORE_MAGIC {
        return Err(Error::Damaged("Unsupported or damaged Keyshoal vault."));
    }
    Ok(bytes[8..24].try_into().expect("16 bytes"))
}

pub fn decode_store(keys: &VaultKeys, bytes: &[u8]) -> Result<Journal> {
    let id = store_vault_id(bytes)?;
    let (body, mac) = bytes.split_at(bytes.len() - MAC);
    if !crypto::ct_eq(&id, keys.vault_id())
        || !ct_eq(
            &hmac_sha256(keys.store.as_ref(), &[&label("store"), body]),
            mac,
        )
    {
        return Err(Error::Damaged("Wrong vault key, or the vault is damaged."));
    }
    let mut journal = Journal::default();
    journal.merge(decode_events(keys, &body[24..])?)?;
    Ok(journal)
}
