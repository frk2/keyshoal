# Keyshoal security and peer replication

Keyshoal protects a closed vault copied from disk and authenticates data exchanged on an untrusted LAN. It does not protect secrets from a compromised operating system, browser, or unlocked app. The application and protocol have not been independently audited.

The sections from “Two secrets” to “Chrome boundary” describe the Electron app and the JS core (`packages/vault`, format v1/v2). The native apps use the Rust core (format v3), described in [The v3 Rust core](#the-v3-rust-core) and, byte for byte, in [spec.md](spec.md). The two formats do not sync with each other.

## Two secrets, the device key file, and per-record encryption

- A system CSPRNG generates the 32-byte security key, 16-byte vault ID and 16-byte KDF salt. No device saves the passphrase. The JS-core iPhone preview stored the security key in the device’s unlocked-only Keychain; the iPhone app now uses the Rust core, and deletes that Keychain item. Linux and Windows desktops keep a local key file instead (below).
- Compute `HMAC-SHA-256(key=security key, message=exact UTF-8 passphrase)`. Stretch the result with Argon2id v1.3 using 64 MiB, 3 passes, 4 lanes and a 32-byte result. Fixed format parameters prevent a hostile header from asking for arbitrary KDF resources. HKDF-SHA-256 with the vault ID as salt and `keyshoal/v1/{catalogue,password,file,journal,transport}` as distinct context strings derives separate keys.
- The vault root key is the Argon2id result above, so every replica and the synced journal still depend on both secrets. A copy of `logins.vault` alone needs the passphrase and the security key.
- A desktop also writes a local key file, `logins.keys` (`KSKEYS01`, 216 bytes), beside the vault. It is never synced. After the magic it holds the 16-byte vault ID, a fresh 16-byte salt, and two XChaCha20-Poly1305 boxes that authenticate that 40-byte header and their own context label. The passphrase box seals the root key and the security key under `HKDF-SHA-256(Argon2id(UTF-8 passphrase, salt), vault ID, keyshoal/v1/keyring/passphrase)` with the same Argon2id parameters. The recovery box seals the root key under `HKDF-SHA-256(security key, vault ID, keyshoal/v1/keyring/recovery)`. Nothing in the file is stored in the clear.
- **Trade-off.** With the key file, either secret alone opens that device’s copy. Day-to-day unlock needs only the passphrase, but someone who copies both `logins.vault` and `logins.keys` can guess the passphrase offline at Argon2id cost, and anyone holding the security key (including through a setup code or QR) and both files can open the vault without the passphrase. Keep the passphrase long and the setup code private. Linux keeps both files in a private 0700 directory with 0600 files; Windows uses the protected Local AppData directory.
- **Recovery.** A lost passphrase cannot be replaced in place, because every replica’s keys come from it. Recovery opens this device’s copy with the security key alone, creates a new vault with a new passphrase and a new security key, and moves the current logins into it. Each side of an unresolved conflict becomes its own login. Encrypted history and tombstones are not carried over. Other replicas keep the old vault until they delete it and join the new one. Recovery writes the new key file to a pending name, then the new vault, then moves the key file into place; on the next start a pending key file is kept only if it matches the vault.
- **Deletion.** Deleting the vault from the unlock screen locks it and removes the vault file and key file on that device. Like other file deletion, it does not securely erase the disk blocks.
- One login has separate catalogue and password XChaCha20-Poly1305 boxes. Each uses a fresh random 24-byte nonce and authenticates a context label, vault ID, and record ID. The catalogue contains the title, canonical website origin and username. The password is a distinct encrypted string. Listing, network synchronization, merging, and conflict detection never open a password box. A password is opened only for the user’s explicit reveal, edit, copy, or selected exact-origin autofill.
- Scope and limits remain important. Managed runtimes do not guarantee byte or string erasure from memory. OS clipboard managers, accessibility, memory dumps and screenshots are different trust boundaries. Keep the security key offline and an offline copy of the encrypted journal.

The primitives come from [noble-hashes](https://github.com/paulmillr/noble-hashes) and [noble-ciphers](https://github.com/paulmillr/noble-ciphers). Argon2id follows the memory-constrained profile in [RFC 9106](https://www.rfc-editor.org/rfc/rfc9106#section-4).

## Full replicas and the change graph

Each device durably stores the complete local journal, not just an index or a cache of selected passwords. A newly joined device receives the journal when it first meets any existing replica. No leader tracks a sequence, receipt, authoritative snapshot or primary address. Devices can create, edit, delete, and resolve already-known conflicts without another node.

A replica starts with `KSREPL02`, followed by the 76-byte authenticated empty v1 vault header, a packed change list, and a 32-byte HMAC-SHA-256 over everything that precedes it under the journal key and store context. Integers use unsigned big-endian order. The list begins with a 32-bit count. Each entry is a 32-bit length and a change block. Entries are sorted by their 32-byte SHA-256 IDs.

A change block contains the 16-byte login ID, 16-bit parent count, 32-bit encrypted box length, sorted 32-byte parent IDs, a sealed one-record v1 snapshot (empty for a deletion), and a 32-byte HMAC under the journal key and event context. The ID hashes the entire authenticated block. The v1 snapshot binds its encrypted record to the same vault and login. All parents must exist in the merged set and belong to that login. A record’s current versions are the graph heads. Edits to separate records commute. Two unseen edits of the same record produce two heads. Edit-versus-delete also produces a conflict. Resolving a conflict references **all** reviewed heads and reuses the selected encrypted box or tombstone. Choosing the same result with the same heads produces the same operation. An unseen late edit, or two contrary offline resolutions, can legitimately open a new conflict. Autofill will not guess among conflicting passwords.

All platforms persist the encrypted journal atomically. Linux uses private directories and 0600 data files. Windows uses a protected, current-user and SYSTEM NTFS ACL under Local AppData. The JS-core iPhone preview used an atomic protected file excluded from backup. The preview allows 8 MiB and 8,192 events per vault. It does not compact history or securely erase deleted or superseded ciphertext. Deletion removes a login from the active vault and propagates a tombstone. Historical password boxes stay encrypted for replication. An attacker able to replace files with a previously authentic journal can cause a rollback; rollback-resistant hardware state is not implemented.

## Setup, Bonjour, and missing-block exchange

A QR or setup code transfers the security key and authenticated empty header, never the passphrase or password records. It does not grant vault access without the passphrase. It works without the source online and with any existing replica, rather than enrolling the device with a master. Nothing in the code expires on the network. Dismissing or timing out the displayed QR is only a screen privacy measure. A copied setup code is as sensitive as the security key. In this preview all devices holding the vault factors are members of the same cryptographic trust group. Per-device revocation and recovery from group credential compromise require a new vault and password rotation.

- Peers advertise and browse `_keyshoal-v2._tcp.local.` using Bonjour/mDNS and random per-session service names. No vault ID, login data, or key is advertised. Discovery is a hint, not peer authentication. An unrelated or unauthenticated peer does not count toward the sync indicator. There is no cloud, forwarding, or global discovery service.
- An unlocked peer listens for length-prefixed TCP inventories. The requester sends the sorted hashes it already holds, sealed with XChaCha20-Poly1305 under the transport key in the inventory context. The responder sends only missing binary blocks plus a digest of its current inventory, in a separate authenticated reply context that binds the response to the exact encrypted request. A new random nonce is used every time. Requests cannot mutate the responder’s disk state. Replaying an old request can at most obtain an encrypted reply bound to that old request. Repeating a valid block when merging is idempotent.
- This is rsync-style missing-block exchange using content hashes, not the rsync wire protocol or a rolling checksum over whole files. Both directions use exactly the same inventory-and-pull procedure, so one peer can catch up with another that never knew the original device. The status shows the last observed matching inventory for reachable authenticated peers, not a guarantee about absent peers.
- Wire authentication is vault-group authentication, not separate device identities. The transport is encrypted with the unlocked vault’s symmetric key. It does not use TLS and does not provide forward secrecy against later disclosure of vault factors and a capture of the traffic. Discovery and transport can leak presence, timing and size. DoS, malicious group members, local network isolation and compromised devices are outside the preview’s guarantees. Sync stops on lock or pause.

## Chrome boundary

The Manifest V3 extension uses `activeTab`, `scripting` and `nativeMessaging` with no broad host permission or persistent browser password cache. Chrome permits only the ID in the locally installed native host manifest. The stdio relay never reads a vault file. On Linux it uses a private per-user Unix socket. On Windows the desktop starts a local named-pipe broker restricted to the current user's SID and session. The broker refuses remote clients and a preexisting pipe name, and the relay verifies the broker’s account and session. The broker exits with the desktop. The Windows package hardens Electron’s ASAR loading and checks embedded archive integrity, which does not replace Authenticode signing. The user opens the real popup and selects an exact HTTPS match. Fill stays bound to the original top-frame document, checks origin and form targets again, declines conflicts, and does not submit. Browsers and pages receiving a filled password can read it. Active same-user malware and a compromised Chrome or same-origin site are outside the trust model.

## The v3 Rust core

`crates/keyshoal-core` is used by every native app through `crates/keyshoal-ffi`.

**Key hierarchy**
- A vault has a random 32-byte root key, made once.
- HKDF-SHA-256, salted with the vault ID, derives separate catalogue, password, event, store, sync and setting keys from the root key.
- Nothing is derived from the passphrase or the recovery key, so a passphrase change does not re-encrypt anything.

**Device key file**
- Each device keeps `keyshoal-v3.keys` (`KSKEYS03`, 224 bytes). It is never synced as a file.
- It seals the root key twice: under `HKDF(Argon2id(NFC passphrase, salt), vault ID)`, with the parameters of the JS core, and under `HKDF(recovery key, vault ID)`.
- The passphrase box also carries the recovery key, so an unlocked device can show the Emergency Kit again.
- Unlock asks only for the passphrase, and checks that both boxes hold the same root key.

**Recovery key**
- 256 random bits, shown once in the Emergency Kit as 14 groups of 4 Crockford base32 digits, with a 24-bit checksum that catches typos.
- It opens this device's recovery box and nothing else.
- Forgot passphrase sets a new passphrase on the same vault, so no device rejoins.
- With the key file, either secret alone opens this device's copy. Someone who copies `keyshoal-v3.keys` can guess the passphrase offline at Argon2id cost. Someone who has the recovery key and the key file needs no passphrase. Keep the kit offline and the passphrase long.

**Setup code**
- It carries the vault ID and the passphrase wrap: the root key and recovery key sealed under the passphrase. It never carries the recovery key in the clear.
- A new device asks for the passphrase. A setup code is as sensitive as a key file: guessing the passphrase against it costs one Argon2id run per guess.

**Synced passphrase**
- A passphrase change or a recovery appends an encrypted setting event to the journal, sealed again under a root-derived key.
- Every unlocked device that receives it rewrites its own key file, so the vault keeps one passphrase.
- A copy of the store file alone therefore holds nothing to guess against.
- Concurrent changes resolve the same way everywhere: the latest change time wins, then the greatest event ID. A change made after seeing another always wins.
- A passphrase change does **not** revoke someone who knew the old passphrase and kept a key file or setup code. The root key is the same.
- A device adopts a synced wrap only when it is newer than its own key file's, and only after checking that the wrap opens to this vault's root key and recovery key. The check uses the wrap's KEK, carried inside the encrypted setting; the KEK does not reveal the passphrase. A damaged or foreign passphrase value is skipped and never blocks unlock or recovery. The next change or recovery replaces it.

**Rotation**
- Rotating the recovery key is the revocation step. It makes a new vault ID, root key and recovery key, and moves the current logins.
- Old devices' packets stop authenticating, and they must delete the vault and join again.
- History and tombstones are not carried. Anyone who kept the old vault and an old secret can still read the logins as they were before rotation, so change any password that matters.

**Records and journal**
- Records, the change graph, conflicts and tombstones work as in the JS replica above, in a fresh binary format.
- Each event names its kind and is authenticated with the event key. The store file is authenticated with the store key.
- Merge is set union, all or nothing. Property tests show that replicas exchanging in any order converge to the union of all changes.
- Listing, merging and sync never open a password box.

**Sync**
- One exchange is three XChaCha20-Poly1305 packets (hello, offer, fill) under the sync key. Each is bound to the vault ID and to a hash of the packets before it, so a packet cannot be replayed into another exchange.
- After one exchange both sides hold the union. Each packet's size is checked before it is decrypted.
- Desktop discovery is DNS-SD `_keyshoal-v3._tcp`, with the address, frame and time limits of the JS transport. Mobile apps use their own discovery and move the same packets.
- A whole exchange must finish within 30 s. A neighbour that fails 3 exchanges in a row is dropped for 10 minutes. Listening and advertising stop while the vault is locked. Lock drops the keys before the transport stops, and a stopping transport answers nothing.
- As before, this is vault-group authentication without forward secrecy. Any device with the root key is a full member.

**Implementation**
- The code uses RustCrypto (`argon2`, `chacha20poly1305` with XChaCha20-Poly1305, `hkdf`, `hmac`, `sha2`) and OS randomness through `getrandom`.
- MACs, digests and checksums are compared in constant time with `subtle`.
- Keys, passphrases and recovery keys are held in `zeroize`/`secrecy` types that clear on drop, and are built in place without stack copies. They print as `..` in debug output, as do `LoginInput`'s password and the Emergency Kit's recovery key in the FFI records.
- `keyshoal-core` and `keyshoal-net` have `#![forbid(unsafe_code)]`. The UniFFI layer generates the only `unsafe` code.
- A password crosses the FFI boundary only through `reveal` and `fill_answer`, and leaves Rust's control there. The foreign runtime (Swift, Kotlin, C#) does not guarantee erasure.
- Files are written to a new, exclusively created temporary file with a random name, flushed and renamed. They are read without following links, and only as regular files. A change of vault ID goes through a pending key file. A sync step is all or nothing. See spec.md, “Files on a device”.
- Not covered: rollback by replacing both files with older authentic copies, compaction of the journal, and secure erasure of old ciphertext on disk.
