# Keyshoal security and peer replication

Keyshoal protects a closed vault copied from disk and authenticates data exchanged on an untrusted LAN. It does not protect secrets from a compromised operating system, browser, or unlocked app. The application and protocol have not been independently audited.

Every app (GTK on Ubuntu, WinUI on Windows, Expo on iOS and Android) uses the Rust core, format v3, described below and, byte for byte, in [spec.md](spec.md). The Electron app and the JavaScript core (formats v1 and v2) that came before are removed; v3 does not read or sync with them. On first start, the iPhone app deletes the Keychain items and the `mobile.vault` file that the JavaScript-core preview left. On desktops, an old vault's `logins.vault` and `logins.keys` stay untouched in the vault folder; the v3 apps never read them.

## Chrome boundary

The Manifest V3 extension uses `activeTab`, `scripting`, `nativeMessaging`, `tabs` and `storage`, host access to every HTTPS site, and no browser password cache. The host access and a content script in the top frame of every HTTPS page exist only for the in-page icon (below); Chrome warns that the extension can read and change your data on all websites, and you can limit its site access in Chrome. `tabs` lets its background worker read the active tab's address to show on the toolbar badge how many logins the vault has for that exact HTTPS origin: each origin you open is sent to the local desktop app, which answers with a count and keeps nothing. Chrome warns that this permission can read your browsing history. Chrome starts the native host only for the extension ID in the locally installed host manifest. That ID is fixed by the public key in the extension's manifest, so the Linux package and the Windows app register the host themselves. A fixed ID is no easier to imitate than the path-based one it replaced: either way, loading a look-alike unpacked extension takes the same user turning on Developer mode, which is same-user malware, outside the trust model below.

The host is `keyshoal-chrome-host` (`crates/keyshoal-chrome-host`), one small Rust program for Linux and Windows. It relays one framed request to the running app and the reply back, and never parses, logs or keeps either; it reads no vault file. Its protocol, limits and checks are in [spec.md](spec.md), “Chrome native-messaging relay”. Its only `unsafe` code is the Win32 calls in `src/windows/sys.rs`; the rest, and the whole Linux build, has `#![forbid(unsafe_code)]`.

- **Linux.** The GTK app listens on `$XDG_RUNTIME_DIR/keyshoal/host.sock`, in a folder it makes `0700`, with the socket `0600`, and serves only clients whose `SO_PEERCRED` user is its own. The relay in turn connects only when that folder is private to its user, and only to a server running as its user.
- **Windows.** While the WinUI app runs, it starts the relay program as a named-pipe broker. The pipe is restricted to the user's SID by its DACL, refuses remote clients, and is the first and only instance of its name, so another program cannot hold it first. The broker serves only clients in its own session and exits with the app. The relay opens the pipe at identification level only and checks that the broker runs as the same user in the same session.
- Both hops have size limits (4096-byte requests, 512 KiB replies) and timeouts, so a stuck or hostile peer cannot hold the relay.

The app answers with the core's fill rules (spec.md, “Chrome fill rules”). Every action starts with the user's click in the real popup, which is Chrome's own UI that a page cannot script or click; nothing fills or submits when a page loads. Fill works only for an exact HTTPS match, stays bound to the original top-frame document, checks origin and form targets again, and declines conflicts. Browsers and pages receiving a filled password can read it. Active same-user malware and a compromised Chrome or same-origin site are outside the trust model.

**Browser writes.** The popup can add a login: on a sign-up form the app generates the password, saves the login, and only then hands the password to the page; a login typed on a sign-in form can be saved too. It can change a login's password: on a change-password form the app generates and saves the new password before the page gets it, and a new password typed on a sign-in form can replace the saved one. It can also store a login's form memory (the field and button attributes, never values), which syncs with the vault. It cannot delete a login or change its title, username or website. A page cannot start a write; a fake form can only touch logins of its own origin. The app refuses a second login with the same username for one origin, caps writes at 10 new logins, 10 password changes (3 per login) and 30 form changes in 10 minutes, and shows a notice for every login Chrome adds or changes. The vault setting **Let Chrome save logins** turns all of this off. Malware running as the user could add or change logins through the relay; it could already read every password through `fill`.

**In-page icon.** On a sign-up form (spec.md, “Sign-up form”), a content script puts a Keyshoal icon in the password fields, in a closed shadow root. It sends nothing to the app and reads no password. Only a trusted click on the icon opens the Keyshoal menu: an extension page in an iframe that the page cannot read, type into or click. The click records one job for that tab's document in the worker's session storage; the first menu frame in the tab claims it, and only that menu can use it, once, within two minutes. The menu takes a click only after Chrome's visibility check (IntersectionObserver v2) has reported it fully visible for half a second, and closes when the page scrolls or resizes, so a page cannot fade it, cover it with an element that takes clicks, or slide it under the pointer. The worker then checks that the same document still shows a sign-up form, has the app generate and save the login, and only then fills that form; it never submits. Limits: a page can see that the icon is there, so it can tell that you use Keyshoal; it can hide the icon or draw a fake one, but a fake cannot reach the vault, and Keyshoal never asks for the passphrase in the browser; it can load the menu itself, but that menu gets a job only after your click on the icon and has the same checks; and Chrome's visibility check does not see an overlay that lets clicks through (`pointer-events: none`), so a page could dress the menu up as something else. Whatever a page tricks you into, the worst result is a new login for that same site, with a random password filled into its form, the app's usual notice and its write limits; no saved password leaves the vault. Saved logins are still filled only from the popup.

**Your identity.** The vault can hold the owner's first name, last name and email (a synced vault setting, sealed like the others). The relay gives it only to the `identity` request, and the popup asks for it only when the page has a form for a name or email, or a sign-up form, so opening the popup on such a page shows the identity to the extension. Only a click on *Fill name and email*, or *Create, save and fill* on a sign-up form, puts it into the page, and then only into empty fields of one same-origin form that are visible, at least 4×4 pixels and on the page: a hidden or off-page field, a field marked as a phone, address or payment field, and a sign-in form are left out. With two such forms, only the one with the focused field is filled. It never submits. A page that is filled can read the values, as with any form. The badge's `known` request never mentions the identity, and the in-page parts of the extension never request it.

**Password history.** Every login keeps the last 5 passwords it replaced, inside its sealed password box, so a change from Chrome, an edit in the app, or a conflict resolution never loses the password a site still expects. The history syncs with the login and survives rotation. It is as secret as the password: the apps open it only when you reveal or copy one.

**Automatic submit.** *Sign in* fills and then submits the form, so the password reaches the site before the user sees the filled form. It submits only when the page matches the remembered form, including its button, or when the fill rules found the form and it has exactly one submit button; a form that changed is filled but not submitted, and *Fill only* never submits. Sign-up forms are never submitted. Exact-origin matching still keeps a look-alike domain from getting the login.

## The v3 Rust core

`crates/keyshoal-core` is used by every native app through `crates/keyshoal-ffi`.

**Key hierarchy**
- A vault has a random 32-byte root key, made once.
- HKDF-SHA-256, salted with the vault ID, derives separate catalogue, password, event, store, sync and setting keys from the root key.
- Nothing is derived from the passphrase or the recovery key, so a passphrase change does not re-encrypt anything.

**Device key file**
- Each device keeps `keyshoal-v3.keys` (`KSKEYS03`, 224 bytes). It is never synced as a file.
- It seals the root key twice: under `HKDF(Argon2id(NFC passphrase, salt), vault ID)` (64 MiB, 3 passes, 4 lanes), and under `HKDF(recovery key, vault ID)`.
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
- Each login is a record with its own change graph: an edit names the versions it replaces, two unseen edits of one login both stay as a conflict until the user picks one, and a deletion is a tombstone. Autofill never guesses between conflicting passwords.
- Each event names its kind and is authenticated with the event key. The store file is authenticated with the store key.
- Merge is set union, all or nothing. Property tests show that replicas exchanging in any order converge to the union of all changes.
- Listing, merging and sync never open a password box.

**Sync**
- One exchange is three XChaCha20-Poly1305 packets (hello, offer, fill) under the sync key. Each is bound to the vault ID and to a hash of the packets before it, so a packet cannot be replayed into another exchange.
- After one exchange both sides hold the union. Each packet's size is checked before it is decrypted.
- Desktop discovery is DNS-SD `_keyshoal-v3._tcp`, with the address, frame and time limits in spec.md, “LAN transport”. Mobile apps use their own discovery and move the same packets.
- A whole exchange must finish within 30 s. A neighbour that fails 3 exchanges in a row is dropped for 10 minutes. Listening and advertising stop while the vault is locked. Lock drops the keys before the transport stops, and a stopping transport answers nothing.
- This is vault-group authentication without forward secrecy. Any device with the root key is a full member.

**Implementation**
- The code uses RustCrypto (`argon2`, `chacha20poly1305` with XChaCha20-Poly1305, `hkdf`, `hmac`, `sha2`) and OS randomness through `getrandom`.
- MACs, digests and checksums are compared in constant time with `subtle`.
- Keys, passphrases and recovery keys are held in `zeroize`/`secrecy` types that clear on drop, and are built in place without stack copies. They print as `..` in debug output, as do `LoginInput`'s password and the Emergency Kit's recovery key in the FFI records.
- `keyshoal-core` and `keyshoal-net` have `#![forbid(unsafe_code)]`. Apart from the Chrome relay's Win32 calls (above), the UniFFI layer generates the only `unsafe` code.
- A password crosses the FFI boundary only through `reveal` and `fill_answer`, and leaves Rust's control there. The foreign runtime (Swift, Kotlin, C#) does not guarantee erasure.
- Files are written to a new, exclusively created temporary file with a random name, flushed and renamed. They are read without following links, and only as regular files. A change of vault ID goes through a pending key file. A sync step is all or nothing. See spec.md, “Files on a device”.
- Not covered: rollback by replacing both files with older authentic copies, compaction of the journal, and secure erasure of old ciphertext on disk.
