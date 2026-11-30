package app.keyshoal.nativemodule

import android.content.ClipData
import android.content.ClipDescription
import android.content.BroadcastReceiver
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PersistableBundle
import android.os.SystemClock
import android.view.WindowManager
import expo.modules.kotlin.exception.CodedException
import expo.modules.kotlin.exception.Exceptions
import expo.modules.kotlin.functions.Queues
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import java.io.File
import uniffi.keyshoal_ffi.EmergencyKit
import uniffi.keyshoal_ffi.Identity
import uniffi.keyshoal_ffi.Keyshoal
import uniffi.keyshoal_ffi.KeyshoalException
import uniffi.keyshoal_ffi.LoginInput
import uniffi.keyshoal_ffi.LoginSummary
import uniffi.keyshoal_ffi.SyncMode
import uniffi.keyshoal_ffi.VaultState
import uniffi.keyshoal_ffi.checkRecoveryKey
import uniffi.keyshoal_ffi.checkSetupCode
import uniffi.keyshoal_ffi.coreVersion
import uniffi.keyshoal_ffi.generatePassword

private const val CLEAR_AFTER_MS = 30_000L
private const val IDLE_LOCK_MS = 60 * 60_000L
private const val CHECK_MS = 5_000L
private const val ALLOW_SCREENSHOTS = "app.keyshoal.ALLOW_SCREENSHOTS"

/**
 * The Expo module over keyshoal-ffi. Every call that touches the vault runs
 * off the UI thread; the KDF calls take about a second. Secrets reach
 * JavaScript only through explicit calls (reveal, the Emergency Kit, the
 * setup code). Sync packets never do: [NearbySync] moves them natively.
 */
class KeyshoalNativeModule : Module() {
  private var keyshoal: Keyshoal? = null
  private var nearby: NearbySync? = null
  private val main = Handler(Looper.getMainLooper())
  private var copied: ClipData? = null
  /** When the clip was copied, in elapsedRealtime: it counts time asleep. */
  private var copiedAt = 0L
  private var clipChangedSinceCopy = false
  private var clipListener: ClipboardManager.OnPrimaryClipChangedListener? = null
  /** Set while a print or share screen the app opened is in front: background then stops sync only. */
  @Volatile private var holding = false
  private var holdSince = 0L
  private var screenOff: BroadcastReceiver? = null

  private val context: Context
    get() = appContext.reactContext ?: throw Exceptions.ReactContextLost()

  private val lockOptions
    get() = context.getSharedPreferences("vault-lock", Context.MODE_PRIVATE)

  @Synchronized
  private fun core(): Keyshoal {
    keyshoal?.let { return it }
    val dir = File(context.filesDir, "keyshoal")
    return wrap { Keyshoal(dir.absolutePath) }.also { keyshoal = it }
  }

  /**
   * Set when create or rotate made a new Emergency Kit, cleared when its save
   * check passes: a lock before then must not let the user skip the kit. It
   * holds no secret and sits beside the core's directory, not in it.
   */
  private val kitMarker: File
    get() = File(context.filesDir, "keyshoal-kit-unchecked")

  @Synchronized
  private fun sync(): NearbySync =
    nearby ?: NearbySync(context, core()).also { nearby = it }

  private fun allowScreenshots(): Boolean = try {
    val info = context.packageManager.getApplicationInfo(context.packageName, PackageManager.GET_META_DATA)
    info.metaData?.getBoolean(ALLOW_SCREENSHOTS, false) ?: false
  } catch (_: Exception) {
    false
  }

  private fun protectWindow() {
    if (allowScreenshots()) return
    val activity = appContext.currentActivity ?: return
    activity.runOnUiThread { activity.window.addFlags(WindowManager.LayoutParams.FLAG_SECURE) }
  }

  /**
   * Locks the vault, stops nearby sync and deletes kit PDFs from the cache.
   * Print, share and file screens open over the app in its own task and may
   * show the Emergency Kit: if another app's screen is on top of the task,
   * the whole task is finished so nothing of the kit stays on screen.
   * JavaScript hears `onLock` and clears its screens.
   */
  private fun lockNow() {
    nearby?.stop()
    keyshoal?.lock()
    removeCachedPdfs()
    holding = false
    main.removeCallbacks(holdWatch)
    if (foreignScreenOnTop()) {
      appContext.currentActivity?.let { activity -> activity.runOnUiThread { activity.finishAndRemoveTask() } }
    }
    runCatching { sendEvent("onLock") }
  }

  private fun foreignScreenOnTop(): Boolean = runCatching {
    val manager = context.getSystemService(Context.ACTIVITY_SERVICE) as android.app.ActivityManager
    manager.appTasks.any { task ->
      val top = task.taskInfo?.topActivity
      top != null && top.packageName != context.packageName
    }
  }.getOrDefault(false)

  private fun removeCachedPdfs() {
    runCatching {
      context.cacheDir.walkTopDown().filter { it.isFile && it.name.endsWith(".pdf") }.forEach { it.delete() }
    }
  }

  /** While a sheet is open, the idle limit still applies, counted in real time. */
  private val holdWatch = object : Runnable {
    override fun run() {
      if (!holding || !lockOptions.getBoolean("inactivity", false)) return
      if (SystemClock.elapsedRealtime() - holdSince >= IDLE_LOCK_MS) lockNow() else main.postDelayed(this, CHECK_MS)
    }
  }

  private fun watchScreen() {
    if (screenOff != null) return
    val receiver = object : BroadcastReceiver() {
      override fun onReceive(context: Context, intent: Intent) {
        if (intent.action == Intent.ACTION_SCREEN_OFF && lockOptions.getBoolean("screen", true)) lockNow()
      }
    }
    val filter = IntentFilter(Intent.ACTION_SCREEN_OFF)
    if (Build.VERSION.SDK_INT >= 33) {
      context.registerReceiver(receiver, filter, Context.RECEIVER_NOT_EXPORTED)
    } else {
      context.registerReceiver(receiver, filter)
    }
    screenOff = receiver
  }

  override fun definition() = ModuleDefinition {
    Name("KeyshoalNative")

    Events("onLock")

    // The screen-off trigger applies even with a print or share sheet open.
    OnCreate {
      protectWindow()
      runCatching { watchScreen() }
    }
    OnActivityEntersForeground {
      protectWindow()
      expireClip()
      // Back from the print or share screen: the hold ends here, not when its
      // promise resolves (print resolves as soon as the dialog is asked for).
      if (holding) {
        holding = false
        main.removeCallbacks(holdWatch)
      }
    }
    OnActivityEntersBackground {
      if (!holding && lockOptions.getBoolean("background", false)) lockNow() else nearby?.stop()
    }
    OnDestroy {
      screenOff?.let { runCatching { context.unregisterReceiver(it) } }
      screenOff = null
      nearby?.stop()
      keyshoal?.lock()
    }

    Function("coreVersion") { coreVersion() }
    Function("allowsScreenshots") { allowScreenshots() }
    Function("lockSettings") {
      val options = lockOptions
      mapOf("screen" to options.getBoolean("screen", true),
            "background" to options.getBoolean("background", false),
            "inactivity" to options.getBoolean("inactivity", false))
    }
    Function("setLockSetting") { name: String, enabled: Boolean ->
      if (name in setOf("screen", "background", "inactivity")) {
        lockOptions.edit().putBoolean(name, enabled).apply()
      }
    }

    AsyncFunction("state") { stateName(core().state()) }

    // --- Vault lifecycle ----------------------------------------------------
    AsyncFunction("create") { passphrase: String, vaultName: String ->
      kit(wrap { core().create(passphrase, vaultName) }.also { kitMarker.writeText("1") })
    }
    AsyncFunction("unlock") { passphrase: String -> wrap { core().unlock(passphrase) } }
    AsyncFunction("join") { setupCode: String, passphrase: String ->
      wrap { core().join(setupCode.trim(), passphrase) }
    }
    AsyncFunction("recover") { recoveryKey: String, newPassphrase: String ->
      wrap { core().recover(recoveryKey, newPassphrase) }
      nearby?.wake()
    }
    AsyncFunction("lock") { lockNow() }
    Function("holdLock") { hold: Boolean ->
      holding = hold
      main.removeCallbacks(holdWatch)
      if (hold && lockOptions.getBoolean("inactivity", false)) {
        holdSince = SystemClock.elapsedRealtime()
        main.postDelayed(holdWatch, CHECK_MS)
      }
    }
    AsyncFunction("deleteVault") {
      nearby?.stop()
      wrap { core().deleteVault() }
      kitMarker.delete()
    }
    AsyncFunction("kitPending") { kitMarker.exists() }
    AsyncFunction("kitChecked") { kitMarker.delete() }
    AsyncFunction("changePassphrase") { current: String, next: String ->
      wrap { core().changePassphrase(current, next) }
      nearby?.wake()
    }
    AsyncFunction("rotateRecoveryKey") { passphrase: String ->
      val result = wrap { core().rotateRecoveryKey(passphrase) }
      kitMarker.writeText("1")
      mapOf("moved" to result.moved.toInt(), "kit" to kit(result.kit))
    }

    // --- Emergency Kit and setup codes --------------------------------------
    AsyncFunction("emergencyKit") { kit(wrap { core().emergencyKit() }) }
    AsyncFunction("kitCheckPositions") { wrap { core().kitCheckPositions() }.map { it.toInt() } }
    AsyncFunction("checkKitGroups") { positions: List<Int>, typed: List<String> ->
      wrap { core().checkKitGroups(positions.map { it.toUInt() }, typed) }
    }
    AsyncFunction("setupCode") { wrap { core().setupCode() } }
    AsyncFunction("checkSetupCode") { code: String -> wrap { checkSetupCode(code.trim()) } }
    AsyncFunction("checkRecoveryKey") { text: String -> wrap { checkRecoveryKey(text) } }
    AsyncFunction("passphraseStatus") {
      val status = wrap { core().passphraseStatus() }
      mapOf(
        "changedAtMs" to status.changedAtMs.toDouble(),
        "supersededMs" to status.supersededMs.map { it.toDouble() },
        "updatedFromSync" to status.updatedFromSync,
        "invalidChanges" to status.invalidChanges.toInt(),
      )
    }

    // --- The owner's identity: a vault setting that syncs ---------------------
    AsyncFunction("identity") {
      val me = wrap { core().identity() }
      mapOf("givenName" to me.givenName, "familyName" to me.familyName, "email" to me.email)
    }
    AsyncFunction("setIdentity") { me: Map<String, String> ->
      val identity = Identity(
        givenName = me["givenName"] ?: "",
        familyName = me["familyName"] ?: "",
        email = me["email"] ?: "",
      )
      wrap { core().setIdentity(identity) }
      nearby?.wake()
    }

    // --- Logins -------------------------------------------------------------
    AsyncFunction("list") { wrap { core().list() }.map(::summary) }
    AsyncFunction("search") { query: String -> wrap { core().search(query) }.map(::summary) }
    AsyncFunction("versions") { id: String ->
      wrap { core().versions(id) }.map {
        mapOf(
          "version" to it.version, "deleted" to it.deleted, "title" to it.title,
          "origin" to it.origin, "username" to it.username,
        )
      }
    }
    AsyncFunction("reveal") { id: String, version: String? -> wrap { core().reveal(id, version) } }
    // Send only dates on screen load, and only the chosen password on demand.
    AsyncFunction("passwordHistoryDates") { id: String, version: String ->
      wrap { core().passwordHistory(id, version) }.map { it.replacedAtMs.toDouble() }
    }
    AsyncFunction("previousPassword") { id: String, version: String, index: Int ->
      wrap { core().passwordHistory(id, version) }.getOrNull(index)?.password
        ?: throw CoreException("NOT_FOUND", "That password is no longer in the history.")
    }
    AsyncFunction("save") { login: Map<String, String>, id: String? ->
      val input = LoginInput(
        title = login["title"] ?: "",
        origin = login["origin"] ?: "",
        username = login["username"] ?: "",
        password = login["password"] ?: "",
      )
      wrap { core().save(input, id) }.also { nearby?.wake() }
    }
    AsyncFunction("deleteLogin") { id: String ->
      wrap { core().deleteLogin(id) }
      nearby?.wake()
    }
    AsyncFunction("resolveConflict") { id: String, version: String, stamp: String ->
      wrap { core().resolveConflict(id, version, stamp) }
      nearby?.wake()
    }
    AsyncFunction("generatePassword") { length: Int -> wrap { generatePassword(length.toUInt()) } }

    // --- Nearby sync ----------------------------------------------------------
    AsyncFunction("syncStart") { sync().start() }
    AsyncFunction("syncStop") { nearby?.stop() }
    AsyncFunction("syncNow") { nearby?.wake() }
    AsyncFunction("syncStatus") {
      val status = core().syncStatus()
      val transport = nearby?.snapshot() ?: NearbySync.Snapshot(false, false, 0)
      val mode = when {
        status.mode == SyncMode.PAUSED -> "paused"
        !transport.running -> "stopped"
        transport.unavailable -> "unavailable"
        else -> status.mode.name.lowercase()
      }
      mapOf(
        "mode" to mode,
        "peers" to status.peers.toInt(),
        "matched" to status.matched.toInt(),
        "lastSyncMs" to status.lastSyncMs?.toDouble(),
        "revision" to status.revision.toDouble(),
        "running" to transport.running,
        "neighbors" to transport.neighbors,
      )
    }

    // --- Device helpers --------------------------------------------------------
    AsyncFunction("copy") { text: String -> copy(text) }.runOnQueue(Queues.MAIN)
    AsyncFunction("writeCacheFile") { name: String, base64: String ->
      val dir = File(context.cacheDir, "kit").apply { mkdirs() }
      val file = File(dir, File(name).name)
      file.writeBytes(android.util.Base64.decode(base64, android.util.Base64.DEFAULT))
      Uri.fromFile(file).toString()
    }
    AsyncFunction("removeCacheFile") { uri: String -> removeCacheFile(uri) }
    AsyncFunction("removeKitFiles") { removeCachedPdfs() }
  }

  /** Copies a secret, marked sensitive, and clears it after 30 s unless something else was copied. */
  private fun copy(text: String) {
    val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
    val clip = ClipData.newPlainText("Keyshoal", text)
    clip.description.extras = PersistableBundle().apply {
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true)
      } else {
        putBoolean("android.content.extra.IS_SENSITIVE", true)
      }
    }
    clipListener?.let { clipboard.removePrimaryClipChangedListener(it) }
    clipboard.setPrimaryClip(clip)
    copied = clip
    copiedAt = SystemClock.elapsedRealtime()
    clipChangedSinceCopy = false
    // Registered after our own change, so it fires only for later copies.
    val listener = ClipboardManager.OnPrimaryClipChangedListener { clipChangedSinceCopy = true }
    main.post { clipboard.addPrimaryClipChangedListener(listener) }
    clipListener = listener
    main.removeCallbacks(clipWatch)
    main.postDelayed(clipWatch, CHECK_MS)
  }

  /** Checks in real time (elapsedRealtime counts sleep), so time asleep counts toward the 30 s. */
  private val clipWatch = object : Runnable {
    override fun run() {
      if (copied == null) return
      if (!expireClip()) main.postDelayed(this, CHECK_MS)
    }
  }

  /** Clears our clip once it is 30 s old, unless something else was copied since. True when done. */
  private fun expireClip(): Boolean {
    val clip = copied ?: return true
    if (SystemClock.elapsedRealtime() - copiedAt < CLEAR_AFTER_MS) return false
    val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
    clipListener?.let { clipboard.removePrimaryClipChangedListener(it) }
    clipListener = null
    if (copied === clip && !clipChangedSinceCopy) {
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
        clipboard.clearPrimaryClip()
      } else {
        clipboard.setPrimaryClip(ClipData.newPlainText("", ""))
      }
    }
    copied = null
    return true
  }

  /** Deletes a file that expo-print wrote into this app's cache, such as a kit PDF. */
  private fun removeCacheFile(uri: String) {
    val path = Uri.parse(uri).path ?: return
    val file = File(path).canonicalFile
    val cache = context.cacheDir.canonicalFile
    if (file.path.startsWith(cache.path + File.separator) && file.isFile) file.delete()
  }
}

private fun stateName(state: VaultState) = when (state) {
  VaultState.NO_VAULT -> "noVault"
  VaultState.LOCKED -> "locked"
  VaultState.UNLOCKED -> "unlocked"
}

private fun kit(kit: EmergencyKit) = mapOf(
  "vaultName" to kit.vaultName,
  "createdAtMs" to kit.createdAtMs.toDouble(),
  "recoveryKey" to kit.recoveryKey,
  "groups" to kit.groups,
  "qrPayload" to kit.qrPayload,
)

private fun summary(login: LoginSummary) = mapOf(
  "id" to login.id,
  "title" to login.title,
  "origin" to login.origin,
  "username" to login.username,
  "conflict" to login.conflict,
  "stamp" to login.stamp,
)

/** A core error as a coded JS error whose message the app can show as it is. */
private class CoreException(code: String, message: String?) : CodedException(code, message, null)

private inline fun <T> wrap(body: () -> T): T = try {
  body()
} catch (error: KeyshoalException) {
  val code = when (error) {
    is KeyshoalException.Input -> "INPUT"
    is KeyshoalException.WrongPassphrase -> "WRONG_PASSPHRASE"
    is KeyshoalException.WrongRecoveryKey -> "WRONG_RECOVERY_KEY"
    is KeyshoalException.Locked -> "LOCKED"
    is KeyshoalException.NoVault -> "NO_VAULT"
    is KeyshoalException.VaultExists -> "VAULT_EXISTS"
    is KeyshoalException.NotFound -> "NOT_FOUND"
    is KeyshoalException.Conflict -> "CONFLICT"
    is KeyshoalException.Damaged -> "DAMAGED"
    is KeyshoalException.Limit -> "LIMIT"
    is KeyshoalException.Storage -> "STORAGE"
    is KeyshoalException.Sync -> "SYNC"
    is KeyshoalException.Internal -> "INTERNAL"
  }
  throw CoreException(code, error.message)
}
