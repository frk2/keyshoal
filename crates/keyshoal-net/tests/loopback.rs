//! Two and three replicas sync over real TCP on loopback through `Lan`.

use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use keyshoal_core::{
    OsRandom, Replica, RootKey, keys::VaultKeys, record::LoginFields, sync::Session,
};
use keyshoal_net::{
    Lan, LanEvent, LanOptions, PeerHost, PeerSession, read_frame, run_initiator, run_responder,
    write_frame,
};

struct Host {
    replica: Mutex<Replica>,
    events: Mutex<Vec<LanEvent>>,
}

struct Peer {
    host: Arc<Host>,
    session: Session,
}

impl PeerSession for Peer {
    fn poll_transmit(&mut self) -> Option<Vec<u8>> {
        self.session.poll_transmit()
    }
    fn receive(&mut self, packet: &[u8]) -> Result<(), String> {
        let mut replica = self.host.replica.lock().unwrap();
        self.session
            .receive(&mut replica, packet, &mut OsRandom)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    fn is_finished(&self) -> bool {
        self.session.is_finished()
    }
    fn max_incoming(&self) -> usize {
        self.session.max_incoming()
    }
}

struct HostRef(Arc<Host>);

impl PeerHost for HostRef {
    fn initiate(&self, _peer: &str) -> Option<Box<dyn PeerSession>> {
        let session = Session::initiate(&self.0.replica.lock().unwrap(), &mut OsRandom).ok()?;
        Some(Box::new(Peer {
            host: self.0.clone(),
            session,
        }))
    }
    fn respond(&self) -> Option<Box<dyn PeerSession>> {
        let session = Session::respond(&self.0.replica.lock().unwrap());
        Some(Box::new(Peer {
            host: self.0.clone(),
            session,
        }))
    }
    fn event(&self, event: LanEvent) {
        self.0.events.lock().unwrap().push(event);
    }
}

fn keys() -> Arc<VaultKeys> {
    Arc::new(VaultKeys::derive(&RootKey::from_bytes([9; 32]), [3; 16]))
}

fn host() -> Arc<Host> {
    Arc::new(Host {
        replica: Mutex::new(Replica::new(keys())),
        events: Mutex::new(Vec::new()),
    })
}

fn login(title: &str) -> LoginFields {
    LoginFields {
        title: title.into(),
        origin: "https://example.test".into(),
        username: "u".into(),
        password: zeroize::Zeroizing::new("p".into()),
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[test]
fn one_exchange_over_a_real_socket() {
    let a = host();
    let b = host();
    a.replica
        .lock()
        .unwrap()
        .save(&mut OsRandom, &login("From A"), None)
        .unwrap();
    b.replica
        .lock()
        .unwrap()
        .save(&mut OsRandom, &login("From B"), None)
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server_host = HostRef(b.clone());
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        run_responder(&mut stream, server_host.respond().unwrap().as_mut())
    });
    let mut stream = TcpStream::connect(addr).unwrap();
    run_initiator(
        &mut stream,
        HostRef(a.clone()).initiate("b").unwrap().as_mut(),
    )
    .unwrap();
    server.join().unwrap().unwrap();
    assert_eq!(
        a.replica.lock().unwrap().digest(),
        b.replica.lock().unwrap().digest()
    );
    assert_eq!(a.replica.lock().unwrap().catalogue().unwrap().len(), 2);
}

#[test]
fn a_responder_drops_oversized_or_foreign_frames() {
    let b = host();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server_host = HostRef(b.clone());
    let server = std::thread::spawn(move || {
        let mut results = Vec::new();
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            results
                .push(run_responder(&mut stream, server_host.respond().unwrap().as_mut()).is_err());
        }
        results
    });
    // A header announcing a frame larger than a hello.
    let mut big = TcpStream::connect(addr).unwrap();
    std::io::Write::write_all(
        &mut big,
        &(keyshoal_core::sync::MAX_HELLO as u32 + 1).to_be_bytes(),
    )
    .unwrap();
    // A well-formed frame from another vault.
    let other = Replica::new(Arc::new(VaultKeys::derive(
        &RootKey::from_bytes([1; 32]),
        [3; 16],
    )));
    let mut foreign = Session::initiate(&other, &mut OsRandom).unwrap();
    let mut stream = TcpStream::connect(addr).unwrap();
    write_frame(&mut stream, &foreign.poll_transmit().unwrap()).unwrap();
    assert!(
        read_frame(&mut stream, 1 << 20).is_err(),
        "no answer to a foreign hello"
    );
    assert_eq!(server.join().unwrap(), vec![true, true]);
}

#[test]
fn three_lan_instances_converge_with_static_peers() {
    let hosts: Vec<Arc<Host>> = (0..3).map(|_| host()).collect();
    let ports: Vec<u16> = (0..3).map(|_| free_port()).collect();
    for (i, h) in hosts.iter().enumerate() {
        h.replica
            .lock()
            .unwrap()
            .save(&mut OsRandom, &login(&format!("Login {i}")), None)
            .unwrap();
    }
    // A line: 0 knows 1, 1 knows 2, 2 knows nobody. Responders still learn.
    let lans: Vec<Lan> = (0..3)
        .map(|i| {
            let peers = if i < 2 {
                vec![(
                    format!("peer{}", i + 1),
                    SocketAddr::from(([127, 0, 0, 1], ports[i + 1])),
                )]
            } else {
                vec![]
            };
            Lan::start(
                Arc::new(HostRef(hosts[i].clone())),
                LanOptions {
                    port: ports[i],
                    static_peers: Some(peers),
                    ..Default::default()
                },
            )
            .unwrap()
        })
        .collect();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let digests: Vec<_> = hosts
            .iter()
            .map(|h| h.replica.lock().unwrap().digest())
            .collect();
        if digests.windows(2).all(|w| w[0] == w[1])
            && hosts[0].replica.lock().unwrap().catalogue().unwrap().len() == 3
        {
            break;
        }
        assert!(Instant::now() < deadline, "replicas did not converge");
        for lan in &lans {
            lan.sync_now();
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    for lan in lans {
        lan.stop();
    }
    for h in &hosts {
        let events = h.events.lock().unwrap();
        assert!(matches!(events.first(), Some(LanEvent::Started { .. })));
        assert_eq!(events.last(), Some(&LanEvent::Stopped));
    }
}

#[test]
#[ignore = "needs multicast on the host; run with --ignored"]
fn two_instances_find_each_other_over_dns_sd() {
    let a = host();
    let b = host();
    a.replica
        .lock()
        .unwrap()
        .save(&mut OsRandom, &login("From A"), None)
        .unwrap();
    let la = Lan::start(Arc::new(HostRef(a.clone())), LanOptions::default()).unwrap();
    let lb = Lan::start(Arc::new(HostRef(b.clone())), LanOptions::default()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while b.replica.lock().unwrap().catalogue().unwrap().is_empty() {
        assert!(Instant::now() < deadline, "no DNS-SD sync within 30 s");
        std::thread::sleep(Duration::from_millis(200));
    }
    la.stop();
    lb.stop();
}

#[test]
fn a_peer_that_trickles_bytes_hits_the_exchange_deadline() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        // A valid-looking length, then one byte every 200 ms, forever.
        let _ = std::io::Write::write_all(&mut stream, &1000u32.to_be_bytes());
        loop {
            std::thread::sleep(Duration::from_millis(200));
            if std::io::Write::write_all(&mut stream, &[0]).is_err() {
                return;
            }
        }
    });
    let a = host();
    let mut stream = TcpStream::connect(addr).unwrap();
    let started = Instant::now();
    let result = keyshoal_net::run_initiator_within(
        &mut stream,
        HostRef(a).initiate("slow").unwrap().as_mut(),
        Duration::from_secs(2),
    );
    assert!(result.is_err());
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "took {:?}",
        started.elapsed()
    );
}

#[test]
fn a_stalled_neighbour_does_not_hold_up_the_others_and_failing_ones_are_evicted() {
    // A neighbour that accepts and then never answers.
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let silent_addr = silent.local_addr().unwrap();
    std::thread::spawn(move || {
        let mut held = Vec::new();
        for stream in silent.incoming().flatten() {
            held.push(stream);
        }
    });
    // A neighbour that refuses every exchange.
    let refusing = TcpListener::bind("127.0.0.1:0").unwrap();
    let refusing_addr = refusing.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in refusing.incoming().flatten() {
            drop(stream);
        }
    });
    let (a, b) = (host(), host());
    b.replica
        .lock()
        .unwrap()
        .save(&mut OsRandom, &login("From B"), None)
        .unwrap();
    let (pa, pb) = (free_port(), free_port());
    let lb = Lan::start(
        Arc::new(HostRef(b.clone())),
        LanOptions {
            port: pb,
            static_peers: Some(vec![]),
            ..Default::default()
        },
    )
    .unwrap();
    let peers = vec![
        ("silent".to_owned(), silent_addr),
        ("refusing".to_owned(), refusing_addr),
        ("b".to_owned(), SocketAddr::from(([127, 0, 0, 1], pb))),
    ];
    let la = Lan::start(
        Arc::new(HostRef(a.clone())),
        LanOptions {
            port: pa,
            static_peers: Some(peers),
            ..Default::default()
        },
    )
    .unwrap();
    let started = Instant::now();
    while a.replica.lock().unwrap().catalogue().unwrap().is_empty() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the silent neighbour blocked the round"
        );
        la.sync_now();
        std::thread::sleep(Duration::from_millis(50));
    }
    // The refusing neighbour is dropped after three failed exchanges; the good one stays.
    while la.neighbors() > 2 {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the refusing neighbour was not evicted"
        );
        la.sync_now();
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(started.elapsed() < Duration::from_secs(25));
    la.stop();
    lb.stop();
}

#[test]
fn a_chosen_instance_name_is_kept_and_an_invalid_one_refused() {
    let name = format!("ks-{}", "ab".repeat(12));
    let lan = Lan::start(
        Arc::new(HostRef(host())),
        LanOptions {
            static_peers: Some(vec![]),
            instance: Some(name.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(lan.instance(), name);
    lan.stop();
    let bad = Lan::start(
        Arc::new(HostRef(host())),
        LanOptions {
            static_peers: Some(vec![]),
            instance: Some("not-an-instance".into()),
            ..Default::default()
        },
    );
    assert!(bad.is_err());
}
