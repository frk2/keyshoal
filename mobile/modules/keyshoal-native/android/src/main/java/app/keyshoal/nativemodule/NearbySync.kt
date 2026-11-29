package app.keyshoal.nativemodule

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Build
import android.util.Log
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.IOException
import java.net.Inet4Address
import java.net.Inet6Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.security.SecureRandom
import java.util.Collections
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import uniffi.keyshoal_ffi.Keyshoal
import uniffi.keyshoal_ffi.SyncSession

/** The DNS-SD service type the Rust desktop transport and the iPhone use. */
const val SERVICE_TYPE = "_keyshoal-v3._tcp"
private const val TAG = "KeyshoalSync"
private const val TIMEOUT_MS = 6500
private const val TICK_MS = 2800L
private const val MAX_INBOUND = 12
private const val MAX_NEIGHBORS = 24
private const val PEERS_PER_ROUND = 8
private const val ADDRESSES_PER_PEER = 3
private const val MIN_FRAME = 40
private const val EXCHANGE_MS = 30_000L
private const val MAX_FAILURES = 3
private const val EVICT_MS = 10 * 60_000L
private val INSTANCE = Regex("^ks-[0-9a-f]{24}$")

/**
 * Nearby sync over NsdManager and TCP, with the rules of keyshoal-net's LAN
 * transport (docs/spec.md, "LAN transport"): advertise and browse
 * `_keyshoal-v3._tcp` under a random `ks-` name, accept at most 12 peers at
 * once, and every 2.8 s run an exchange with up to 8 neighbours. Each packet
 * of a [SyncSession] goes in a frame of a 4-byte big-endian length, and a
 * frame longer than `maxIncoming()` is refused before its body is read.
 * Only peers on private, loopback or link-local addresses are used.
 */
class NearbySync(context: Context, private val core: Keyshoal) {
  data class Snapshot(val running: Boolean, val unavailable: Boolean, val neighbors: Int)

  private val nsd = context.getSystemService(Context.NSD_SERVICE) as NsdManager
  /** One name for the life of the app, so pausing or locking doesn't make other devices count it twice. */
  private val instance = "ks-" + ByteArray(12).also { SecureRandom().nextBytes(it) }
    .joinToString("") { "%02x".format(it) }
  private val lock = Any()
  private var run: Run? = null

  fun start() {
    synchronized(lock) {
      if (run != null) return
      run = Run().also { it.start() }
    }
  }

  fun stop() {
    val current = synchronized(lock) { run.also { run = null } } ?: return
    current.stop()
  }

  fun wake() {
    synchronized(lock) { run }?.wake()
  }

  fun snapshot(): Snapshot {
    val current = synchronized(lock) { run } ?: return Snapshot(false, false, 0)
    return Snapshot(true, current.unavailable, current.neighborCount())
  }

  /** One period of running sync, from start to stop. */
  private inner class Run {
    @Volatile var unavailable = false
    @Volatile private var stopped = false
    private val neighbors = Collections.synchronizedMap(LinkedHashMap<String, List<InetSocketAddress>>())
    private val sockets = Collections.synchronizedSet(HashSet<Socket>())
    private val inbound = AtomicInteger(0)
    private val wakeups = LinkedBlockingQueue<Unit>()
    private val workers = Executors.newCachedThreadPool { r -> Thread(r, "keyshoal-sync").apply { isDaemon = true } }
    private var server: ServerSocket? = null
    private var registration: NsdManager.RegistrationListener? = null
    private var discovery: NsdManager.DiscoveryListener? = null
    private val infoCallbacks = HashMap<String, Any>()
    private val resolveQueue = LinkedBlockingQueue<NsdServiceInfo>()
    private val busy = ConcurrentHashMap.newKeySet<String>()
    private val failures = ConcurrentHashMap<String, Int>()
    private val evicted = ConcurrentHashMap<String, Long>()
    private val deadlines = Executors.newSingleThreadScheduledExecutor { r -> Thread(r, "keyshoal-sync-deadline").apply { isDaemon = true } }

    fun neighborCount() = neighbors.size

    /** A worker whose failure ends only itself: an uncaught exception would end the app. */
    private fun background(body: () -> Unit) {
      workers.execute {
        try {
          body()
        } catch (error: Exception) {
          if (!stopped) Log.w(TAG, "Sync worker stopped: ${error.javaClass.simpleName}")
        }
      }
    }

    fun wake() {
      wakeups.offer(Unit)
    }

    fun start() {
      try {
        val socket = ServerSocket()
        socket.reuseAddress = true
        socket.bind(InetSocketAddress(0), 16)
        server = socket
        background { acceptLoop(socket) }
        register(socket.localPort)
        browse()
        background { tickLoop() }
        if (Build.VERSION.SDK_INT < 34) background { resolveLoop() }
      } catch (error: Exception) {
        Log.w(TAG, "Nearby sync is unavailable: ${error.javaClass.simpleName}")
        unavailable = true
      }
    }

    fun stop() {
      stopped = true
      wakeups.offer(Unit)
      registration?.let { runCatching { nsd.unregisterService(it) } }
      discovery?.let { runCatching { nsd.stopServiceDiscovery(it) } }
      if (Build.VERSION.SDK_INT >= 34) {
        synchronized(infoCallbacks) {
          for (callback in infoCallbacks.values) {
            runCatching { nsd.unregisterServiceInfoCallback(callback as NsdManager.ServiceInfoCallback) }
          }
          infoCallbacks.clear()
        }
      }
      runCatching { server?.close() }
      synchronized(sockets) { sockets.toList() }.forEach { runCatching { it.close() } }
      neighbors.clear()
      workers.shutdownNow()
      deadlines.shutdownNow()
    }

    private fun register(port: Int) {
      val info = NsdServiceInfo().apply {
        serviceName = instance
        serviceType = SERVICE_TYPE
        setPort(port)
      }
      val listener = object : NsdManager.RegistrationListener {
        override fun onServiceRegistered(info: NsdServiceInfo) {}
        override fun onRegistrationFailed(info: NsdServiceInfo, code: Int) {
          Log.w(TAG, "Advertising failed: $code")
          unavailable = true
        }
        override fun onServiceUnregistered(info: NsdServiceInfo) {}
        override fun onUnregistrationFailed(info: NsdServiceInfo, code: Int) {}
      }
      registration = listener
      nsd.registerService(info, NsdManager.PROTOCOL_DNS_SD, listener)
    }

    private fun browse() {
      val listener = object : NsdManager.DiscoveryListener {
        override fun onDiscoveryStarted(type: String) {}
        override fun onDiscoveryStopped(type: String) {}
        override fun onStartDiscoveryFailed(type: String, code: Int) {
          Log.w(TAG, "Discovery failed: $code")
          unavailable = true
        }
        override fun onStopDiscoveryFailed(type: String, code: Int) {}
        override fun onServiceFound(info: NsdServiceInfo) {
          val name = info.serviceName
          if (stopped || name == instance || !INSTANCE.matches(name)) return
          if (Build.VERSION.SDK_INT >= 34) follow(info) else resolveQueue.offer(info)
        }
        override fun onServiceLost(info: NsdServiceInfo) {
          neighbors.remove(info.serviceName)
          if (Build.VERSION.SDK_INT >= 34) {
            synchronized(infoCallbacks) { infoCallbacks.remove(info.serviceName) }?.let {
              runCatching { nsd.unregisterServiceInfoCallback(it as NsdManager.ServiceInfoCallback) }
            }
          }
        }
      }
      discovery = listener
      nsd.discoverServices(SERVICE_TYPE, NsdManager.PROTOCOL_DNS_SD, listener)
    }

    /** API 34+: follows a service's addresses as they change. */
    private fun follow(info: NsdServiceInfo) {
      if (Build.VERSION.SDK_INT < 34) return
      val name = info.serviceName
      synchronized(infoCallbacks) {
        if (infoCallbacks.containsKey(name)) return
        val callback = object : NsdManager.ServiceInfoCallback {
          override fun onServiceInfoCallbackRegistrationFailed(code: Int) {
            synchronized(infoCallbacks) { infoCallbacks.remove(name) }
          }
          override fun onServiceUpdated(updated: NsdServiceInfo) {
            if (stopped) return
            found(name, updated.hostAddresses, updated.port)
          }
          override fun onServiceLost() {
            neighbors.remove(name)
          }
          override fun onServiceInfoCallbackUnregistered() {}
        }
        infoCallbacks[name] = callback
        // A direct executor: NsdManager may still post after stop(), when the worker pool is shut down.
        runCatching { nsd.registerServiceInfoCallback(info, { it.run() }, callback) }
          .onFailure { infoCallbacks.remove(name) }
      }
    }

    /** Before API 34, NsdManager resolves one service at a time. */
    @Suppress("DEPRECATION")
    private fun resolveLoop() {
      while (!stopped) {
        val info = try {
          resolveQueue.poll(500, TimeUnit.MILLISECONDS) ?: continue
        } catch (_: InterruptedException) {
          return
        }
        val done = LinkedBlockingQueue<Unit>()
        nsd.resolveService(info, object : NsdManager.ResolveListener {
          override fun onResolveFailed(info: NsdServiceInfo, code: Int) {
            done.offer(Unit)
          }
          override fun onServiceResolved(resolved: NsdServiceInfo) {
            resolved.host?.let { found(info.serviceName, listOf(it), resolved.port) }
            done.offer(Unit)
          }
        })
        try {
          done.poll(TIMEOUT_MS.toLong(), TimeUnit.MILLISECONDS)
        } catch (_: InterruptedException) {
          return
        }
      }
    }

    private fun evictedNow(name: String): Boolean {
      val until = evicted[name] ?: return false
      if (System.currentTimeMillis() < until) return true
      evicted.remove(name)
      return false
    }

    private fun found(name: String, hosts: List<InetAddress>, port: Int) {
      if (stopped || port <= 0 || evictedNow(name)) return
      val addresses = hosts
        .filter { localAddress(it, inbound = false) }
        .sortedWith(compareBy({ it !is Inet4Address }, { it.hostAddress }))
        .take(ADDRESSES_PER_PEER)
        .map { InetSocketAddress(it, port) }
      if (addresses.isEmpty()) return
      val added = synchronized(neighbors) {
        if (!neighbors.containsKey(name) && neighbors.size >= MAX_NEIGHBORS) return
        neighbors.put(name, addresses) == null
      }
      if (added) wake()
    }

    private fun acceptLoop(socket: ServerSocket) {
      while (!stopped) {
        val peer = try {
          socket.accept()
        } catch (_: IOException) {
          if (stopped) return
          unavailable = true
          try {
            Thread.sleep(500)
          } catch (_: InterruptedException) {
            return
          }
          continue
        }
        if (!localAddress(peer.inetAddress, inbound = true) || inbound.get() >= MAX_INBOUND) {
          runCatching { peer.close() }
          continue
        }
        val session = try {
          core.syncRespond()
        } catch (_: Exception) {
          runCatching { peer.close() }
          continue
        }
        inbound.incrementAndGet()
        try {
          workers.execute {
            try {
              exchange(peer, session, firstReads = true)
            } finally {
              inbound.decrementAndGet()
            }
          }
        } catch (_: Exception) {
          inbound.decrementAndGet()
          session.destroy()
          runCatching { peer.close() }
        }
      }
    }

    private fun tickLoop() {
      var cursor = 0
      while (!stopped) {
        cursor = round(cursor)
        try {
          wakeups.poll(TICK_MS, TimeUnit.MILLISECONDS)
          wakeups.clear()
        } catch (_: InterruptedException) {
          return
        }
      }
    }

    /** Starts exchanges with up to 8 neighbours, round robin, without waiting for them. */
    private fun round(start: Int): Int {
      val all = synchronized(neighbors) { neighbors.entries.map { it.key to it.value } }
      if (all.isEmpty()) return 0
      val count = minOf(all.size, PEERS_PER_ROUND)
      for (i in 0 until count) {
        val (name, addresses) = all[(start + i) % all.size]
        if (!busy.add(name)) continue
        val started = runCatching {
          workers.execute {
            try {
              val ok = initiate(name, addresses)
              if (!stopped) settle(name, ok)
            } finally {
              busy.remove(name)
            }
          }
        }
        if (started.isFailure) busy.remove(name)
      }
      return (start + count) % all.size
    }

    /** Three failed exchanges in a row drop a neighbour and ignore its name for 10 minutes. */
    private fun settle(name: String, ok: Boolean) {
      if (ok) {
        failures.remove(name)
        return
      }
      val count = (failures[name] ?: 0) + 1
      if (count < MAX_FAILURES) {
        failures[name] = count
        return
      }
      failures.remove(name)
      neighbors.remove(name)
      evicted[name] = System.currentTimeMillis() + EVICT_MS
    }

    private fun initiate(name: String, addresses: List<InetSocketAddress>): Boolean {
      for (address in addresses) {
        if (stopped) return false
        val socket = Socket()
        try {
          socket.connect(address, TIMEOUT_MS)
        } catch (_: IOException) {
          runCatching { socket.close() }
          continue
        }
        val session = try {
          core.syncInitiate(name)
        } catch (_: Exception) {
          runCatching { socket.close() }
          return true // locked meanwhile: not the peer's fault
        }
        if (exchange(socket, session, firstReads = false)) return true
      }
      return false
    }

    /** Runs one exchange to its end, as keyshoal-net's `drive` does. */
    private fun exchange(socket: Socket, session: SyncSession, firstReads: Boolean): Boolean {
      sockets.add(socket)
      // A whole exchange gets 30 s, so a peer cannot hold it by trickling bytes.
      val deadline = runCatching {
        deadlines.schedule({ runCatching { socket.close() } }, EXCHANGE_MS, TimeUnit.MILLISECONDS)
      }.getOrNull()
      return try {
        socket.soTimeout = TIMEOUT_MS
        socket.tcpNoDelay = true
        val input = DataInputStream(socket.getInputStream().buffered())
        val output = DataOutputStream(socket.getOutputStream().buffered())
        var readNext = firstReads
        while (!session.isFinished() || readNext) {
          if (readNext) session.receive(readFrame(input, session.maxIncoming()))
          while (true) {
            val packet = session.nextPacket() ?: break
            output.writeInt(packet.size)
            output.write(packet)
          }
          output.flush()
          readNext = !session.isFinished()
        }
        true
      } catch (_: Exception) {
        false
      } finally {
        deadline?.cancel(false)
        sockets.remove(socket)
        runCatching { socket.close() }
        session.destroy()
      }
    }
  }
}

private fun readFrame(input: DataInputStream, limit: ULong): ByteArray {
  val length = input.readInt().toUInt().toULong()
  if (length < MIN_FRAME.toULong() || length > limit) throw IOException("Invalid peer frame.")
  val packet = ByteArray(length.toInt())
  input.readFully(packet)
  return packet
}

/**
 * docs/spec.md's local-address rule: IPv4 10/8, 127/8, 172.16/12, 192.168/16
 * and 169.254/16; IPv6 loopback, fc00::/7 and fe80::/10 (an outgoing
 * link-local address needs a scope); IPv4-mapped addresses as IPv4.
 */
internal fun localAddress(address: InetAddress, inbound: Boolean): Boolean {
  val bytes = address.address
  if (address is Inet4Address || bytes.size == 4) return localV4(bytes)
  val b = bytes.map { it.toInt() and 0xff }
  val mapped = (0 until 10).all { b[it] == 0 } && b[10] == 0xff && b[11] == 0xff
  if (mapped) return localV4(bytes.copyOfRange(12, 16))
  val loopback = (0 until 15).all { b[it] == 0 } && b[15] == 1
  val uniqueLocal = (b[0] and 0xfe) == 0xfc
  val linkLocal = b[0] == 0xfe && (b[1] and 0xc0) == 0x80
  val scoped = (address as? Inet6Address)?.let { it.scopeId != 0 || it.scopedInterface != null } ?: false
  return loopback || uniqueLocal || (linkLocal && (inbound || scoped))
}

private fun localV4(bytes: ByteArray): Boolean {
  val a = bytes[0].toInt() and 0xff
  val b = bytes[1].toInt() and 0xff
  return a == 10 || a == 127 || (a == 172 && b in 16..31) || (a == 192 && b == 168) || (a == 169 && b == 254)
}
