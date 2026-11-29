//! Keyshoal's desktop LAN transport for Linux and Windows.
//!
//! - Length-prefixed TCP framing with the limits in `docs/spec.md` ("LAN transport").
//! - Local-address rules: only private, loopback and link-local peers.
//! - DNS-SD discovery of `_keyshoal-v3._tcp` with `mdns-sd`.
//!
//! It moves the packets of `keyshoal_core::sync` sessions and knows nothing
//! else about the vault: the app gives it a [`PeerHost`]. Mobile apps use
//! their platform's discovery and pass packets to the core themselves.
#![forbid(unsafe_code)]

mod address;
mod frame;
mod lan;

pub use address::local_address;
pub use frame::{MIN_FRAME, read_frame, write_frame};
pub use lan::{
    EXCHANGE_DEADLINE, Lan, LanEvent, LanOptions, SERVICE_TYPE, instance_name, run_initiator,
    run_initiator_within, run_responder, run_responder_within,
};

/// One side of one sync exchange, as the app's core sees it.
pub trait PeerSession: Send {
    /// The next packet to send, if any.
    fn poll_transmit(&mut self) -> Option<Vec<u8>>;
    /// The peer's next packet.
    fn receive(&mut self, packet: &[u8]) -> Result<(), String>;
    fn is_finished(&self) -> bool;
    /// The frame limit for the next packet from the peer.
    fn max_incoming(&self) -> usize;
}

/// The app side of the transport.
pub trait PeerHost: Send + Sync + 'static {
    /// A new outgoing exchange with the named peer, or `None` while locked.
    fn initiate(&self, peer: &str) -> Option<Box<dyn PeerSession>>;
    /// A new incoming exchange, or `None` while locked.
    fn respond(&self) -> Option<Box<dyn PeerSession>>;
    /// Discovery or listening started, stopped or failed.
    fn event(&self, event: LanEvent);
}
