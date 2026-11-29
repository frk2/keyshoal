//! The sync protocol as a state machine: packets in, packets out.
//!
//! One exchange is three packets on one connection, and leaves both replicas
//! holding the union of their events:
//!
//! 1. `hello` (initiator → responder): a fresh random and the initiator's inventory.
//! 2. `offer` (responder → initiator): a fresh random, the digest of the union,
//!    the IDs the responder lacks, and the events the initiator lacks.
//! 3. `fill` (initiator → responder): the events the responder asked for.
//!
//! Each packet is sealed with the vault's sync key and bound to the packets
//! before it, so a packet cannot be replayed into another exchange. Only a
//! holder of the vault keys can read or make a packet. Events also carry
//! their own authentication, so a replayed packet can only add real events.

use std::collections::{BTreeSet, VecDeque};

use crate::{
    Error, Random, Result,
    crypto::{self, NONCE, Reader, label, sha256},
    journal::{self, Event, EventId, decode_events, encode_events, inventory_digest},
    keys::VaultKeys,
    limits::{MAX_EVENTS, MAX_JOURNAL},
    random::array,
    replica::Replica,
};

const SEAL: usize = NONCE + crypto::AEAD_TAG;
/// Smallest valid packet: nonce, tag and at least one byte.
pub const MIN_PACKET: usize = SEAL + 1;
/// Largest `hello`: type, random, and a full inventory.
pub const MAX_HELLO: usize = SEAL + 1 + 16 + 4 + 32 * MAX_EVENTS;
/// Largest `offer`: type, random, digest, a full want list and a full event list.
pub const MAX_OFFER: usize = SEAL + 1 + 16 + 32 + 4 + 32 * MAX_EVENTS + MAX_JOURNAL;
/// Largest `fill`.
pub const MAX_FILL: usize = SEAL + 1 + MAX_JOURNAL;

const HELLO: u8 = 1;
const OFFER: u8 = 2;
const FILL: u8 = 3;

/// What one exchange did on this side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    /// New events merged into this replica.
    pub added: usize,
    /// This replica now holds exactly the union the responder computed, so
    /// both sides match unless either changed during the exchange.
    pub matched: bool,
}

#[derive(Debug)]
enum State {
    /// Initiator: `hello` queued or sent, waiting for `offer`.
    AwaitOffer {
        transcript: [u8; 32],
        sent: BTreeSet<EventId>,
    },
    /// Responder: waiting for `hello`.
    AwaitHello,
    /// Responder: `offer` queued or sent, waiting for `fill`.
    AwaitFill {
        transcript: [u8; 32],
        want: Vec<EventId>,
        union: [u8; 32],
    },
    Done(Outcome),
    Failed,
}

/// One side of one exchange. Feed it the peer's packets with [`Session::receive`]
/// and send what [`Session::poll_transmit`] returns, in order.
#[derive(Debug)]
pub struct Session {
    vault_id: [u8; 16],
    state: State,
    outbox: VecDeque<Vec<u8>>,
}

fn aad(kind: &str, keys: &VaultKeys, transcript: &[u8]) -> Vec<u8> {
    let mut out = label(kind);
    out.extend_from_slice(keys.vault_id());
    out.extend_from_slice(transcript);
    out
}

fn seal(
    rng: &mut dyn Random,
    keys: &VaultKeys,
    kind: &str,
    transcript: &[u8],
    plain: &[u8],
) -> Result<Vec<u8>> {
    crypto::seal(rng, &keys.sync, &aad(kind, keys, transcript), plain)
}

fn open(
    keys: &VaultKeys,
    kind: &str,
    transcript: &[u8],
    packet: &[u8],
    max: usize,
) -> Result<zeroize::Zeroizing<Vec<u8>>> {
    if packet.len() < MIN_PACKET || packet.len() > max {
        return Err(Error::Protocol("Invalid sync packet size."));
    }
    crypto::open(&keys.sync, &aad(kind, keys, transcript), packet)
        .ok_or(Error::Protocol("Unauthenticated sync packet."))
}

fn next_transcript(previous: &[u8], packet: &[u8]) -> [u8; 32] {
    sha256(&[&label("sync/transcript"), previous, packet])
}

fn read_ids(reader: &mut Reader<'_>) -> Result<Vec<EventId>> {
    let err = || Error::Protocol("Invalid inventory.");
    let count = reader.u32(err())? as usize;
    if count > MAX_EVENTS {
        return Err(err());
    }
    let mut ids: Vec<EventId> = Vec::with_capacity(count);
    for _ in 0..count {
        let id: EventId = reader.array(err())?;
        if ids.last().is_some_and(|last| *last >= id) {
            return Err(err());
        }
        ids.push(id);
    }
    Ok(ids)
}

fn write_ids<'a>(out: &mut Vec<u8>, ids: impl ExactSizeIterator<Item = &'a EventId>) {
    out.extend_from_slice(&journal::inventory_bytes(ids));
}

impl Session {
    /// Starts an exchange as the initiator. The `hello` packet is queued.
    pub fn initiate(replica: &Replica, rng: &mut dyn Random) -> Result<Self> {
        let keys = replica.keys();
        let mut plain = vec![HELLO];
        plain.extend_from_slice(&array::<16>(rng)?);
        write_ids(&mut plain, replica.journal().ids());
        let packet = seal(rng, keys, "sync/hello", &[], &plain)?;
        let transcript = next_transcript(&[], &packet);
        Ok(Self {
            vault_id: *keys.vault_id(),
            state: State::AwaitOffer {
                transcript,
                sent: replica.journal().ids().copied().collect(),
            },
            outbox: VecDeque::from([packet]),
        })
    }

    /// Waits for an initiator's `hello`.
    pub fn respond(replica: &Replica) -> Self {
        Self {
            vault_id: *replica.vault_id(),
            state: State::AwaitHello,
            outbox: VecDeque::new(),
        }
    }

    /// The next packet to send, if any.
    pub fn poll_transmit(&mut self) -> Option<Vec<u8>> {
        self.outbox.pop_front()
    }

    /// The largest packet this side accepts next, for a transport's frame limit.
    pub fn max_incoming(&self) -> usize {
        match self.state {
            State::AwaitHello => MAX_HELLO,
            State::AwaitOffer { .. } => MAX_OFFER,
            State::AwaitFill { .. } => MAX_FILL,
            State::Done(_) | State::Failed => 0,
        }
    }

    /// True when this side expects no more packets.
    pub fn is_finished(&self) -> bool {
        matches!(self.state, State::Done(_) | State::Failed)
    }

    pub fn outcome(&self) -> Option<Outcome> {
        match self.state {
            State::Done(outcome) => Some(outcome),
            _ => None,
        }
    }

    /// Takes the peer's next packet and merges any events into `replica`.
    /// Any error ends the session; the replica is left as it was.
    pub fn receive(
        &mut self,
        replica: &mut Replica,
        packet: &[u8],
        rng: &mut dyn Random,
    ) -> Result<Option<Outcome>> {
        if !crypto::ct_eq(replica.vault_id(), &self.vault_id) {
            self.state = State::Failed;
            return Err(Error::Protocol(
                "This sync session belongs to another vault.",
            ));
        }
        let state = core::mem::replace(&mut self.state, State::Failed);
        let next = match state {
            State::AwaitHello => self.on_hello(replica, packet, rng)?,
            State::AwaitOffer { transcript, sent } => {
                self.on_offer(replica, packet, transcript, &sent, rng)?
            }
            State::AwaitFill {
                transcript,
                want,
                union,
            } => Self::on_fill(replica, packet, transcript, &want, union)?,
            State::Done(_) | State::Failed => {
                return Err(Error::Protocol("This sync session has ended."));
            }
        };
        self.state = next;
        Ok(self.outcome())
    }

    fn on_hello(
        &mut self,
        replica: &Replica,
        packet: &[u8],
        rng: &mut dyn Random,
    ) -> Result<State> {
        let keys = replica.keys();
        let plain = open(keys, "sync/hello", &[], packet, MAX_HELLO)?;
        let transcript = next_transcript(&[], packet);
        let mut reader = Reader::new(&plain);
        let err = || Error::Protocol("Invalid hello.");
        if reader.u8(err())? != HELLO {
            return Err(err());
        }
        reader.take(16, err())?;
        let theirs = read_ids(&mut reader)?;
        if !reader.is_empty() {
            return Err(err());
        }
        let theirs_set: BTreeSet<EventId> = theirs.iter().copied().collect();
        let journal = replica.journal();
        let want: Vec<EventId> = theirs
            .iter()
            .filter(|id| !journal.contains(id))
            .copied()
            .collect();
        let give: Vec<&Event> = journal
            .events()
            .filter(|event| !theirs_set.contains(event.id()))
            .collect();
        let union: BTreeSet<EventId> = journal
            .ids()
            .copied()
            .chain(theirs.iter().copied())
            .collect();
        if union.len() > MAX_EVENTS {
            return Err(Error::Limit("The replica reached its change limit."));
        }
        let union = inventory_digest(union.iter());
        let mut plain = vec![OFFER];
        plain.extend_from_slice(&array::<16>(rng)?);
        plain.extend_from_slice(&union);
        write_ids(&mut plain, want.iter());
        encode_events(give.into_iter(), &mut plain);
        if plain.len() > MAX_OFFER - SEAL {
            return Err(Error::Limit("The replica reached its storage limit."));
        }
        let reply = seal(rng, keys, "sync/offer", &transcript, &plain)?;
        let transcript = next_transcript(&transcript, &reply);
        self.outbox.push_back(reply);
        Ok(State::AwaitFill {
            transcript,
            want,
            union,
        })
    }

    fn on_offer(
        &mut self,
        replica: &mut Replica,
        packet: &[u8],
        transcript: [u8; 32],
        sent: &BTreeSet<EventId>,
        rng: &mut dyn Random,
    ) -> Result<State> {
        let plain = open(replica.keys(), "sync/offer", &transcript, packet, MAX_OFFER)?;
        let transcript = next_transcript(&transcript, packet);
        let mut reader = Reader::new(&plain);
        let err = || Error::Protocol("Invalid offer.");
        if reader.u8(err())? != OFFER {
            return Err(err());
        }
        reader.take(16, err())?;
        let union: [u8; 32] = reader.array(err())?;
        let want = read_ids(&mut reader)?;
        if want.iter().any(|id| !sent.contains(id)) {
            return Err(err());
        }
        let incoming = decode_events(replica.keys(), reader.rest())?;
        let mut fill = vec![FILL];
        let wanted: Vec<&Event> = want
            .iter()
            .map(|id| replica.journal().get(id).ok_or_else(err))
            .collect::<Result<_>>()?;
        encode_events(wanted.into_iter(), &mut fill);
        let reply = seal(rng, replica.keys(), "sync/fill", &transcript, &fill)?;
        // Merging is all-or-nothing, so a bad offer leaves the replica as it was.
        let added = replica.merge(incoming)?;
        self.outbox.push_back(reply);
        Ok(State::Done(Outcome {
            added,
            matched: crypto::ct_eq(&replica.digest(), &union),
        }))
    }

    fn on_fill(
        replica: &mut Replica,
        packet: &[u8],
        transcript: [u8; 32],
        want: &[EventId],
        union: [u8; 32],
    ) -> Result<State> {
        let plain = open(replica.keys(), "sync/fill", &transcript, packet, MAX_FILL)?;
        let err = || Error::Protocol("Invalid fill.");
        if plain.first() != Some(&FILL) || plain.len() < 5 {
            return Err(err());
        }
        let events = decode_events(replica.keys(), &plain[1..])?;
        if events.len() != want.len() || events.iter().zip(want).any(|(event, id)| event.id() != id)
        {
            return Err(err());
        }
        let added = replica.merge(events)?;
        Ok(State::Done(Outcome {
            added,
            matched: crypto::ct_eq(&replica.digest(), &union),
        }))
    }
}
