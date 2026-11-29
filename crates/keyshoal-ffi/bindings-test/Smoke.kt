// Proves the generated Kotlin bindings compile and work against the real library.
import java.nio.file.Files
import uniffi.keyshoal_ffi.*

const val PASS = "Fixture passphrase, Kotlin"

fun main() {
    val dir = Files.createTempDirectory("keyshoal").toAbsolutePath().toString()
    check(generatePassword(28u).length == 28)
    val a = Keyshoal("$dir/a")
    check(a.state() == VaultState.NO_VAULT)
    val kit = a.create(PASS, "Kotlin")
    check(kit.groups.size == 14 && kit.qrPayload.startsWith("keyshoal-recovery:"))
    val id = a.save(LoginInput("Kotlin", "https://example.test/x", "user", "secret"), null)
    check(a.reveal(id, null) == "secret")
    val b = Keyshoal("$dir/b")
    b.join(a.setupCode(), PASS)
    val client = b.syncInitiate("a")
    val server = a.syncRespond()
    while (!client.isFinished() || !server.isFinished()) {
        client.nextPacket()?.let { server.receive(it) }
        server.nextPacket()?.let { client.receive(it) }
    }
    check(b.list().single().origin == "https://example.test")
    check(b.syncStatus().mode == SyncMode.SYNCED)
    a.lock()
    try {
        a.unlock("not the fixture passphrase")
        error("unlock with a wrong passphrase succeeded")
    } catch (expected: KeyshoalException.WrongPassphrase) {
    }
    a.unlock(PASS)
    println("Kotlin bindings OK: ${a.list().size} login, core ${coreVersion()}")
}
