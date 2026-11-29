import Foundation
import Network

private let serviceType = "_keyshoal-v3._tcp"
private let timeout: TimeInterval = 6.5
private let tick: TimeInterval = 2.8
private let maxInbound = 12
private let maxNeighbors = 24
private let peersPerRound = 8
private let minFrame = 40
private let exchangeLimit: TimeInterval = 30
private let maxFailures = 3
private let evictFor: TimeInterval = 600

/// Nearby sync over Network.framework, with the rules of keyshoal-net's LAN
/// transport (docs/spec.md, "LAN transport"): advertise and browse
/// `_keyshoal-v3._tcp` under a random `ks-` name, take at most 12 peers in at
/// once, and every 2.8 s run an exchange with up to 8 neighbours. Each packet
/// of a `SyncSession` goes in a frame of a 4-byte big-endian length, and a
/// frame longer than `maxIncoming()` is refused before its body is read.
/// Only peers on private, loopback or link-local addresses are used.
///
/// One serial queue owns all state. It handles sealed packets only; the core
/// authenticates them.
final class NearbySync: @unchecked Sendable {
    struct Snapshot {
        let running: Bool
        let unavailable: Bool
        let neighbors: Int
    }

    private let core: Keyshoal
    private let queue = DispatchQueue(label: "app.keyshoal.nearby")
    private var run: Run?
    /// One name for the life of the app, so pausing or locking doesn't make
    /// other devices count this one twice.
    private let instance = "ks-" + (0..<12).map { _ in String(format: "%02x", UInt8.random(in: 0...255)) }.joined()

    init(core: Keyshoal) { self.core = core }

    func start() {
        queue.sync {
            guard run == nil else { return }
            let started = Run(core: core, queue: queue, instance: instance)
            run = started
            started.start()
        }
    }

    func stop() {
        queue.sync {
            run?.stop()
            run = nil
        }
    }

    func wake() {
        queue.async { self.run?.round() }
    }

    func snapshot() -> Snapshot {
        queue.sync {
            guard let run else { return Snapshot(running: false, unavailable: false, neighbors: 0) }
            return Snapshot(running: true, unavailable: run.unavailable, neighbors: run.neighbors.count)
        }
    }
}

/// One period of running sync, from start to stop. Used only on `queue`.
private final class Run: @unchecked Sendable {
    let core: Keyshoal
    let queue: DispatchQueue
    let instance: String
    var unavailable = false
    var neighbors: [String: NWEndpoint] = [:]
    private var stopped = false
    private var listener: NWListener?
    private var browser: NWBrowser?
    private var timer: DispatchSourceTimer?
    private var exchanges: [ObjectIdentifier: Exchange] = [:]
    private var inbound = 0
    private var busy = Set<String>()
    private var cursor = 0
    private var failures: [String: Int] = [:]
    private var evicted: [String: Date] = [:]

    private func isEvicted(_ name: String) -> Bool {
        guard let until = evicted[name] else { return false }
        if Date() < until { return true }
        evicted.removeValue(forKey: name)
        return false
    }

    /// Three failed exchanges in a row drop a neighbour and ignore its name for 10 minutes.
    private func settle(_ name: String, ok: Bool) {
        if ok { failures.removeValue(forKey: name); return }
        let count = (failures[name] ?? 0) + 1
        if count < maxFailures { failures[name] = count; return }
        failures.removeValue(forKey: name)
        neighbors.removeValue(forKey: name)
        evicted[name] = Date().addingTimeInterval(evictFor)
    }

    init(core: Keyshoal, queue: DispatchQueue, instance: String) {
        self.core = core
        self.queue = queue
        self.instance = instance
    }

    func start() {
        do {
            let parameters = NWParameters.tcp
            parameters.includePeerToPeer = false
            let listener = try NWListener(using: parameters)
            listener.service = NWListener.Service(name: instance, type: serviceType, domain: "local.")
            listener.stateUpdateHandler = { [weak self] state in
                guard let self, !self.stopped else { return }
                if case .failed = state { self.unavailable = true }
            }
            listener.newConnectionHandler = { [weak self] connection in
                self?.accept(connection)
            }
            listener.start(queue: queue)
            self.listener = listener
        } catch {
            unavailable = true
        }

        let browser = NWBrowser(for: .bonjour(type: serviceType, domain: "local."), using: .tcp)
        browser.stateUpdateHandler = { [weak self] state in
            guard let self, !self.stopped else { return }
            switch state {
            case .ready: self.unavailable = self.listener == nil
            case .failed, .waiting: self.unavailable = true
            default: break
            }
        }
        browser.browseResultsChangedHandler = { [weak self] results, _ in
            guard let self, !self.stopped else { return }
            var found: [String: NWEndpoint] = [:]
            for result in results where found.count < maxNeighbors {
                guard case let .service(name, _, _, _) = result.endpoint,
                      name != self.instance, validInstance(name), !self.isEvicted(name) else { continue }
                found[name] = result.endpoint
            }
            let added = !Set(found.keys).subtracting(self.neighbors.keys).isEmpty
            self.neighbors = found
            if added { self.round() }
        }
        browser.start(queue: queue)
        self.browser = browser

        let timer = DispatchSource.makeTimerSource(queue: queue)
        timer.schedule(deadline: .now() + tick, repeating: tick)
        timer.setEventHandler { [weak self] in self?.round() }
        timer.resume()
        self.timer = timer
    }

    func stop() {
        stopped = true
        timer?.cancel()
        listener?.cancel()
        browser?.cancel()
        timer = nil
        listener = nil
        browser = nil
        neighbors.removeAll()
        for exchange in exchanges.values { exchange.finish(false) }
        exchanges.removeAll()
    }

    /// Up to 8 neighbours, round robin, skipping any still mid-exchange.
    func round() {
        guard !stopped, !neighbors.isEmpty else { return }
        let names = neighbors.keys.sorted()
        let count = min(names.count, peersPerRound)
        for i in 0..<count {
            let name = names[(cursor + i) % names.count]
            guard !busy.contains(name), let endpoint = neighbors[name] else { continue }
            initiate(name, endpoint)
        }
        cursor = (cursor + count) % names.count
    }

    private func initiate(_ name: String, _ endpoint: NWEndpoint) {
        guard let session = try? core.syncInitiate(peer: name) else { return }
        busy.insert(name)
        let connection = NWConnection(to: endpoint, using: .tcp)
        let exchange = Exchange(connection: connection, session: session, queue: queue, firstReads: false,
                                outbound: true) { [weak self] exchange, ok in
            guard let self else { return }
            self.busy.remove(name)
            self.exchanges.removeValue(forKey: ObjectIdentifier(exchange))
            if !self.stopped { self.settle(name, ok: ok) }
        }
        exchanges[ObjectIdentifier(exchange)] = exchange
        exchange.begin()
    }

    private func accept(_ connection: NWConnection) {
        guard !stopped, inbound < maxInbound, localPeer(connection.endpoint, inbound: true),
              let session = try? core.syncRespond() else {
            connection.cancel()
            return
        }
        inbound += 1
        let exchange = Exchange(connection: connection, session: session, queue: queue, firstReads: true,
                                outbound: false) { [weak self] exchange, _ in
            self?.inbound -= 1
            self?.exchanges.removeValue(forKey: ObjectIdentifier(exchange))
        }
        exchanges[ObjectIdentifier(exchange)] = exchange
        exchange.begin()
    }
}

/// One exchange on one connection, as keyshoal-net's `drive` runs it:
/// read when the session expects a packet, then send everything it has.
private final class Exchange: @unchecked Sendable {
    private let connection: NWConnection
    private let session: SyncSession
    private let queue: DispatchQueue
    private let firstReads: Bool
    private let outbound: Bool
    private let done: (Exchange, Bool) -> Void
    private var finished = false
    private var started = false
    private var operation = 0

    init(connection: NWConnection, session: SyncSession, queue: DispatchQueue, firstReads: Bool,
         outbound: Bool, done: @escaping (Exchange, Bool) -> Void) {
        self.connection = connection
        self.session = session
        self.queue = queue
        self.firstReads = firstReads
        self.outbound = outbound
        self.done = done
    }

    func begin() {
        connection.stateUpdateHandler = { [weak self] state in
            guard let self, !self.finished else { return }
            switch state {
            case .ready:
                guard !self.started else { return }
                self.started = true
                // An outgoing connection resolved the service: check where it went.
                if self.outbound, let remote = self.connection.currentPath?.remoteEndpoint,
                   !localPeer(remote, inbound: false) {
                    self.finish(false)
                    return
                }
                self.step(readNext: self.firstReads)
            case .failed, .cancelled:
                self.finish(false)
            case .waiting:
                // No route now (for example, local network access denied).
                self.finish(false)
            default: break
            }
        }
        arm()
        // A whole exchange gets 30 s, so a peer cannot hold it by trickling bytes.
        queue.asyncAfter(deadline: .now() + exchangeLimit) { [weak self] in
            guard let self, !self.finished else { return }
            self.finish(false)
        }
        connection.start(queue: queue)
    }

    /// Each read, write or connect must finish within 6.5 s.
    private func arm() {
        operation += 1
        let current = operation
        queue.asyncAfter(deadline: .now() + timeout) { [weak self] in
            guard let self, !self.finished, self.operation == current else { return }
            self.finish(false)
        }
    }

    private func step(readNext: Bool) {
        guard !finished else { return }
        if session.isFinished() && !readNext {
            finish(true)
            return
        }
        if readNext {
            arm()
            readFrame(limit: session.maxIncoming()) { [weak self] packet in
                guard let self, !self.finished else { return }
                guard let packet else { self.finish(false); return }
                do { try self.session.receive(packet: packet) } catch { self.finish(false); return }
                self.flush()
            }
        } else {
            flush()
        }
    }

    private func flush() {
        var frames = Data()
        while let packet = session.nextPacket() {
            frames.append(frame(packet))
        }
        if frames.isEmpty {
            step(readNext: !session.isFinished())
            return
        }
        arm()
        connection.send(content: frames, completion: .contentProcessed { [weak self] error in
            guard let self, !self.finished else { return }
            if error != nil { self.finish(false); return }
            self.step(readNext: !self.session.isFinished())
        })
    }

    private func readFrame(limit: UInt64, completion: @escaping (Data?) -> Void) {
        connection.receive(minimumIncompleteLength: 4, maximumLength: 4) { [weak self] header, _, _, error in
            guard let self, error == nil, let header, header.count == 4 else { completion(nil); return }
            let count = header.reduce(UInt64(0)) { ($0 << 8) | UInt64($1) }
            guard count >= UInt64(minFrame), count <= limit else { completion(nil); return }
            self.connection.receive(minimumIncompleteLength: Int(count), maximumLength: Int(count)) { body, _, _, error in
                guard error == nil, let body, body.count == Int(count) else { completion(nil); return }
                completion(body)
            }
        }
    }

    func finish(_ ok: Bool) {
        guard !finished else { return }
        finished = true
        connection.stateUpdateHandler = nil
        // A graceful close: what was sent still arrives.
        connection.cancel()
        done(self, ok)
    }
}

private func frame(_ packet: Data) -> Data {
    let n = UInt32(packet.count)
    var out = Data([UInt8(n >> 24), UInt8(truncatingIfNeeded: n >> 16),
                    UInt8(truncatingIfNeeded: n >> 8), UInt8(truncatingIfNeeded: n)])
    out.append(packet)
    return out
}

private func validInstance(_ name: String) -> Bool {
    name.count == 27 && name.hasPrefix("ks-") &&
        name.dropFirst(3).allSatisfy { ("0"..."9").contains($0) || ("a"..."f").contains($0) }
}

/// docs/spec.md's local-address rule: IPv4 10/8, 127/8, 172.16/12,
/// 192.168/16 and 169.254/16; IPv6 loopback, fc00::/7 and fe80::/10 (an
/// outgoing link-local address needs an interface); IPv4-mapped as IPv4.
private func localPeer(_ endpoint: NWEndpoint, inbound: Bool) -> Bool {
    guard case let .hostPort(host, _) = endpoint else { return false }
    switch host {
    case .ipv4(let ip): return localV4(Array(ip.rawValue))
    case .ipv6(let ip):
        let b = Array(ip.rawValue)
        if b.prefix(10).allSatisfy({ $0 == 0 }) && b[10] == 0xff && b[11] == 0xff {
            return localV4(Array(b.suffix(4)))
        }
        if b.prefix(15).allSatisfy({ $0 == 0 }) && b[15] == 1 { return true }
        if (b[0] & 0xfe) == 0xfc { return true }
        if b[0] == 0xfe && (b[1] & 0xc0) == 0x80 { return inbound || ip.interface != nil }
        return false
    default: return false
    }
}

private func localV4(_ b: [UInt8]) -> Bool {
    guard b.count == 4 else { return false }
    return b[0] == 10 || b[0] == 127 || (b[0] == 172 && (16...31).contains(b[1])) ||
        (b[0] == 192 && b[1] == 168) || (b[0] == 169 && b[1] == 254)
}
