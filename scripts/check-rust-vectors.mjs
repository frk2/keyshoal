// Recomputes the test vectors in docs/spec.md from the spec's description,
// with @noble/hashes and @noble/ciphers instead of the Rust code, and fails
// on any difference. Run after `npm ci`: node scripts/check-rust-vectors.mjs
import { readFileSync } from 'node:fs';
import { argon2id } from '@noble/hashes/argon2.js';
import { hkdf } from '@noble/hashes/hkdf.js';
import { hmac } from '@noble/hashes/hmac.js';
import { sha256 } from '@noble/hashes/sha2.js';
import { bytesToHex, concatBytes, utf8ToBytes } from '@noble/hashes/utils.js';
import { xchacha20poly1305 } from '@noble/ciphers/chacha.js';

const spec = readFileSync(new URL('../docs/spec.md', import.meta.url), 'utf8');
const expected = new Map();
for (const line of spec.split('\n')) {
  const match = /^([a-z0-9_.]+) = (\S+)$/.exec(line);
  if (match) expected.set(match[1], match[2]);
}

const L = name => utf8ToBytes('keyshoal/v3/' + name);
const seq = (start, n) => Uint8Array.from({ length: n }, (_, i) => (start + i) & 255);
const u16 = n => Uint8Array.of(n >> 8, n & 255);
const u32 = n => Uint8Array.of(n >>> 24, (n >> 16) & 255, (n >> 8) & 255, n & 255);
const u64 = n => { const out = new Uint8Array(8); new DataView(out.buffer).setBigUint64(0, BigInt(n)); return out; };
const key = (ikm, salt, info) => hkdf(sha256, ikm, salt, info, 32);
const seal = (k, nonce, aad, msg) => concatBytes(nonce, xchacha20poly1305(k, nonce, aad).encrypt(msg));
const DIGITS = '0123456789ABCDEFGHJKMNPQRSTVWXYZ';
function base32(bytes) {
  let out = '', buffer = 0, bits = 0;
  for (const byte of bytes) {
    buffer = (buffer << 8) | byte; bits += 8;
    while (bits >= 5) { bits -= 5; out += DIGITS[(buffer >> bits) & 31]; }
    buffer &= (1 << bits) - 1;
  }
  if (bits) out += DIGITS[(buffer << (5 - bits)) & 31];
  return out;
}

const got = new Map();
const vaultId = seq(0x00, 16), root = seq(0x20, 32), recovery = seq(0x40, 32);
const pass = utf8ToBytes('correct horse battery staple'.normalize('NFC'));
const changed = 1767225600000;
const salt = seq(0x60, 16);

const digits = base32(concatBytes(recovery, sha256(concatBytes(L('recovery-key/check'), recovery)).subarray(0, 3)));
got.set('recovery_key.digits', digits);
got.set('recovery_key.formatted', digits.match(/.{4}/g).join('-'));
got.set('recovery_key.qr', 'keyshoal-recovery:' + digits);

const keys = {};
for (const name of ['catalogue', 'password', 'event', 'store', 'sync', 'setting']) {
  keys[name] = key(root, vaultId, L('key/' + name));
  got.set('key.' + name, bytesToHex(keys[name]));
}

const kekP = key(argon2id(pass, salt, { t: 3, m: 65536, p: 4, dkLen: 32 }), vaultId, L('wrap/passphrase'));
const kekR = key(recovery, vaultId, L('wrap/recovery'));
got.set('wrap.kek', bytesToHex(kekP));
got.set('recovery.kek', bytesToHex(kekR));
const wrap = concatBytes(u64(changed), salt,
  seal(kekP, seq(0x70, 24), concatBytes(L('wrap/passphrase'), vaultId, u64(changed), salt), concatBytes(root, recovery)));
got.set('wrap', bytesToHex(wrap));
const keyFile = concatBytes(utf8ToBytes('KSKEYS03'), vaultId, wrap,
  seal(kekR, seq(0x90, 24), concatBytes(L('wrap/recovery'), vaultId), root));
got.set('key_file', bytesToHex(keyFile));
const body = concatBytes(vaultId, wrap);
got.set('setup_code', 'keyshoal-v3:' + base32(concatBytes(body, sha256(concatBytes(L('setup/check'), body)).subarray(0, 4))));

const recordId = seq(0xb0, 16);
const field = text => { const bytes = utf8ToBytes(text); return concatBytes(u16(bytes.length), bytes); };
const catalogue = seal(keys.catalogue, seq(0xc0, 24), concatBytes(L('record/catalogue'), vaultId, recordId),
  concatBytes(Uint8Array.of(1), field('Example'), field('https://example.com'), field('alice')));
const password = seal(keys.password, seq(0xe0, 24), concatBytes(L('record/password'), vaultId, recordId),
  concatBytes(Uint8Array.of(1), utf8ToBytes('hunter2-hunter2')));
const eventBody = concatBytes(Uint8Array.of(1), recordId, u16(0), u32(catalogue.length), u32(password.length), catalogue, password);
const event = concatBytes(eventBody, hmac(sha256, keys.event, concatBytes(L('event'), eventBody)));
const eventId = sha256(event);
got.set('event', bytesToHex(event));
got.set('event.id', bytesToHex(eventId));
const storeBody = concatBytes(utf8ToBytes('KSREPL03'), vaultId, u32(1), u32(event.length), event);
const store = concatBytes(storeBody, hmac(sha256, keys.store, concatBytes(L('store'), storeBody)));
got.set('store', bytesToHex(store));
got.set('store.sha256', bytesToHex(sha256(store)));
const inventory = concatBytes(u32(1), eventId);
got.set('sync.hello', bytesToHex(seal(keys.sync, seq(0x30, 24), concatBytes(L('sync/hello'), vaultId),
  concatBytes(Uint8Array.of(1), seq(0x10, 16), inventory))));
got.set('inventory.digest', bytesToHex(sha256(inventory)));

let failed = 0;
for (const [name, value] of got) {
  if (expected.get(name) !== value) { failed++; console.error(`MISMATCH ${name}\n  spec: ${expected.get(name)}\n  js:   ${value}`); }
}
for (const name of expected.keys()) if (!got.has(name)) { failed++; console.error(`NOT CHECKED ${name}`); }
if (failed) process.exit(1);
console.log(`All ${got.size} test vectors in docs/spec.md match an independent JS implementation.`);
