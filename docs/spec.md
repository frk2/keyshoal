# Keyshoal v3 format and protocol

This is the on-disk format, key hierarchy and sync protocol of the Rust core
(`crates/keyshoal-core`). Every native app (GTK on Ubuntu, WinUI on Windows,
Expo on iOS and Android) uses it through `crates/keyshoal-ffi`. Version 3 is a
fresh format: it shares no bytes with the v1/v2 formats of the retired
JavaScript core and Electron app, and does not sync with them.

The test vectors at the end are checked by `crates/keyshoal-core/tests/vectors.rs`,
which fails if any value here differs from what the code computes. A second,
independent implementation in JavaScript
(`scripts/check-rust-vectors.mjs`, using `@noble/hashes` and `@noble/ciphers`)
recomputes them from this document.

## Notation

- `‖` is concatenation. Integers are unsigned big-endian: `u16`, `u32`, `u64`.
- `L(name)` is the ASCII string `keyshoal/v3/` followed by `name`, for
  example `L("event")` = `keyshoal/v3/event`. Every context string, AEAD
  associated data and MAC input starts with one, so no two uses share inputs.
- `HKDF(ikm, salt, info)` is HKDF-SHA-256 with a 32-byte output.
- `HMAC(key, msg)` is HMAC-SHA-256. `SHA256(msg)` is SHA-256.
- `Seal(key, aad, msg)` is `nonce ‖ XChaCha20-Poly1305(key, nonce, aad, msg)`
  with a fresh 24-byte random nonce; the output is 40 bytes longer than `msg`.
- `Argon2id(password, salt)` is Argon2id v1.3 with m = 65 536 KiB (64 MiB),
  t = 3, p = 4 and a 32-byte output. The parameters are fixed by the format;
  no file or packet chooses them.
- Random bytes come from the OS CSPRNG (`getrandom`).
- All MAC, tag, digest and checksum comparisons are constant time.
- Crockford base32 uses the digits `0123456789ABCDEFGHJKMNPQRSTVWXYZ`, most
  significant bit first; the last digit is padded with zero bits, which a
  decoder must check. A decoder ignores case, spaces, tabs, newlines and
  dashes, and reads `O` as `0` and `I` or `L` as `1`.

### Why these KDF parameters

They are the retired JavaScript core's parameters, the second recommended option of
[RFC 9106 §4](https://www.rfc-editor.org/rfc/rfc9106#section-4) (64 MiB,
3 passes). 64 MiB fits the memory an iOS or Android app can use in the
foreground, and one run takes about 0.2–1 s on current phones and laptops.
Unlock runs Argon2id once. Create, join, forgot passphrase and change
passphrase run it two or three times. There was no reason to change them.

## Key hierarchy

```
                     recovery key RK₂ (256 bits, Emergency Kit)
                               │ HKDF(RK₂, vault ID, L("wrap/recovery"))
                               ▼
passphrase ─NFC─► Argon2id(·, salt) ─HKDF─► passphrase KEK      recovery KEK
                                              │                       │
                                   Seal(root ‖ RK₂)             Seal(root)
                                     = passphrase wrap           = recovery box
                                     (syncs; in setup codes)     (this device only)
                                              ▼                       ▼
                                  root key (32 random bytes, made once per vault)
                                              │ HKDF(root, vault ID, L("key/<name>"))
              ┌──────────┬──────────┬────────┼────────┬──────────┐
          catalogue   password    event    store     sync     setting
```

- **Root key**: 32 random bytes made when the vault is created. Every vault
  key comes from it. Nothing comes from the passphrase or the recovery key,
  so a passphrase change does not re-encrypt anything.
- **Vault ID**: 16 random bytes made with the root key. It is the HKDF salt
  of every key and is bound into every box and packet.
- **Vault keys**: `K_name = HKDF(root, vault ID, L("key/" + name))` for
  `catalogue`, `password`, `event`, `store`, `sync` and `setting`.
- **Recovery key**: 32 random bytes made with the vault, shown once in the
  Emergency Kit. It opens this device's recovery box, and only that.
- **Passphrase**: normalized to Unicode NFC, then UTF-8. A new passphrase
  needs at least 10 Unicode scalar values after NFC; any passphrase is at most
  1024. NFC makes the same words typed on different keyboards give the same
  bytes; the retired JavaScript core used the exact string instead.

## Recovery key format

```
payload  = RK₂ (32 bytes) ‖ SHA256(L("recovery-key/check") ‖ RK₂)[0..3]   (35 bytes)
digits   = base32(payload)                                               (56 digits)
shown as = 14 groups of 4 digits joined by "-"                           (XXXX-XXXX-…)
QR       = "keyshoal-recovery:" ‖ digits
```

A parser also accepts the QR form, with the prefix in any case. The 24-bit
checksum catches a mistyped key: any wrong key passes with probability 2⁻²⁴.
The tests check every one of the 56 × 31 single-digit substitutions of a
key, and a swap of two adjacent digits. The mockup showed 13 groups. That
holds 260 bits, which leaves only 4 bits for a checksum, so the kit has 14.

**Save check.** Before setup finishes, the app asks for two groups at
distinct random positions (0–13, drawn without modulo bias). Both must match
after normalization.

## Passphrase wrap

```
wrap      = changed_at_ms (u64) ‖ salt (16) ‖ pass box (104)              (128 bytes)
KEK_p     = HKDF(Argon2id(passphrase, salt), vault ID, L("wrap/passphrase"))
pass box  = Seal(KEK_p, L("wrap/passphrase") ‖ vault ID ‖ changed_at_ms ‖ salt, root ‖ RK₂)
```

`changed_at_ms` is when this passphrase was set, in Unix milliseconds. It is
authenticated by the box and orders concurrent changes (below). The box
carries the recovery key so an unlocked device can show the Emergency Kit
again.

## Device key file

`keyshoal-v3.keys`, 224 bytes, never synced as a file:

```
"KSKEYS03" (8) ‖ vault ID (16) ‖ wrap (128) ‖ recovery box (72)
KEK_r        = HKDF(RK₂, vault ID, L("wrap/recovery"))
recovery box = Seal(KEK_r, L("wrap/recovery") ‖ vault ID, root)
```

The vault ID is authenticated by both boxes. A reader checks the magic and
the size, and that the vault ID equals the store file's.

- **Unlock** opens the passphrase box with the passphrase. A wrong passphrase
  fails authentication. Unlock then opens the recovery box with the recovery
  key it found there and checks that both boxes hold the same root key.
  Finally it opens the store with the root key.
- **Forgot passphrase** opens the recovery box with the recovery key the user
  types. It then makes a new wrap with the new passphrase, records it as a
  passphrase change (below) and rewrites the key file. It stays the same
  vault, and no device rejoins. It needs this device's key file: a device that
  has only a vault file cannot recover.
- **Join** writes a new key file. It copies the wrap from the setup code and
  seals a fresh recovery box with the recovery key it unwrapped.

## Setup code

```
body = vault ID (16) ‖ wrap (128)
code = "keyshoal-v3:" ‖ base32(body ‖ SHA256(L("setup/check") ‖ body)[0..4])   (12 + 237 characters)
```

A setup code never holds the recovery key in the clear. The new device asks
for the passphrase, opens the wrap and writes its own key file. The
passphrase box also gives it every vault key, so it can authenticate peers.
The checksum tells a damaged code ("scan it again") from a wrong passphrase.
A setup code is as sensitive as a key file: whoever has it can guess the
passphrase offline at Argon2id cost.

## Login records

```
catalogue plain = 0x01 ‖ (u16 len ‖ UTF-8) for title, origin, username
password plain  = 0x01 ‖ UTF-8 password                                   (no history)
                | 0x02 ‖ u16 len ‖ UTF-8 password ‖ u8 count (1–5)
                       ‖ (u64 replaced_at_ms ‖ u16 len ‖ UTF-8 password)*  (with history)
catalogue box   = Seal(K_catalogue, L("record/catalogue") ‖ vault ID ‖ record ID, catalogue plain)
password box    = Seal(K_password,  L("record/password")  ‖ vault ID ‖ record ID, password plain)
```

- The record ID is 16 random bytes. Apps see it as 32 lowercase hex digits.
- The title is trimmed: 1–128 characters. The username has at most 512 and
  the password 1–1024.
- A login without a website stores a zero-length origin. Otherwise the origin
  is the WHATWG origin of an `https://` or `http://` URL with no user name or
  password, at most 2048 bytes. A path, query or default port is dropped, and a
  non-ASCII host becomes punycode. Update all synced apps before saving a login
  without a website. Older apps treat its catalogue as damaged.
- Each box is at most 16 KiB. A decrypted catalogue must already be in this
  canonical form.
- Listing, merging and sync never open a password box. Only an explicit reveal,
  fill, history read or edit opens one.
- **Password history.** A login keeps the last 5 passwords it replaced,
  newest first, each with the time it was replaced (0 when unknown).
  When an edit changes the password, the old one goes first and the oldest
  falls off. A password equal to the new one, or to one already kept, is left
  out, so going back to an old password moves it out of the history. An edit
  that keeps the password keeps the history. If the box would pass 16 KiB,
  the oldest entries are dropped until it fits. A login with no history
  uses `0x01`, so its box is the same as before history existed. History
  travels inside the version, so it syncs and survives rotation.
- A record whose catalogue box does not open is listed as "Damaged login",
  with an empty origin, so it can be deleted and never fills. Rotation skips
  a version that does not open.

## Vault settings

```
setting plain = changed_at_ms (u64) ‖ payload
setting box   = Seal(K_setting, L("setting") ‖ vault ID ‖ setting ID, setting plain)
```

| Setting ID | Name | Payload |
|---|---|---|
| `00…0001` | passphrase | the wrap without its first 8 bytes, then its KEK: `salt ‖ pass box ‖ KEK_p` (152 bytes; `changed_at_ms` is in the plain) |
| `00…0002` | info | `created_at_ms (u64) ‖ UTF-8 vault name` (1–64 characters) |
| `00…0003` | Chrome writes | one byte: `0` means Chrome may not add logins or form memory; anything else, or no valid value, means it may |
| `00…0004` | identity | the owner's name and email as compact JSON with sorted keys (see Identity) |

A reader ignores setting IDs it does not know. A current value that does not
decrypt, or whose payload is malformed, is **invalid**. It is skipped and
counted in status, and it never fails an unlock, a recovery or a sync.

**Winner rule.** A new value names every current value of that setting as a
parent, valid or not, so it replaces them all. The current values are the
heads (below). When there is more than one valid head, the winner is the one
with the greatest `(changed_at_ms, event ID)`,
compared as numbers and then as bytes. Every replica with the same events
picks the same winner. A change made after seeing another one always wins,
because it replaces the other as a parent. To keep the times in that order
even on a slow clock, a new passphrase gets
`changed_at_ms = max(now, 1 + the greatest change time of any current value
that decrypts, valid or not, and of the key file's wrap)`. Status reports the
winner's time, the times of the changes it superseded, and the number of
invalid values.

### Passphrase changes sync

A passphrase change, or a recovery, appends a passphrase setting. A device
that receives one while unlocked **reconciles**, and unlock does the same:

1. A passphrase value is valid only when its payload opens with its own KEK
   (`KEK_p`, carried in the payload), and the wrap holds exactly this vault's
   root key and recovery key. Any other value is invalid, even a well-formed
   wrap of another root key.
2. The winner is chosen among the valid values (rule above).
3. The device writes the winner's wrap into its key file only when it is
   **newer** than the key file's wrap: a greater `changed_at_ms`, or an equal
   one with a greater event ID than the event that holds the key file's wrap.
   A key file never moves back to an older passphrase. That matters for a
   device that joined from a newer setup code and first syncs with a peer
   that still has the old wrap. The recovery box does not change.
4. Reconciling never fails. If the key file cannot be written during unlock,
   the next unlock tries again.

This keeps one passphrase for the whole vault, so a setup code made on any
device opens with the same passphrase.

Security reasoning:

- **The synced wrap gives a thief nothing new.** It is sealed again under
  `K_setting`, which comes from the root key. A copy of the vault file alone
  therefore holds nothing to guess against. Guessing the passphrase offline
  needs a key file or a setup code, as before.
- **The KEK in the payload adds nothing for a thief.** `KEK_p` is an HKDF
  output of the Argon2id result, so it does not reveal the passphrase. It
  opens only that wrap, which holds the root key and recovery key. Only a
  holder of the root key can read it, and that holder has both already. It
  lets a device check what a wrap holds before adopting it, without the
  passphrase.
- **Only key holders can write one.** A setting event is authenticated with
  `K_event`. A LAN attacker without the root key can neither read nor inject a
  passphrase change.
- **A key holder could force a passphrase on others.** That holder already
  has the root key and every password, so it gains nothing. It can also
  rotate the vault.
- **A change does not revoke anyone.** Changing the passphrase does not lock
  out someone who knew the old passphrase and kept a key file or setup code:
  the root key is the same. A device that has not synced yet still opens with
  the old passphrase until it syncs. Revoking access takes rotation.
- **Concurrent changes lose one passphrase.** The person on the losing device
  must use the winning passphrase. Status says when the winner was set and
  that another change was superseded, so the app can tell them.
- **No per-device passphrases.** With them, a setup code would need the
  passphrase of the device that made it, and recovery would be needed per
  device. Syncing the wrap avoids both.

### Rotation

Rotating the recovery key is for a lost or leaked Emergency Kit or a lost
device. It needs the passphrase. It makes a new vault: a new vault ID, root
key and recovery key, and a new wrap with the same passphrase. It then saves
every current login into the new vault. Each side of an unresolved conflict
becomes its own login, with " (version N)" added to its title, cut to fit 128
characters. The 4096-login limit does not apply to these saves, so splitting
conflicts can never block rotation; the event and storage limits still do.
Each login's password history and form memory come with it; the journal's
older versions and deletions are not carried over. The device writes
the new key file and store (see Files) and shows the new kit. Other devices
keep the old vault. Their packets no longer authenticate with the new vault,
so they must delete their vault and join with a new setup code.

### Identity

The vault owner's first name, last name and email, which the apps suggest
as a new login's username and the Chrome extension fills into forms when the
user asks (see Chrome fill rules):

```
identity = {"email": s, "family": s, "given": s}
```

- Each value is trimmed. `given` and `family` have at most 128 characters
  and no control characters. `email` is empty, or at most 254 bytes with
  one `@`, text on both sides, and no spaces or control characters.
- Any field may be empty. All empty is the same as no identity, and is
  how an app clears it.
- A value whose JSON does not parse, whose known keys are missing, not
  strings or not in this form, is invalid and skipped like any setting
  value; the winner is chosen among the valid ones. Keys a reader does not
  know are kept when it saves, so a later version can add fields.
- Saving the values already current writes nothing.
- Older apps ignore the setting ID, so adding it changes no format version.
- Rotation carries the current identity into the new vault.

## Form memory

Each login can have a form memory: how the Chrome extension finds and submits
that site's sign-in form. It syncs like a setting, one value per login:

```
form plain = changed_at_ms (u64) ‖ form JSON
form box   = Seal(K_setting, L("form") ‖ vault ID ‖ login record ID, form plain)
```

The form JSON is compact, with sorted keys:

```
form  = {"identifier": step | null, "signin": step | null}
step  = {"username": field | null, "password": field | null, "submit": field | null}
field = {"autocomplete": s, "id": s, "name": s, "text": s, "type": s}
```

- `signin` is the step with the password field. `identifier` is the
  username-only first page of a two-step sign-in; it has no password field.
- A field holds the element's `id`, `name`, `autocomplete` and `type`
  attributes and, for a button, its label: each at most 256 bytes (the
  extension sends at most 128), any of them empty. Never a value.
- A reader that cannot open or parse a value ignores it: the login then has
  no form memory, and the extension falls back to its rules.
- The winner rule is the settings rule: a new value names every current
  value of that login's form as a parent, and the greatest
  `(changed_at_ms, event ID)` wins. Form memory never makes the login itself
  a conflict.
- It can be written only while the login has a version that is not a
  deletion. A deleted login's form memory stays in the journal unused.
- Rotation moves each login's form memory with it, with the rotation time.

## Events and the journal

A replica is a set of events. An event is one version of a login, its
deletion, a setting value, or a login's form memory:

```
body  = kind (u8) ‖ record ID (16) ‖ parent count (u16) ‖ len A (u32) ‖ len B (u32)
        ‖ parent event IDs (32 each, strictly ascending) ‖ A ‖ B
event = body ‖ HMAC(K_event, L("event") ‖ body)
event ID = SHA256(event)
```

| kind | A | B | rule |
|---|---|---|---|
| 1 login version | catalogue box | password box | both ≥ 41 bytes |
| 1 login deletion | empty | empty | at least one parent |
| 2 setting | setting box | empty | A ≥ 41 bytes; record ID is the setting ID |
| 3 form memory | form box | empty | A ≥ 41 bytes; record ID is the login's |

- An event has at most 256 parents, and each box is at most 16 KiB.
- Every parent must be in the replica, with the same kind and record ID.
- The **heads** of a record are its events that no other event names as a
  parent. More than one login head is a conflict.
- An edit or deletion needs exactly one head that is not a deletion, and
  names it. Resolving a conflict names every head and copies the chosen
  head's catalogue box (empty boxes when the deletion is chosen). The apps
  seal its password box again: the other versions' passwords, replaced at
  the time of the resolution, go first in its history, then all the
  versions' histories by replacement time, newest first, under the history
  rules. If a box does not open, the chosen box is copied as it is. Two
  devices that delete the same version make byte-identical events.
- A login whose only head is a deletion is hidden. When a deletion competes
  with an edit, the list shows the edit as a conflict.
- A conflict's **stamp** is the hex `SHA256(head IDs, ascending, concatenated)`.
  A resolution must give the stamp the user saw, or it is refused.
- **Merge** is set union, all or nothing. A merge that would break a rule
  (a missing parent, more than 8192 events, more than 256 heads, or more than
  8 MiB) changes nothing.

**Event list**: `u32 count ‖ (u32 length ‖ event)` in strictly ascending
event ID order. **Inventory**: `u32 count ‖ event IDs` ascending; its
digest is `SHA256(inventory)`. Equal digests mean equal replicas.

### Store file

`keyshoal-v3.vault`:

```
"KSREPL03" (8) ‖ vault ID (16) ‖ event list ‖ HMAC(K_store, L("store") ‖ everything before)
```

The vault ID can be read without a key. The file is at most 8 MiB.

## Sync protocol

One exchange is three packets on one connection. The initiator sends
`hello`, the responder answers `offer`, and the initiator sends `fill`.
Afterwards both sides hold the union of their events.

```
packet       = Seal(K_sync, L("sync/" ‖ name) ‖ vault ID ‖ transcript, plain)
t₁           = SHA256(L("sync/transcript") ‖ hello packet)
t₂           = SHA256(L("sync/transcript") ‖ t₁ ‖ offer packet)

hello plain  = 0x01 ‖ random (16) ‖ initiator's inventory               transcript = empty
offer plain  = 0x02 ‖ random (16) ‖ digest of the union's inventory
               ‖ want (u32 count ‖ IDs the responder lacks, ascending)
               ‖ event list of the responder's events the initiator lacks  transcript = t₁
fill plain   = 0x03 ‖ event list of exactly the wanted events, in order   transcript = t₂
```

- Each packet is bound to the vault and to the packets before it, so a packet
  from another exchange fails authentication. Events carry their own MAC, so
  even a replayed fill can only add genuine events.
- A side reports **matched** when its digest after merging equals the
  offer's union digest, that is, when neither side changed during the
  exchange.
- A packet is 41 bytes or more. Each side checks the size of the next packet
  before decrypting it, and any error ends the session. The largest packets:

  | Packet | Largest size |
  |---|---|
  | hello | 262 205 bytes = 40 + 1 + 16 + 4 + 32 × 8192 |
  | offer | 8 650 845 bytes = 40 + 1 + 16 + 32 + 4 + 32 × 8192 + 8 MiB |
  | fill | 8 388 649 bytes = 40 + 1 + 8 MiB |

### LAN transport (Linux, Windows)

`crates/keyshoal-net` implements these rules:

- **Frames**: a `u32` big-endian length, then the packet. A frame of fewer
  than 40 bytes, or more than the next packet's limit, is refused before its
  body is read.
- **Addresses**: only local peers:
  - IPv4 10/8, 127/8, 172.16/12, 192.168/16 and 169.254/16;
  - IPv6 `::1`, fc00::/7 and fe80::/10. An outgoing link-local address needs
    a scope ID.

  IPv4-mapped IPv6 addresses are judged as IPv4.
- **Discovery**: DNS-SD service `_keyshoal-v3._tcp.local.`. The instance name
  is `ks-` and 24 random hex digits, and the host is `<instance>.local.`.
  An app keeps one instance name for the life of its `Keyshoal` object, so a
  pause and resume (or a lock and unlock) is the same peer to the others. A
  restart waits for the old transport's DNS-SD goodbye first.
  Instances with other names are ignored. A browser keeps at most 24
  neighbours, with at most 3 addresses each, IPv4 first.
- **Rhythm**: it listens on a dual-stack port chosen by the OS and takes at
  most 12 connections in at once. Every 2.8 s it syncs with up to 8
  neighbours, round robin, and also right after a local change or a
  discovery. Every read and write times out after 6.5 s, and a whole
  exchange must finish within 30 s, so a peer cannot hold it by trickling
  bytes. A round starts its exchanges and does not wait for them: a slow
  neighbour delays only itself, and a neighbour already in an exchange is
  skipped.
- **Eviction**: a neighbour whose exchanges fail 3 times in a row is
  dropped, and its instance name is ignored for 10 minutes. A failure is a
  refused connection, a timeout, or a packet that does not authenticate. So
  fake advertisements cannot keep the 24 neighbour slots. An inbound
  connection holds one of the 12 slots for at most 30 s.
- **Lock**: the FFI layer stops listening and advertising while the vault is
  locked, and starts again on unlock if the app asked for LAN sync. Lock and
  delete drop the keys first and stop the transport on a background thread,
  so they return at once. A transport that is still stopping answers nothing.
- **Status**: a peer counts for 30 s after its last exchange. `synced`
  means every recent peer matched, and `pending` that one did not, or that
  there was a local change since.

iOS and Android use their own discovery (`NWBrowser`, `NsdManager`) of the
same service type. They move the packets of a `SyncSession` with the same
framing.

## Files on a device

The FFI layer owns one directory, and `keyshoal-core` itself does no I/O.

- Linux creates the directory with mode 0700 and the files with 0600.
  Windows apps pass a directory under Local AppData. iOS apps pass one with
  complete file protection.
- Every write goes to a new temporary file `.<name>.<16 random hex>.tmp`,
  created exclusively (`O_CREAT|O_EXCL`, which never follows a link, with
  mode 0600 on Unix), flushed to disk and renamed into place. Leftover
  temporary files are removed when the directory is opened or the vault is
  deleted.
- The vault and key files are opened without following a link (`O_NOFOLLOW`
  on Unix, `FILE_FLAG_OPEN_REPARSE_POINT` on Windows), and anything but a
  regular file is refused.
- **Same vault** (a change to the logins, a passphrase change, a recovery or a
  sync): the store is written before the key file. If only the store lands,
  the next unlock with the old passphrase takes the new wrap from the journal.
- **New vault** (create, join or rotate): the key file goes to
  `keyshoal-v3.keys.pending`, then the store is written, then the pending
  file is renamed into place. On open, a pending file is moved into place
  only when it matches the store's vault ID and the current key file does
  not. Otherwise it is deleted.
- **Delete vault** locks and removes both files and any temporary files under
  one lock, so no unlock or sync can write in between, then stops LAN sync.
  It does not securely erase disk blocks.
- **No call waits for a KDF.** Create, unlock, join, recover, change
  passphrase and rotate run Argon2id without holding the vault's lock. Each
  notes a vault epoch first, and the epoch goes up on every lock, delete and
  newly opened vault. The result is installed only if the epoch is unchanged;
  otherwise it is dropped and zeroized, and the call fails with `Locked`. A
  lock or delete during a KDF therefore wins at once. A passphrase change is
  applied to the vault as it is when its KDF ends, and is sealed again if a
  newer passphrase value arrived by sync meanwhile. Rotation copies the
  logins after its KDF.
- **A sync step is all or nothing.** The merge, key-file update and write
  happen on a copy, which replaces the open vault only after the files are
  written.

## Chrome fill rules

`fill::answer` (in `crates/keyshoal-core`) answers the extension's
requests. Every request has an `action` and an `origin`, which must start with
`https://` and equal its own canonical origin.

| action | asks | answer |
|---|---|---|
| `known` | how many logins this origin has | `{count}`, conflicted logins included; never titles |
| `list` | the logins to choose from | `{entries: [{id, title, username}], canAdd, hasIdentity}`: up to 100, conflicted logins left out; `canAdd` is the Chrome writes setting; `hasIdentity` says an identity is set |
| `identity` | the owner's name and email | `{given, family, email}`, or `{"error":"Add your name and email in Keyshoal first."}` when none is set |
| `fill` | one login, with `id` | `{username, password, form}`; `form` is its form memory or `null` |
| `create` | a new login: `title`, `username`, optional `password` and `form` (a sign-in step) | `{id, title, username, password}` |
| `update` | a new password for login `id`: optional `password` | `{id, title, username, password, previous}`, or `{id, unchanged: true}` |
| `learn` | the form memory of login `id`: `form` is one step | `{ok: true}` |

- A login without a website is never offered to Chrome: `known` does not
  count it, `list` does not list it, and `fill`, `update` and `learn` refuse
  it, because its zero-length origin never equals a request's origin. A
  login in conflict is never filled. When every login of the origin is in
  conflict, `list` and `fill` answer
  `{"error":"Resolve this login’s conflict in Keyshoal before filling it."}`.
- **The browser never deletes.** `create` makes a new login, `update`
  changes a login's password (keeping the old one in its history), and
  `learn` writes a login's form memory. No request deletes a login or
  changes its title, username or website.
- `create` without a password generates one with the password generator
  (28 characters) and saves the login before it answers, so the page gets the
  password only once the vault holds it. With a password, it saves that one
  (a login typed on a page). An empty title becomes the origin's host. A
  `create` for an origin that already has a login with the same username is
  refused. The step in `form`, if any, becomes the new login's `signin`
  memory.
- `update` without a password generates one (a change-password page); with
  one, it saves that one (a new password typed on a sign-in form). The
  login must be one of the origin's logins that can fill. A password equal
  to the current one writes nothing and answers `unchanged`. The answer's
  `previous` is the replaced password, for the page's current-password
  field.
- `learn` puts the step in `signin` when it has a password field and in
  `identifier` otherwise, keeping the other step. The login must be one of
  the origin's logins that can fill. A value equal to the current form memory
  writes nothing.
- `identity` is a read: it works while the Chrome writes setting is off, and
  `known` never mentions it. The extension asks for it only from the popup,
  only when the page has a form for it.
- Writes are refused while the Chrome writes setting is off. Each checked
  `create`, each `update` that changes a password, and each `learn` that
  would change the form memory counts toward a limit of 10, 10 and 30 in 10
  minutes; `update` also has a limit of 3 per login, so a loop cannot push
  every earlier password out of the history. Past a limit, writes are
  refused. The running app keeps the counts in memory.
- Unknown keys in a form, a value of the wrong type or a value over 256 bytes
  reject the request.
- While locked, the answer is
  `{"error":"Open and unlock the Keyshoal desktop app first."}`, a malformed
  request gets `{"error":"Keyshoal rejected the request."}`, and an unknown
  action gets `{"error":"No login for this site."}`. Other refusals and
  failed saves come back as `{"error":"…"}` with a message the popup shows.
- The app shows every login Chrome adds or changes (`take_chrome_notices` in
  the FFI).

### What the extension does with the answers

These rules live in `extension/page.js`, which the popup injects into the
active tab's top frame (the extension's isolated world). Each call checks
again that the frame is the top frame, HTTPS, and the expected origin, and
the popup binds every call to the document it first inspected. Only visible,
enabled fields count, and only in a form whose action and `formaction`s are
on that origin.

- **Sign-in step.** The remembered `signin` step when every field it names is
  found again, each by its `id`, else its `name`, else its `autocomplete` and
  `type`, else a button's label, and only when exactly one element matches.
  Otherwise the rules: the one `current-password` field, or the only password
  field when it is not `new-password` or `one-time-code`, in a form without a
  `new-password` field; the username is the one `username` field of that
  form, or the only text field before the password.
- **Submit.** *Sign in* submits, by clicking the button, only when the
  remembered step matched including its button, or when the rules found the
  form and it has exactly one submit button. *Fill only* never submits.
  Nothing is filled or submitted without the user's click in the popup.
- **Learning.** A step found by the rules with exactly one submit button is
  sent with `learn`, so a remembered step is never replaced by a worse guess.
- **Two steps.** With no password field on the page, the remembered
  `identifier` step, or the one `username` field, is filled and submitted;
  the extension then waits up to 10 s in the same document for the sign-in
  step. After a full page load the user opens the popup again.
- **Sign-up form.** The one form that posts to this origin whose password
  fields take a new password: one or two `new-password` fields and no other
  password field; or, when none is marked, two password fields (the password
  and its confirmation) that are not marked `current-password` or
  `one-time-code` and whose `id`, `name`, `class` do not say `current` or
  `old`; or one such field when the form says it signs up. It says so when
  the field's attributes say `new`, `confirm`, `regist`, `signup` or
  `create`; else when its submit buttons say sign up, register, create
  account, join, get started or enrol, unless they say sign in, log in, log
  on, forgot or reset; else when it has a name, birthday or phone field;
  else by the same words in the form's attributes and the page's path, then
  the page's title, with sign-in words winning. The popup offers *Create,
  save and fill*, sends `create` without a password, then fills the username
  and the password fields. It never submits a sign-up form.
- **In-page icon.** A content script (`extension/inline.js`, top frame of
  HTTPS pages) puts an icon in the password fields of the sign-up form. A
  trusted click on it opens `menu.html` in an iframe next to the field; the
  worker records the job for that tab and document, and the first menu frame
  claims it. The menu takes a click only after IntersectionObserver v2 has
  reported it fully visible for 500 ms. *Generate, save and fill* sends
  `create` without a password (title: the host name without `www.`), then
  fills that document's sign-up form as above. It never submits. The job is
  used once and expires after two minutes; scrolling or resizing closes the
  menu.
- **Typed login.** When the origin has no login with that username and the
  sign-in form holds a typed password, the popup offers *Save to Keyshoal*
  (`create` with the password and the step). When it has one, the popup
  offers *Update “title” with the typed password* (`update` with the
  password).
- **Change-password form.** One form with exactly one other password field
  (the current password) and one or two `new-password` fields. The popup
  offers *Change password of “title”* for each login of the origin, sends
  `update` without a password, then fills the current password with
  `previous` and both new fields. It never submits.
- **Identity fields.** A visible, enabled text, email or tel field at least
  4×4 pixels and not moved off the page, in a form on this origin, or
  outside any form. Its `autocomplete` token decides its kind:
  `given-name`, `family-name`, `name` (full name) or `email`; a field with
  another known token (`username`, `tel`, `cc-…`, `street-address`, …) is
  never one. Without such a token, an exact `id`, `name` or label such as
  `first_name`, `lname`, `surname`, `full name` or `email` decides, and then
  `type="email"`. The fields group by form, with the fields outside any
  form as one group. A form with a password field is left out, except as
  the sign-up form below. With more than one group, only the one holding
  the focused field counts; with none focused, nothing is filled. A kind
  with two fields in the group is left out. A full name fills only when
  there are no first- and last-name fields.
- **Filling the identity.** On a page with identity fields and no sign-up
  form, the popup offers *Fill name and email* with the values it will put
  in. A click fills only the empty fields and never submits.
- **Sign-up with identity.** On a sign-up form the popup suggests the
  owner's email as the username when the page's username field is empty,
  and *Create, save and fill* also fills the sign-up form's own empty
  identity fields, never its username field twice.
- **Badge.** On each finished load and tab switch, the background worker asks
  `known` for the active tab's HTTPS origin and shows the count on the
  toolbar icon. It keeps nothing.

## Chrome native-messaging relay

The extension reaches the app through Chrome's native messaging. Chrome
starts `keyshoal-chrome-host` (`crates/keyshoal-chrome-host`), registered as
the host `com.keyshoal.desktop` for the extension's one fixed ID, for each
message. The ID comes from the public key in the extension's manifest
(`"key"`): the first 32 hex digits of the SHA-256 of the key's DER bytes,
with the digits `0`–`f` written as the letters `a`–`p`. The Linux package
installs the host manifest in Chrome's system-wide folders
(`scripts/package-gtk-deb.sh`); the Windows app points the per-user registry
key at the manifest in its `chrome` folder each time it starts
(`apps/windows/src/Keyshoal.Core/ChromeSetup.cs`). The relay passes one request to the running app
and the reply back. It never parses, logs or keeps either, and it reads no
vault file. It is the only implementation of this protocol, and these rules
are what it enforces.

**Framing.** Every message, both ways and on every hop, is a `u32`
little-endian length and then that many bytes of UTF-8 JSON, as Chrome
frames native messages.

| Limit | Value |
|---|---|
| request (extension → app) | 2 – 4096 bytes |
| reply (app → extension) | 2 – 524 288 bytes (512 KiB) |

A length out of range is refused before the body is read. One request per
relay process and per connection.

**Arguments and exit codes.**
- The first argument must be the caller's origin as Chrome passes it:
  `chrome-extension://`, 32 letters `a`–`p`, and `/`. Further arguments, such
  as Windows' `--parent-window=`, are ignored.
- A missing or malformed origin, or a request that is not one frame of 2 to
  4096 bytes on stdin, exits 1 with no output.
- Otherwise the relay exits 0 after writing either the app's reply or, when
  the app cannot be reached, times out or breaks the framing, its own reply
  `{"error":"Open the Keyshoal desktop app and check that its Chrome bridge is running."}`.
- It exits 1 if writing to Chrome fails.

**Linux.** The GTK app (`crates/keyshoal-gtk/src/bridge.rs`) listens on the
Unix socket `$XDG_RUNTIME_DIR/keyshoal/host.sock`.
- `XDG_RUNTIME_DIR` must be absolute, and the socket path shorter than 108
  bytes (`sockaddr_un`).
- The relay connects only if `$XDG_RUNTIME_DIR/keyshoal` is a directory, not
  a symlink, owned by the relay's user and closed to others (mode `0700` or
  tighter), and only to a server whose peer credentials (`SO_PEERCRED`) show
  the same user. The app makes the folder `0700` and the socket `0600`, and
  checks the client's peer credentials in turn.
- Each socket operation, connect included, times out after 3 s
  (`SO_RCVTIMEO`, `SO_SNDTIMEO`), and the whole relay ends after 6 s with
  `SIGALRM`. The app gives a connection 3 s in all, and closes it without a
  reply if the request is too large or malformed. A request that is not UTF-8
  gets `{"error":"Keyshoal rejected the request."}`.

**Windows.** The relay talks to a broker, the same program started by the
WinUI app as `keyshoal-chrome-host.exe --broker <app pid>`
(`apps/windows/src/Keyshoal.Core/ChromeBroker.cs`).
- The broker owns the named pipe `\\.\pipe\Keyshoal-<user SID>-<session ID>`:
  byte mode, one instance, `FILE_FLAG_FIRST_PIPE_INSTANCE` (so a second
  broker, or a program already holding the name, fails),
  `PIPE_REJECT_REMOTE_CLIENTS`, and the DACL `O:<SID>D:P(A;;GA;;;<SID>)`, so
  only this user can open it.
- `<app pid>` must be a decimal process ID other than the broker's own. The
  broker exits with code 1 when that process exits, and whenever it stops.
- When it listens, the broker writes one byte, `R`, on stdout. For each
  client in the same session, it reads one request frame from the pipe,
  writes it to stdout, reads the app's reply frame from stdin, and writes it
  to the pipe. It then waits for the relay's one-byte acknowledgement before
  it disconnects. A reply out of range, or the app's end of the pipes
  closing, stops the broker. Request and reply buffers are zeroed after use.
- The relay waits up to 3.5 s for the pipe, opens it with
  `SECURITY_IDENTIFICATION` (the broker cannot impersonate it), and checks
  that the pipe's server process runs as the same user SID in the same
  session before it sends anything. Each pipe read and write must finish in
  3.5 s, and the whole relay ends after 9 s with exit code 1.

**Windows vault folder checks.** The same program also checks the vault
folder (`crates/keyshoal-chrome-host/src/acl.rs`). The WinUI app applies the
same rules itself (`VaultDirectory.cs`), and the UI tests run these modes
against its folder.
- `--private-directory <path>` creates the folder if it is missing, with the
  DACL `O:<SID>D:P(A;OICI;FA;;;<SID>)(A;OICI;FA;;;SY)`, and exits 0 if the
  folder is private, 1 otherwise. It never changes an existing folder.
- `--check-vault <path>` exits 0 if the file is private, 1 otherwise.
- *Private* means: the path itself is not a reparse point and is a folder or
  a file as asked; the owner is the user (a file may also be owned by
  Administrators or SYSTEM); a folder's DACL is protected; every ACE is
  access-allowed and names the user or SYSTEM; and one of the user's ACEs
  applies to the object itself, grants full control (`FILE_ALL_ACCESS` or
  `GENERIC_ALL`), and, on a folder, is inherited by files and subfolders.

## Password generator

`password::generate` follows these rules:

- It draws 20–128 characters (28 by default) from the 69-character alphabet
  `ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789!@#$%^&*_-+=`.
- Bytes of 207 or more are rejected, so there is no modulo bias.
- A password without an uppercase letter, a lowercase letter, a digit and a
  symbol is drawn again.

## Limits

| Limit | Value |
|---|---|
| store file, and any event list | 8 MiB |
| events in a replica | 8192 |
| visible logins | 4096 |
| parents per event, and heads per record | 256 |
| sealed box | 16 KiB |
| event size | 91 – 41 019 bytes |
| title, username, password | 128, 512 and 1024 characters |
| origin | 2048 bytes |
| vault name | 64 characters |
| passphrase | 10–1024 characters when chosen |

The journal keeps every version and deletion. Compaction is not part of v3.

## Test vectors

Inputs. `seq(s, n)` is the `n` bytes `s, s+1, …`:

| Input | Value |
|---|---|
| vault ID | `seq(0x00, 16)` |
| root key | `seq(0x20, 32)` |
| recovery key | `seq(0x40, 32)` |
| passphrase | `correct horse battery staple` |
| `changed_at_ms` | 1767225600000 (2026-01-01T00:00:00Z) |
| wrap salt | `seq(0x60, 16)` |
| wrap nonce | `seq(0x70, 24)` |
| recovery box nonce | `seq(0x90, 24)` |
| login | record ID `seq(0xb0, 16)`, catalogue nonce `seq(0xc0, 24)`, password nonce `seq(0xe0, 24)` |
| login fields | title `Example`, origin `https://example.com`, username `alice`, password `hunter2-hunter2` |
| store | that one login, no settings |
| hello | random `seq(0x10, 16)`, nonce `seq(0x30, 24)`, from that store |

Outputs. Byte strings are lowercase hex:

```
recovery_key.digits = 810M4GT48N34EJ29995MRKAE9X852MJKAHANCNTRB5D5PQ2XBSFSN3EJ
recovery_key.formatted = 810M-4GT4-8N34-EJ29-995M-RKAE-9X85-2MJK-AHAN-CNTR-B5D5-PQ2X-BSFS-N3EJ
recovery_key.qr = keyshoal-recovery:810M4GT48N34EJ29995MRKAE9X852MJKAHANCNTRB5D5PQ2XBSFSN3EJ
key.catalogue = 30f18a127d75f3ad56c56b2713b23d3937379d53fce71929d2646b1fbb898793
key.password = adf41fc4b4116683029212419c766b4529e0a3313aed30cb28bd9423acdf7ba9
key.event = 1bfcbf1ea2c4f2ffdd4ae2b981c6487f7e37100876eda16de5b1c02be212b163
key.store = efe053a7647c50000789c0dcc65a2a9d9aa2f0c3e0b9e7dff8ea038969ba30d0
key.sync = fc1fc6c801f79c4c3aa468ed1ed90bb80950941c0b3c6bea2077639f74c43fa0
key.setting = a85b890a037d59c2090505a9cdea3781201ef816dac38bf8bbbb132f2344d064
wrap.kek = 3fddf2f9f9f8926d7b0429e77465202264bec94c98e63e6abab790735e477ddf
recovery.kek = 5e1f8e308d8119ac8b1fe41b5f52b82c2e0b6ac080e58d1178495480f4968817
wrap = 0000019b76daa800606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f8081828384858687b055e5e215e046cfc3523675c8a299ef0637419f0260c9b4cb4415a147178bd60005d930b1b4df204b6f8c636b6eec291c4f2c01ea0ffbc868f66f5e55e5c993b63dc83f3301d0712b2bc708a3fdb9e4
key_file = 4b534b4559533033000102030405060708090a0b0c0d0e0f0000019b76daa800606162636465666768696a6b6c6d6e6f707172737475767778797a7b7c7d7e7f8081828384858687b055e5e215e046cfc3523675c8a299ef0637419f0260c9b4cb4415a147178bd60005d930b1b4df204b6f8c636b6eec291c4f2c01ea0ffbc868f66f5e55e5c993b63dc83f3301d0712b2bc708a3fdb9e4909192939495969798999a9b9c9d9e9fa0a1a2a3a4a5a6a78af018b0792b86ced1a2a842418c89ae1e452a11b7878aca87fd88221824fdf716f356070f6db668a304e4dc24571a4b
setup_code = keyshoal-v3:000G40R40M30E209185GR38E1W0000CVEVDAG030C5H66S35CSKPGTBADDP6TVKFE1RQ4WVMENV7EY3SF9XQRZBYFY0830M3GJ2RD1XGAQJY45F08V7W6MHPEQ4A56FF0RVM37R2C34V9JT42PGME5WBTR00BP9GP6TDY82BDY666TVEXGMHRKSC07N0ZYY8D3V6YQJNWQ4S7DHXS0ZK60EGE4NJQHR8MFYVKS44Q74NP
event = 01b0b1b2b3b4b5b6b7b8b9babbbcbdbebf00000000004e00000038c0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7433d1552d68b0fc0fd20cd5f839b622f5b136af02382e0b388e9fd3bc2731ae0e2a2ca2948a9c8616fc7e6d9bb131e683825d98e40bbe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f72834b99d61118b57758bb29cc2b506125159bd3b8f6d5d24daa20184b6f9398dd732f3cfbc48ea5c1330bea4b1b1f50791e7560a18bc6f542d31923e486db748
event.id = 052f9c6d8b521af31d91ed99bfae9cb05c4ff1e58420401e573cb4773f3a5b81
store = 4b535245504c3033000102030405060708090a0b0c0d0e0f00000001000000c101b0b1b2b3b4b5b6b7b8b9babbbcbdbebf00000000004e00000038c0c1c2c3c4c5c6c7c8c9cacbcccdcecfd0d1d2d3d4d5d6d7433d1552d68b0fc0fd20cd5f839b622f5b136af02382e0b388e9fd3bc2731ae0e2a2ca2948a9c8616fc7e6d9bb131e683825d98e40bbe0e1e2e3e4e5e6e7e8e9eaebecedeeeff0f1f2f3f4f5f6f72834b99d61118b57758bb29cc2b506125159bd3b8f6d5d24daa20184b6f9398dd732f3cfbc48ea5c1330bea4b1b1f50791e7560a18bc6f542d31923e486db748dd3370d4f0c6b8b6229cdd3068f6949afef63086f86783f5efb9ba59c63dfe82
store.sha256 = 98ae1857c59f150665f9f3109c43d0cdf603d1d03376d734921a36a336e222ee
sync.hello = 303132333435363738393a3b3c3d3e3f404142434445464791f4ef7b624a4a04052c134e5d752062b5056cab261c2e3eaf9374ffe1f1734c5afbb36b4b2e5ad4e13b69594e3de6699c8366769a04bcde353c17c78752447bf12b6c6dff
inventory.digest = d17d49f717e84142511a15b2e41cc36bd494d2304c5de5dccdedcb3b0073eb4a
```
