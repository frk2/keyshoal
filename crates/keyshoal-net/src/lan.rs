use std::collections::BTreeMap;
use std::io;
use std::net::{IpAddr, Ipv6Addr, SocketAddr, SocketAddrV6, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use mdns_sd::{ScopedIp, ServiceDaemon, ServiceEvent, ServiceInfo};
use socket2::{Domain, Protocol, Socket, Type};

use crate::{PeerHost, PeerSession, frame, local_address};

/// The DNS-SD service type. Version 3 does not see the JS apps' `_keyshoal-v2._tcp`.
pub const SERVICE_TYPE: &str = "_keyshoal-v3._tcp.local.";
const TIMEOUT: Duration = Duration::from_millis(6500);
const TICK: Duration = Duration::from_millis(2800);
const MAX_INBOUND: usize = 12;
const MAX_NEIGHBORS: usize = 24;
const PEERS_PER_ROUND: usize = 8;
const ADDRESSES_PER_PEER: usize = 3;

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
}

/// `ks-` and 24 random hex digits, as the JS apps use.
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

fn timeouts(stream: &TcpStream) -> io::Result<()> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    stream.set_nodelay(true)
}

fn drive(
    stream: &mut TcpStream,
    session: &mut dyn PeerSession,
    first_reads: bool,
) -> io::Result<()> {
    let protocol = |message: String| io::Error::new(io::ErrorKind::InvalidData, message);
    let mut read_next = first_reads;
    while !session.is_finished() || read_next {
        if read_next {
            let packet = frame::read_frame(stream, session.max_incoming())?;
            session.receive(&packet).map_err(protocol)?;
        }
        while let Some(packet) = session.poll_transmit() {
            frame::write_frame(stream, &packet)?;
        }
        read_next = !session.is_finished();
    }
    Ok(())
}

/// Runs an outgoing exchange to its end on a connected stream.
pub fn run_initiator(stream: &mut TcpStream, session: &mut dyn PeerSession) -> io::Result<()> {
    timeouts(stream)?;
    drive(stream, session, false)
}

/// Runs an incoming exchange to its end on an accepted stream.
pub fn run_responder(stream: &mut TcpStream, session: &mut dyn PeerSession) -> io::Result<()> {
    timeouts(stream)?;
    drive(stream, session, true)
}

#[derive(Debug, Clone)]
struct Neighbor {
    addresses: Vec<SocketAddr>,
}

struct Shared {
    host: Arc<dyn PeerHost>,
    stop: AtomicBool,
    inbound: AtomicUsize,
    neighbors: Mutex<BTreeMap<String, Neighbor>>,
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
        let instance = instance_name();
        let shared = Arc::new(Shared {
            host,
            stop: AtomicBool::new(false),
            inbound: AtomicUsize::new(0),
            neighbors: Mutex::new(BTreeMap::new()),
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
                    neighbors.insert(
                        name,
                        Neighbor {
                            addresses: vec![addr],
                        },
                    );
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
                                            neighbors.insert(name, Neighbor { addresses });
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

fn round(shared: &Arc<Shared>, cursor: &mut usize) {
    let all: Vec<(String, Neighbor)> = shared
        .neighbors
        .lock()
        .expect("lock")
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    if all.is_empty() {
        return;
    }
    let count = all.len().min(PEERS_PER_ROUND);
    let chosen: Vec<(String, Neighbor)> = (0..count)
        .map(|i| all[(*cursor + i) % all.len()].clone())
        .collect();
    *cursor = (*cursor + count) % all.len();
    let workers: Vec<_> = chosen
        .into_iter()
        .filter_map(|(name, neighbor)| {
            let worker = shared.clone();
            thread::Builder::new()
                .name("keyshoal-lan-peer".into())
                .spawn(move || {
                    for addr in &neighbor.addresses {
                        if worker.stop.load(Ordering::Relaxed) {
                            return;
                        }
                        let Ok(mut stream) = TcpStream::connect_timeout(addr, TIMEOUT) else {
                            continue;
                        };
                        let Some(mut session) = worker.host.initiate(&name) else {
                            return;
                        };
                        if run_initiator(&mut stream, session.as_mut()).is_ok() {
                            return;
                        }
                    }
                })
                .ok()
        })
        .collect();
    for worker in workers {
        let _ = worker.join();
    }
}
