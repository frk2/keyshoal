// Proves the generated Swift bindings compile and work against the real library.
import Foundation

let pass = "Fixture passphrase, Swift"
let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString).path

precondition(try generatePassword(length: 28).count == 28)
let a = try Keyshoal(dataDir: dir + "/a")
precondition(a.state() == .noVault)
let kit = try a.create(passphrase: pass, vaultName: "Swift")
precondition(kit.groups.count == 14 && kit.qrPayload.hasPrefix("keyshoal-recovery:"))
let id = try a.save(login: LoginInput(title: "Swift", origin: "https://example.test/x", username: "user", password: "secret"), id: nil)
precondition(try a.reveal(id: id, version: nil) == "secret")
let b = try Keyshoal(dataDir: dir + "/b")
try b.join(setupCode: try a.setupCode(), passphrase: pass)
let client = try b.syncInitiate(peer: "a")
let server = try a.syncRespond()
while !client.isFinished() || !server.isFinished() {
    if let packet = client.nextPacket() { try server.receive(packet: packet) }
    if let packet = server.nextPacket() { try client.receive(packet: packet) }
}
precondition(try b.list().count == 1)
precondition(b.syncStatus().mode == .synced)
a.lock()
do {
    try a.unlock(passphrase: "not the fixture passphrase")
    fatalError("unlock with a wrong passphrase succeeded")
} catch KeyshoalError.WrongPassphrase {
}
try a.unlock(passphrase: pass)
print("Swift bindings OK: \(try a.list().count) login, core \(coreVersion())")
