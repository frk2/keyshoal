#![allow(dead_code)]

use std::sync::Arc;

use keyshoal_core::{
    Random, Replica, Result, RootKey,
    crypto::sha256,
    keys::VaultKeys,
    record::LoginFields,
    sync::{Outcome, Session},
};
use zeroize::Zeroizing;

/// Deterministic test randomness: SHA-256(seed ‖ counter) blocks. Never use outside tests.
pub struct TestRandom {
    seed: [u8; 32],
    counter: u64,
}

impl TestRandom {
    pub fn new(seed: u64) -> Self {
        Self {
            seed: sha256(&[b"keyshoal test random", &seed.to_be_bytes()]),
            counter: 0,
        }
    }
}

impl Random for TestRandom {
    fn fill(&mut self, out: &mut [u8]) -> Result<()> {
        for chunk in out.chunks_mut(32) {
            let block = sha256(&[&self.seed, &self.counter.to_be_bytes()]);
            self.counter += 1;
            chunk.copy_from_slice(&block[..chunk.len()]);
        }
        Ok(())
    }
}

pub fn keys(seed: u8) -> Arc<VaultKeys> {
    Arc::new(VaultKeys::derive(
        &RootKey::from_bytes([seed; 32]),
        [seed ^ 0x5a; 16],
    ))
}

pub fn fields(title: &str, password: &str) -> LoginFields {
    LoginFields {
        title: title.into(),
        origin: "https://fixture.example.test".into(),
        username: "fixture".into(),
        password: Zeroizing::new(password.into()),
    }
}

pub struct Exchange {
    pub initiator: Outcome,
    pub responder: Outcome,
    /// Sizes of hello, offer and fill.
    pub sizes: [usize; 3],
}

/// One full exchange with `a` initiating and `b` responding.
pub fn exchange(a: &mut Replica, b: &mut Replica, rng: &mut dyn Random) -> Result<Exchange> {
    let mut client = Session::initiate(a, rng)?;
    let mut server = Session::respond(b);
    let hello = client.poll_transmit().expect("hello");
    assert!(server.receive(b, &hello, rng)?.is_none());
    let offer = server.poll_transmit().expect("offer");
    let initiator = client.receive(a, &offer, rng)?.expect("initiator done");
    let fill = client.poll_transmit().expect("fill");
    let responder = server.receive(b, &fill, rng)?.expect("responder done");
    assert!(client.is_finished() && server.is_finished());
    assert!(client.poll_transmit().is_none() && server.poll_transmit().is_none());
    Ok(Exchange {
        initiator,
        responder,
        sizes: [hello.len(), offer.len(), fill.len()],
    })
}

pub fn sync(a: &mut Replica, b: &mut Replica, rng: &mut dyn Random) {
    exchange(a, b, rng).expect("sync");
}
