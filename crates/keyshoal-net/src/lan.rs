use std::collections::BTreeMap;
use std::io;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv6Addr, SocketAddr, SocketAddrV6, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use mdns_sd::{ScopedIp, ServiceDaemon, ServiceEvent, ServiceInfo};
use socket2::{Domain, Protocol, Socket, Type};

use crate::{PeerHost, PeerSession, frame, local_address};

/// The DNS-SD service type. Version 3 does not see the retired v2 apps' `_keyshoal-v2._tcp`.
pub const SERVICE_TYPE: &str = "_keyshoal-v3._tcp.local.";
const TIMEOUT: Duration = Duration::from_millis(6500);
const TICK: Duration = Duration::from_millis(2800);
const MAX_INBOUND: usize = 12;
const MAX_NEIGHBORS: usize = 24;
const PEERS_PER_ROUND: usize = 8;
const ADDRESSES_PER_PEER: usize = 3;
/// The whole exchange, connect to last packet, must finish within this.
pub const EXCHANGE_DEADLINE: Duration = Duration::from_secs(30);
const MAX_FAILURES: u32 = 3;
const BLOCK_FOR: Duration = Duration::from_secs(600);

/// What the transport reports to the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LanEvent {
    /// Listening and advertising as this instance name.
    Started {
        instance: String,
        port: u16,
    },
    /// A peer appeared or left; the count of usable neighbours.
    Neighbors(usize),
    /// Discovery or the listener failed; sync is unavailable until restarted.
    Unavailable(String),
    Stopped,
}

#[derive(Debug, Clone, Default)]
pub struct LanOptions {
    /// Listen only on this port (0 for any). Tests use it.
    pub port: u16,
    /// Skip DNS-SD and sync only with these peers. Tests use it.
    pub static_peers: Option<Vec<(String, SocketAddr)>>,
    /// Advertise under this instance name (`ks-` and 24 hex digits) instead
    /// of a new random one, so a restart looks like the same peer to others.
    pub instance: Option<String>,
}

/// `ks-` and 24 random hex digits (`docs/spec.md`).
pub fn instance_name() -> String {
    let mut bytes = [0u8; 12];
    getrandom::fill(&mut bytes).expect("OS randomness");
    let mut name = String::from("ks-");
    for byte in bytes {
        name.push_str(&format!("{byte:02x}"));
    }
    name
}

fn valid_instance(name: &str) -> bool {
    name.len() == 27
        && name.starts_with("ks-")
        && name[3..]
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A stream whose every read and write gets the time left until one
/// deadline, capped at the per-operation timeout, so a peer cannot hold an
/// exchange open by trickling bytes.
struct Deadline<'a> {
    stream: &'a mut TcpStream,
    until: Instant,
}

impl Deadline<'_> {
    fn arm(&self) -> io::Result<()> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "The peer exchange took too long.",
            ));
        }
        let timeout = Some(left.min(TIMEOUT));
        self.stream.set_read_timeout(timeout)?;
        self.stream.set_write_timeout(timeout)
    }
}

impl Read for Deadline<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.arm()?;
        self.stream.read(buf)
    }
}

impl Write for Deadline<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.arm()?;
        self.stream.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

fn drive(
    stream: &mut TcpStream,
    session: &mut dyn PeerSession,
    first_reads: bool,
    limit: Duration,
) -> io::Result<()> {
    stream.set_nodelay(true)?;
    let mut stream = Deadline {
        stream,
        until: Instant::now() + limit,
    };
    let protocol = |message: String| io::Error::new(io::ErrorKind::InvalidData, message);
    let mut read_next = first_reads;
    while !session.is_finished() || read_next {
        if read_next {
            let packet = frame::read_frame(&mut stream, session.max_incoming())?;
            session.receive(&packet).map_err(protocol)?;
        }
        while let Some(packet) = session.poll_transmit() {
            frame::write_frame(&mut stream, &packet)?;
        }
        read_next = !session.is_finished();
    }
    Ok(())
}

/// Runs an outgoing exchange to its end on a connected stream, within 30 s.
pub fn run_initiator(stream: &mut TcpStream, session: &mut dyn PeerSession) -> io::Result<()> {
    drive(stream, session, false, EXCHANGE_DEADLINE)
}

/// Runs an incoming exchange to its end on an accepted stream, within 30 s.
pub fn run_responder(stream: &mut TcpStream, session: &mut dyn PeerSession) -> io::Result<()> {
    drive(stream, session, true, EXCHANGE_DEADLINE)
}

/// [`run_initiator`] with another deadline for the whole exchange.
pub fn run_initiator_within(
    stream: &mut TcpStream,
    session: &mut dyn PeerSession,
    limit: Duration,
) -> io::Result<()> {
    drive(stream, session, false, limit)
}

/// [`run_responder`] with another deadline for the whole exchange.
pub fn run_responder_within(
    stream: &mut TcpStream,
    session: &mut dyn PeerSession,
    limit: Duration,
) -> io::Result<()> {
    drive(stream, session, true, limit)
}

#[derive(Debug, Clone)]
struct Neighbor {
    addresses: Vec<SocketAddr>,
    /// Exchanges that failed in a row. At `MAX_FAILURES` the neighbour is
    /// dropped and its name ignored for `BLOCK_FOR`.
    failures: u32,
    busy: bool,
}

impl Neighbor {
    fn new(addresses: Vec<SocketAddr>) -> Self {
        Self {
            addresses,
            failures: 0,
            busy: false,
        }
    }
}

struct Shared {
    host: Arc<dyn PeerHost>,
    stop: AtomicBool,
    inbound: AtomicUsize,
    neighbors: Mutex<BTreeMap<String, Neighbor>>,
    /// Instance names that never authenticated, until when they are ignored.
    blocked: Mutex<BTreeMap<String, Instant>>,
    outbound: AtomicUsize,
}

/// A running LAN sync: a listener, a DNS-SD advertisement and browser, and
/// a timer that syncs with up to 8 neighbours every 2.8 seconds.
pub struct Lan {
    shared: Arc<Shared>,
    wake: Sender<()>,
    threads: Vec<JoinHandle<()>>,
    mdns: Option<(ServiceDaemon, String)>,
    instance: String,
    port: u16,
}

fn listener(port: u16) -> io::Result<TcpListener> {
    // One dual-stack socket. Windows defaults IPv6 sockets to IPv6 only.
    let socket = Socket::new(Domain::IPV6, Type::STREAM, Some(Protocol::TCP))?;
    socket.set_only_v6(false)?;
    socket.bind(&SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), port).into())?;
    socket.listen(16)?;
    let listener: TcpListener = socket.into();
    listener.set_nonblocking(true)?;
    Ok(listener)
}

fn resolved_addresses(addresses: impl Iterator<Item = ScopedIp>, port: u16) -> Vec<SocketAddr> {
    let mut out: Vec<SocketAddr> = addresses
        .filter_map(|ip| match ip {
            ScopedIp::V4(v4) => Some(SocketAddr::new(IpAddr::V4(*v4.addr()), port)),
            ScopedIp::V6(v6) => Some(SocketAddr::V6(SocketAddrV6::new(
                *v6.addr(),
                port,
                0,
                v6.scope_id().index,
            ))),
            _ => None,
        })
        .filter(|addr| {
            let scope = if let SocketAddr::V6(v6) = addr {
                v6.scope_id()
            } else {
                0
            };
            local_address(addr.ip(), scope, false)
        })
        .collect();
    // IPv4 first, then a stable order.
    out.sort_by_key(|addr| (!addr.is_ipv4(), addr.to_string()));
    out.truncate(ADDRESSES_PER_PEER);
    out
}

impl Lan {
    /// Starts listening, advertising and browsing.
    pub fn start(host: Arc<dyn PeerHost>, options: LanOptions) -> io::Result<Lan> {
        let listener = listener(options.port)?;
        let port = listener.local_addr()?.port();
        let instance = match options.instance {
            Some(name) if valid_instance(&name) => name,
            Some(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Invalid DNS-SD instance name.",
                ));
            }
            None => instance_name(),
        };
        let shared = Arc::new(Shared {
            host,
            stop: AtomicBool::new(false),
            inbound: AtomicUsize::new(0),
            neighbors: Mutex::new(BTreeMap::new()),
            blocked: Mutex::new(BTreeMap::new()),
            outbound: AtomicUsize::new(0),
        });
        let (wake, woken) = mpsc::channel::<()>();
        let mut threads = Vec::new();

        let accept = shared.clone();
        threads.push(
            thread::Builder::new()
                .name("keyshoal-lan-accept".into())
                .spawn(move || accept_loop(&accept, &listener))?,
        );

        let mut mdns = None;
        match options.static_peers {
            Some(peers) => {
                let mut neighbors = shared.neighbors.lock().expect("lock");
                for (name, addr) in peers {
                    neighbors.insert(name, Neighbor::new(vec![addr]));
                }
            }
            None => {
                let daemon = ServiceDaemon::new().map_err(io::Error::other)?;
                let info = ServiceInfo::new(
                    SERVICE_TYPE,
                    &instance,
                    &format!("{instance}.local."),
                    "",
                    port,
                    None::<std::collections::HashMap<String, String>>,
                )
                .map_err(io::Error::other)?
                .enable_addr_auto();
                let fullname = info.get_fullname().to_owned();
                daemon.register(info).map_err(io::Error::other)?;
                let events = daemon.browse(SERVICE_TYPE).map_err(io::Error::other)?;
                let browse = shared.clone();
                let own = instance.clone();
                let wake_browse = wake.clone();
                threads.push(
                    thread::Builder::new()
                        .name("keyshoal-lan-browse".into())
                        .spawn(move || {
                            while !browse.stop.load(Ordering::Relaxed) {
                                let Ok(event) = events.recv_timeout(Duration::from_millis(250))
                                else {
                                    continue;
                                };
                                let mut neighbors = browse.neighbors.lock().expect("lock");
                                let before = neighbors.len();
                                match event {
                                    ServiceEvent::ServiceResolved(service) => {
                                        let name =
                                            mdns_sd::instance_name_unescaped(&service.fullname);
                                        let name =
                                            name.split('.').next().unwrap_or_default().to_owned();
                                        if name == own
                                            || !valid_instance(&name)
                                            || is_blocked(&browse, &name)
                                            || (neighbors.len() >= MAX_NEIGHBORS
                                                && !neighbors.contains_key(&name))
                                        {
                                            continue;
                                        }
                                        let addresses = resolved_addresses(
                                            service.addresses.iter().cloned(),
                                            service.port,
                                        );
                                        if !addresses.is_empty() {
                                            neighbors
                                                .entry(name)
                                                .and_modify(|n| n.addresses = addresses.clone())
                                                .or_insert_with(|| Neighbor::new(addresses));
                                            let _ = wake_browse.send(());
                                        }
                                    }
                                    ServiceEvent::ServiceRemoved(_, fullname) => {
                                        let name = mdns_sd::instance_name_unescaped(&fullname);
                                        neighbors
                                            .remove(name.split('.').next().unwrap_or_default());
                                    }
                                    _ => {}
                                }
                                if neighbors.len() != before {
                                    browse.host.event(LanEvent::Neighbors(neighbors.len()));
                                }
                            }
                        })?,
                );
                mdns = Some((daemon, fullname));
            }
        }

        let tick = shared.clone();
        threads.push(
            thread::Builder::new()
                .name("keyshoal-lan-sync".into())
                .spawn(move || {
                    let mut cursor = 0usize;
                    while !tick.stop.load(Ordering::Relaxed) {
                        round(&tick, &mut cursor);
                        match woken.recv_timeout(TICK) {
                            Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                            Err(RecvTimeoutError::Disconnected) => break,
                        }
                        while woken.try_recv().is_ok() {}
                    }
                })?,
        );
        shared.host.event(LanEvent::Started {
            instance: instance.clone(),
            port,
        });
        Ok(Lan {
            shared,
            wake,
            threads,
            mdns,
            instance,
            port,
        })
    }

    /// Syncs now instead of at the next tick, for example after a local change.
    pub fn sync_now(&self) {
        let _ = self.wake.send(());
    }

    pub fn instance(&self) -> &str {
        &self.instance
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn neighbors(&self) -> usize {
        self.shared.neighbors.lock().expect("lock").len()
    }

    /// Stops advertising, browsing and listening, and waits for the threads.
    pub fn stop(mut self) {
        self.halt();
    }

    fn halt(&mut self) {
        if self.shared.stop.swap(true, Ordering::Relaxed) {
            return;
        }
        let _ = self.wake.send(());
        if let Some((daemon, fullname)) = self.mdns.take() {
            if let Ok(done) = daemon.unregister(&fullname) {
                let _ = done.recv_timeout(Duration::from_millis(900));
            }
            if let Ok(done) = daemon.shutdown() {
                let _ = done.recv_timeout(Duration::from_millis(900));
            }
        }
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
        self.shared.host.event(LanEvent::Stopped);
    }
}

impl Drop for Lan {
    fn drop(&mut self) {
        self.halt();
    }
}

fn accept_loop(shared: &Arc<Shared>, listener: &TcpListener) {
    while !shared.stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((mut stream, peer)) => {
                let scope = if let SocketAddr::V6(v6) = peer {
                    v6.scope_id()
                } else {
                    0
                };
                if !local_address(peer.ip(), scope, true)
                    || shared.inbound.load(Ordering::Relaxed) >= MAX_INBOUND
                {
                    continue;
                }
                let Some(mut session) = shared.host.respond() else {
                    continue;
                };
                shared.inbound.fetch_add(1, Ordering::Relaxed);
                let worker = shared.clone();
                let spawned = thread::Builder::new()
                    .name("keyshoal-lan-peer".into())
                    .spawn(move || {
                        let _ = stream
                            .set_nonblocking(false)
                            .and_then(|()| run_responder(&mut stream, session.as_mut()));
                        worker.inbound.fetch_sub(1, Ordering::Relaxed);
                    });
                if spawned.is_err() {
                    shared.inbound.fetch_sub(1, Ordering::Relaxed);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50))
            }
            Err(error) => {
                shared.host.event(LanEvent::Unavailable(error.to_string()));
                thread::sleep(Duration::from_millis(500));
            }
        }
    }
}

fn is_blocked(shared: &Shared, name: &str) -> bool {
    let mut blocked = shared.blocked.lock().expect("lock");
    blocked.retain(|_, until| *until > Instant::now());
    blocked.contains_key(name)
}

/// Starts an exchange with up to 8 neighbours that are not already busy, and
/// returns without waiting for them: a slow peer delays only its own worker,
/// which the exchange deadline bounds.
fn round(shared: &Arc<Shared>, cursor: &mut usize) {
    let chosen: Vec<(String, Vec<SocketAddr>)> = {
        let mut neighbors = shared.neighbors.lock().expect("lock");
        let names: Vec<String> = neighbors.keys().cloned().collect();
        if names.is_empty() {
            return;
        }
        let free = PEERS_PER_ROUND.saturating_sub(shared.outbound.load(Ordering::Relaxed));
        let mut chosen = Vec::new();
        for i in 0..names.len() {
            if chosen.len() >= free {
                break;
            }
            let name = &names[(*cursor + i) % names.len()];
            let neighbor = neighbors.get_mut(name).expect("listed");
            if !neighbor.busy {
                neighbor.busy = true;
                chosen.push((name.clone(), neighbor.addresses.clone()));
            }
        }
        *cursor = (*cursor + chosen.len().max(1)) % names.len();
        chosen
    };
    for (name, addresses) in chosen {
        shared.outbound.fetch_add(1, Ordering::Relaxed);
        let worker = shared.clone();
        let task_name = name.clone();
        let spawned = thread::Builder::new()
            .name("keyshoal-lan-peer".into())
            .spawn(move || {
                let ok = exchange_with(&worker, &task_name, &addresses);
                finish(&worker, &task_name, ok);
            });
        if spawned.is_err() {
            finish(shared, &name, None);
        }
    }
}

/// `Some(true)` after an authenticated exchange, `Some(false)` after a
/// failed one, `None` when nothing was tried (stopping, or locked here).
fn exchange_with(shared: &Shared, name: &str, addresses: &[SocketAddr]) -> Option<bool> {
    for addr in addresses {
        if shared.stop.load(Ordering::Relaxed) {
            return None;
        }
        let Ok(mut stream) = TcpStream::connect_timeout(addr, TIMEOUT) else {
            continue;
        };
        let mut session = shared.host.initiate(name)?;
        if run_initiator(&mut stream, session.as_mut()).is_ok() {
            return Some(true);
        }
    }
    Some(false)
}

fn finish(shared: &Shared, name: &str, ok: Option<bool>) {
    shared.outbound.fetch_sub(1, Ordering::Relaxed);
    let mut neighbors = shared.neighbors.lock().expect("lock");
    let before = neighbors.len();
    let evict = match neighbors.get_mut(name) {
        Some(neighbor) => {
            neighbor.busy = false;
            match ok {
                Some(true) => neighbor.failures = 0,
                Some(false) => neighbor.failures += 1,
                None => {}
            }
            neighbor.failures >= MAX_FAILURES
        }
        None => false,
    };
    if evict {
        // A neighbour that never completes an authenticated exchange is
        // dropped, so fake advertisements cannot fill every slot.
        neighbors.remove(name);
        shared
            .blocked
            .lock()
            .expect("lock")
            .insert(name.to_owned(), Instant::now() + BLOCK_FOR);
    }
    if neighbors.len() != before {
        shared.host.event(LanEvent::Neighbors(neighbors.len()));
    }
}
