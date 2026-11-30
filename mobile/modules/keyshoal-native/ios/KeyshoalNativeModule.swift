import ExpoModulesCore
import Foundation
import Security
import UIKit

/// The Expo module over keyshoal-ffi. Vault calls run on one serial queue,
/// off the main thread; the KDF calls take about a second. Secrets reach
/// JavaScript only through explicit calls (reveal, the Emergency Kit, the
/// setup code). Sync packets never do: `NearbySync` moves them natively.
public final class KeyshoalNativeModule: Module {
    private let queue = DispatchQueue(label: "app.keyshoal.core", qos: .userInitiated)
    private var keyshoal: Keyshoal?
    private var nearby: NearbySync?
    private var screenLockObservers: [NSObjectProtocol] = []

    private func lockOption(_ name: String) -> Bool {
        UserDefaults.standard.object(forKey: "vault-lock." + name) as? Bool ?? (name == "screen")
    }

    private func core() throws -> Keyshoal {
        if let keyshoal { return keyshoal }
        let opened = try wrap { try Keyshoal(dataDir: try dataDirectory().path) }
        keyshoal = opened
        return opened
    }

    private func sync() throws -> NearbySync {
        if let nearby { return nearby }
        let made = NearbySync(core: try core())
        nearby = made
        return made
    }

    /// Locks the vault, stops nearby sync, closes any share or print sheet
    /// (they may show the Emergency Kit) and deletes kit PDFs from the cache.
    /// JavaScript hears `onLock` and clears its screens.
    private func lockNow() {
        nearby?.stop()
        keyshoal?.lock()
        removeCachedPdfs()
        DispatchQueue.main.async {
            UIPrintInteractionController.shared.dismiss(animated: false)
            for scene in UIApplication.shared.connectedScenes {
                for window in (scene as? UIWindowScene)?.windows ?? [] {
                    window.rootViewController?.presentedViewController?.dismiss(animated: false)
                }
            }
        }
        sendEvent("onLock")
    }

    public func definition() -> ModuleDefinition {
        Name("KeyshoalNative")

        // The JS-core preview kept a plain security key in the Keychain
        // (expo-secure-store). The core's key file replaces it, and the app
        // keeps nothing in the Keychain, so remove every item it left.
        OnCreate {
            SecItemDelete([kSecClass as String: kSecClassGenericPassword] as CFDictionary)
            // iOS does not expose a direct screen-lock event. Treat a change
            // in protected-data availability as a lock cycle, including when
            // the first notification arrived while the app was suspended.
            self.screenLockObservers = [
                UIApplication.protectedDataWillBecomeUnavailableNotification,
                UIApplication.protectedDataDidBecomeAvailableNotification,
            ].map { name in
                NotificationCenter.default.addObserver(forName: name, object: nil, queue: nil) { [weak self] _ in
                    guard let self, self.lockOption("screen") else { return }
                    self.lockNow()
                }
            }
        }

        Events("onLock")

        // Share and print sheets stay in the app on iOS. When the app does
        // leave the foreground, stop sync even if background lock is off.
        // Not on the serial vault queue: the core locks at once even while a
        // KDF (unlock, create…) runs, and that call then fails with Locked.
        OnAppEntersBackground { [weak self] in
            guard let self else { return }
            if self.lockOption("background") { self.lockNow() }
            else { self.nearby?.stop() }
        }
        OnDestroy { [weak self] in
            guard let self else { return }
            for observer in self.screenLockObservers {
                NotificationCenter.default.removeObserver(observer)
            }
            self.screenLockObservers.removeAll()
            self.lockNow()
        }

        Function("coreVersion") { coreVersion() }
        Function("allowsScreenshots") { allowsScreenshots() }
        Function("lockSettings") {
            ["screen": self.lockOption("screen"),
             "background": self.lockOption("background"),
             "inactivity": self.lockOption("inactivity")]
        }
        Function("setLockSetting") { (name: String, enabled: Bool) in
            guard ["screen", "background", "inactivity"].contains(name) else { return }
            UserDefaults.standard.set(enabled, forKey: "vault-lock." + name)
        }

        AsyncFunction("state") { () throws -> String in
            switch try self.core().state() {
            case .noVault: return "noVault"
            case .locked: return "locked"
            case .unlocked: return "unlocked"
            }
        }.runOnQueue(queue)

        // --- Vault lifecycle ---------------------------------------------
        AsyncFunction("create") { (passphrase: String, vaultName: String) throws -> [String: Any] in
            let kit = try wrap { try self.core().create(passphrase: passphrase, vaultName: vaultName) }
            setKitPending(true)
            return kitRecord(kit)
        }.runOnQueue(queue)
        AsyncFunction("unlock") { (passphrase: String) throws in
            try wrap { try self.core().unlock(passphrase: passphrase) }
        }.runOnQueue(queue)
        AsyncFunction("join") { (setupCode: String, passphrase: String) throws in
            try wrap {
                try self.core().join(setupCode: setupCode.trimmingCharacters(in: .whitespacesAndNewlines),
                                     passphrase: passphrase)
            }
        }.runOnQueue(queue)
        AsyncFunction("recover") { (recoveryKey: String, newPassphrase: String) throws in
            try wrap { try self.core().recover(recoveryKey: recoveryKey, newPassphrase: newPassphrase) }
            self.nearby?.wake()
        }.runOnQueue(queue)
        AsyncFunction("lock") { () -> Void in self.lockNow() }.runOnQueue(DispatchQueue.global(qos: .userInitiated))
        // Android only: there, print and share sheets put the app in the background.
        Function("holdLock") { (_: Bool) in }
        AsyncFunction("deleteVault") { () throws in
            self.nearby?.stop()
            try wrap { try self.core().deleteVault() }
            setKitPending(false)
        }.runOnQueue(queue)
        AsyncFunction("kitPending") { () -> Bool in kitPending() }.runOnQueue(queue)
        AsyncFunction("kitChecked") { () -> Void in setKitPending(false) }.runOnQueue(queue)
        AsyncFunction("changePassphrase") { (current: String, next: String) throws in
            try wrap { try self.core().changePassphrase(current: current, new: next) }
            self.nearby?.wake()
        }.runOnQueue(queue)
        AsyncFunction("rotateRecoveryKey") { (passphrase: String) throws -> [String: Any] in
            let result = try wrap { try self.core().rotateRecoveryKey(passphrase: passphrase) }
            setKitPending(true)
            return ["moved": Int(result.moved), "kit": kitRecord(result.kit)]
        }.runOnQueue(queue)

        // --- Emergency Kit and setup codes --------------------------------
        AsyncFunction("emergencyKit") { () throws -> [String: Any] in
            kitRecord(try wrap { try self.core().emergencyKit() })
        }.runOnQueue(queue)
        AsyncFunction("kitCheckPositions") { () throws -> [Int] in
            try wrap { try self.core().kitCheckPositions() }.map { Int($0) }
        }.runOnQueue(queue)
        AsyncFunction("checkKitGroups") { (positions: [Int], typed: [String]) throws -> Bool in
            try wrap { try self.core().checkKitGroups(positions: positions.map { UInt32($0) }, typed: typed) }
        }.runOnQueue(queue)
        AsyncFunction("setupCode") { () throws -> String in
            try wrap { try self.core().setupCode() }
        }.runOnQueue(queue)
        AsyncFunction("checkSetupCode") { (code: String) throws in
            try wrap { try checkSetupCode(code: code.trimmingCharacters(in: .whitespacesAndNewlines)) }
        }.runOnQueue(queue)
        AsyncFunction("checkRecoveryKey") { (text: String) throws in
            try wrap { try checkRecoveryKey(text: text) }
        }.runOnQueue(queue)
        AsyncFunction("passphraseStatus") { () throws -> [String: Any] in
            let status = try wrap { try self.core().passphraseStatus() }
            return [
                "changedAtMs": Double(status.changedAtMs),
                "supersededMs": status.supersededMs.map { Double($0) },
                "updatedFromSync": status.updatedFromSync,
                "invalidChanges": Int(status.invalidChanges),
            ]
        }.runOnQueue(queue)

        // --- The owner's identity: a vault setting that syncs ----------------
        AsyncFunction("identity") { () throws -> [String: String] in
            let me = try wrap { try self.core().identity() }
            return ["givenName": me.givenName, "familyName": me.familyName, "email": me.email]
        }.runOnQueue(queue)
        AsyncFunction("setIdentity") { (me: [String: String]) throws in
            let identity = Identity(givenName: me["givenName"] ?? "", familyName: me["familyName"] ?? "",
                                    email: me["email"] ?? "")
            try wrap { try self.core().setIdentity(identity: identity) }
            self.nearby?.wake()
        }.runOnQueue(queue)

        // --- Logins -----------------------------------------------------------
        AsyncFunction("list") { () throws -> [[String: Any]] in
            try wrap { try self.core().list() }.map(summaryRecord)
        }.runOnQueue(queue)
        AsyncFunction("search") { (query: String) throws -> [[String: Any]] in
            try wrap { try self.core().search(query: query) }.map(summaryRecord)
        }.runOnQueue(queue)
        AsyncFunction("versions") { (id: String) throws -> [[String: Any]] in
            try wrap { try self.core().versions(id: id) }.map { v -> [String: Any] in
                ["version": v.version, "deleted": v.deleted, "title": v.title,
                 "origin": v.origin, "username": v.username]
            }
        }.runOnQueue(queue)
        AsyncFunction("reveal") { (id: String, version: String?) throws -> String in
            try wrap { try self.core().reveal(id: id, version: version) }
        }.runOnQueue(queue)
        // Send only dates on screen load, and only the chosen password on demand.
        AsyncFunction("passwordHistoryDates") { (id: String, version: String) throws -> [Double] in
            try wrap { try self.core().passwordHistory(id: id, version: version) }
                .map { Double($0.replacedAtMs) }
        }.runOnQueue(queue)
        AsyncFunction("previousPassword") { (id: String, version: String, index: Int) throws -> String in
            let history = try wrap { try self.core().passwordHistory(id: id, version: version) }
            guard history.indices.contains(index) else {
                throw CoreError(code: "NOT_FOUND", description: "That password is no longer in the history.")
            }
            return history[index].password
        }.runOnQueue(queue)
        AsyncFunction("save") { (login: [String: String], id: String?) throws -> String in
            let input = LoginInput(title: login["title"] ?? "", origin: login["origin"] ?? "",
                                   username: login["username"] ?? "", password: login["password"] ?? "")
            let saved = try wrap { try self.core().save(login: input, id: id) }
            self.nearby?.wake()
            return saved
        }.runOnQueue(queue)
        AsyncFunction("deleteLogin") { (id: String) throws in
            try wrap { try self.core().deleteLogin(id: id) }
            self.nearby?.wake()
        }.runOnQueue(queue)
        AsyncFunction("resolveConflict") { (id: String, version: String, stamp: String) throws in
            try wrap { try self.core().resolveConflict(id: id, version: version, stamp: stamp) }
            self.nearby?.wake()
        }.runOnQueue(queue)
        AsyncFunction("generatePassword") { (length: Int) throws -> String in
            try wrap { try generatePassword(length: UInt32(clamping: length)) }
        }.runOnQueue(queue)

        // --- Nearby sync --------------------------------------------------------
        AsyncFunction("syncStart") { () throws in try self.sync().start() }.runOnQueue(queue)
        AsyncFunction("syncStop") { () -> Void in self.nearby?.stop() }.runOnQueue(queue)
        AsyncFunction("syncNow") { () -> Void in self.nearby?.wake() }.runOnQueue(queue)
        AsyncFunction("syncStatus") { () throws -> [String: Any] in
            let status = try self.core().syncStatus()
            let transport = self.nearby?.snapshot() ?? NearbySync.Snapshot(running: false, unavailable: false, neighbors: 0)
            let mode: String
            if status.mode == .paused { mode = "paused" }
            else if !transport.running { mode = "stopped" }
            else if transport.unavailable { mode = "unavailable" }
            else {
                switch status.mode {
                case .synced: mode = "synced"
                case .pending: mode = "pending"
                case .unavailable: mode = "unavailable"
                default: mode = "offline"
                }
            }
            return [
                "mode": mode,
                "peers": Int(status.peers),
                "matched": Int(status.matched),
                "lastSyncMs": status.lastSyncMs.map { Double($0) } ?? NSNull(),
                "revision": Double(status.revision),
                "running": transport.running,
                "neighbors": transport.neighbors,
            ]
        }.runOnQueue(queue)

        // --- Device helpers -------------------------------------------------------
        // Local to this device, and gone after 30 s unless replaced sooner.
        AsyncFunction("copy") { (text: String) -> Void in
            UIPasteboard.general.setItems([["public.utf8-plain-text": text]],
                                          options: [.localOnly: true, .expirationDate: Date().addingTimeInterval(30)])
        }.runOnQueue(.main)
        AsyncFunction("writeCacheFile") { (name: String, base64: String) throws -> String in
            guard let data = Data(base64Encoded: base64),
                  let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first else {
                throw CoreError(code: "INPUT", description: "Keyshoal could not write the file.")
            }
            let dir = caches.appendingPathComponent("kit", isDirectory: true)
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            let file = dir.appendingPathComponent((name as NSString).lastPathComponent)
            try data.write(to: file, options: [.atomic, .completeFileProtection])
            return file.absoluteString
        }
        AsyncFunction("removeKitFiles") { () -> Void in removeCachedPdfs() }
        AsyncFunction("removeCacheFile") { (uri: String) -> Void in
            guard let url = URL(string: uri), url.isFileURL,
                  let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first else { return }
            let file = url.resolvingSymlinksInPath().standardizedFileURL.path
            let root = caches.resolvingSymlinksInPath().standardizedFileURL.path
            if file.hasPrefix(root + "/") { try? FileManager.default.removeItem(atPath: file) }
        }
    }
}

/// Application Support/Keyshoal: complete file protection, excluded from backup.
private func dataDirectory() throws -> URL {
    let fm = FileManager.default
    var directory = try fm.url(for: .applicationSupportDirectory, in: .userDomainMask,
                               appropriateFor: nil, create: true)
        .appendingPathComponent("Keyshoal", isDirectory: true)
    try fm.createDirectory(at: directory, withIntermediateDirectories: true,
                           attributes: [.protectionKey: FileProtectionType.complete])
    try fm.setAttributes([.protectionKey: FileProtectionType.complete], ofItemAtPath: directory.path)
    var resource = URLResourceValues()
    resource.isExcludedFromBackup = true
    try directory.setResourceValues(resource)
    // The JS-core preview kept its vault here; the v3 core never reads it.
    try? fm.removeItem(at: directory.appendingPathComponent("mobile.vault"))
    return directory
}

/// Info.plist's KeyshoalAllowScreenshots is $(KEYSHOAL_ALLOW_SCREENSHOTS): YES
/// only in UI-test builds, empty otherwise.
/// Set when create or rotate made a new Emergency Kit, cleared when its save
/// check passes: a lock before then must not let the user skip the kit. It
/// holds no secret and sits beside the core's directory, not in it.
private func kitMarker() -> URL? {
    try? FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
        .appendingPathComponent("keyshoal-kit-unchecked")
}

private func kitPending() -> Bool {
    guard let marker = kitMarker() else { return false }
    return FileManager.default.fileExists(atPath: marker.path)
}

private func setKitPending(_ pending: Bool) {
    guard let marker = kitMarker() else { return }
    if pending { try? Data("1".utf8).write(to: marker, options: .atomic) }
    else { try? FileManager.default.removeItem(at: marker) }
}

private func allowsScreenshots() -> Bool {
    let value = Bundle.main.object(forInfoDictionaryKey: "KeyshoalAllowScreenshots")
    if let flag = value as? Bool { return flag }
    return (value as? String)?.uppercased() == "YES"
}

private func removeCachedPdfs() {
    let fm = FileManager.default
    guard let caches = fm.urls(for: .cachesDirectory, in: .userDomainMask).first,
          let files = fm.enumerator(at: caches, includingPropertiesForKeys: nil) else { return }
    for case let file as URL in files where file.pathExtension.lowercased() == "pdf" {
        try? fm.removeItem(at: file)
    }
}

private func kitRecord(_ kit: EmergencyKit) -> [String: Any] {
    ["vaultName": kit.vaultName, "createdAtMs": Double(kit.createdAtMs),
     "recoveryKey": kit.recoveryKey, "groups": kit.groups, "qrPayload": kit.qrPayload]
}

private func summaryRecord(_ login: LoginSummary) -> [String: Any] {
    ["id": login.id, "title": login.title, "origin": login.origin,
     "username": login.username, "conflict": login.conflict, "stamp": login.stamp]
}

/// A core error as a coded JS error whose message the app can show as it is.
struct CoreError: CodedError, LocalizedError {
    let code: String
    let description: String
    // Expo passes localizedDescription to JavaScript as the message.
    var errorDescription: String? { description }
}

func wrap<T>(_ body: () throws -> T) throws -> T {
    do {
        return try body()
    } catch let error as KeyshoalError {
        switch error {
        case .Input(let message): throw CoreError(code: "INPUT", description: message)
        case .WrongPassphrase(let message): throw CoreError(code: "WRONG_PASSPHRASE", description: message)
        case .WrongRecoveryKey(let message): throw CoreError(code: "WRONG_RECOVERY_KEY", description: message)
        case .Locked(let message): throw CoreError(code: "LOCKED", description: message)
        case .NoVault(let message): throw CoreError(code: "NO_VAULT", description: message)
        case .VaultExists(let message): throw CoreError(code: "VAULT_EXISTS", description: message)
        case .NotFound(let message): throw CoreError(code: "NOT_FOUND", description: message)
        case .Conflict(let message): throw CoreError(code: "CONFLICT", description: message)
        case .Damaged(let message): throw CoreError(code: "DAMAGED", description: message)
        case .Limit(let message): throw CoreError(code: "LIMIT", description: message)
        case .Storage(let message): throw CoreError(code: "STORAGE", description: message)
        case .Sync(let message): throw CoreError(code: "SYNC", description: message)
        case .Internal(let message): throw CoreError(code: "INTERNAL", description: message)
        }
    }
}
