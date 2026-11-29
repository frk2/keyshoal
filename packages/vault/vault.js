import { argon2idAsync } from '@noble/hashes/argon2.js';
import { hkdf } from '@noble/hashes/hkdf.js';
import { hmac } from '@noble/hashes/hmac.js';
import { sha256 } from '@noble/hashes/sha2.js';
import { bytesToHex, hexToBytes, concatBytes, utf8ToBytes } from '@noble/hashes/utils.js';
import { xchacha20poly1305 } from '@noble/ciphers/chacha.js';

export { bytesToHex, hexToBytes };
export const MAX_VAULT = 4 * 1024 * 1024;
export const KDF = Object.freeze({ m: 65_536, t: 3, p: 4, dkLen: 32, version: 0x13, asyncTick: 8 });
const MAX_ITEMS = 4096;
const MAX_BOX = 16_384;
const MIN_PASSPHRASE_LENGTH = 10;
const MAGIC = utf8ToBytes('KSHOAL01');
const HEADER = 44;
const TAG = 32;
const NONCE = 24;
const MIN_BOX = NONCE + 16 + 1;
const UUID = /^[0-9a-f]{32}$/;
const KEY = /^[0-9a-f]{64}$/;
const name = label => utf8ToBytes('keyshoal/v1/' + label);
const utf8 = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });

export const isKey = value => typeof value === 'string' && KEY.test(value);
export const isId = value => typeof value === 'string' && UUID.test(value);
export const allowedOrigin = value => {
  if (typeof value !== 'string' || value.length > 2048 || !/^https?:\/\//i.test(value)) {
    throw new Error('Enter a website address starting with https:// or http://.');
  }
  const url = new URL(value);
  if (!['https:', 'http:'].includes(url.protocol) || url.username || url.password || !url.hostname) {
    throw new Error('Enter a website address without embedded credentials.');
  }
  return url.origin;
};

export function equal(a, b) {
  if (a?.length !== b?.length) return false;
  let diff = 0;
  for (let i = 0; i < a.length; i++) diff |= a[i] ^ b[i];
  return diff === 0;
}

export function checkedRandom(random, size) {
  const bytes = random(size);
  if (!(bytes instanceof Uint8Array) || bytes.length !== size) throw new Error('Secure randomness unavailable.');
  return Uint8Array.from(bytes);
}

export function generatePassword(random, size = 28) {
  const alphabet = 'ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789!@#$%^&*_-+=';
  if (!Number.isInteger(size) || size < 20 || size > 128) throw new Error('Choose 20–128 characters.');
  const limit = 256 - (256 % alphabet.length);
  // Rejection sampling avoids modulo bias and enforces one character of each class.
  for (;;) {
    let password = '';
    while (password.length < size) {
      const bytes = checkedRandom(random, 2 * size);
      for (const byte of bytes) {
        if (byte < limit && password.length < size) password += alphabet[byte % alphabet.length];
      }
      bytes.fill(0);
    }
    if (/[A-Z]/.test(password) && /[a-z]/.test(password) && /[0-9]/.test(password) &&
        /[^A-Za-z0-9]/.test(password)) return password;
  }
}

function passphraseBytes(passphrase, creating = false) {
  if (typeof passphrase !== 'string' || passphrase.length > 1024 ||
      (creating && Array.from(passphrase).length < MIN_PASSPHRASE_LENGTH) || passphrase.length === 0) {
    throw new Error(creating ? `Use a passphrase with at least ${MIN_PASSPHRASE_LENGTH} characters.` : 'Enter your vault passphrase.');
  }
  // Do not silently replace invalid UTF-16 surrogate pairs with U+FFFD.
  const encoded = utf8ToBytes(passphrase);
  if (utf8.decode(encoded) !== passphrase) throw new Error('Passphrase contains invalid Unicode.');
  return encoded;
}

const LABELS = ['catalogue', 'password', 'file', 'journal', 'transport'];

async function deriveRoot(passphrase, securityKey, salt, creating = false) {
  if (!isKey(securityKey)) throw new Error('Enter the 64-character security key.');
  const pass = passphraseBytes(passphrase, creating);
  const key = hexToBytes(securityKey);
  let mixed;
  try {
    mixed = hmac(sha256, key, pass);
    pass.fill(0);
    key.fill(0);
    return await argon2idAsync(mixed, salt, KDF);
  } finally {
    for (const bytes of [pass, key, mixed]) bytes?.fill(0);
  }
}

function keysFromRoot(root, vaultId) {
  return Object.fromEntries(LABELS.map(label => [label, hkdf(sha256, root, vaultId, name(label), 32)]));
}

// A device's local key file. It is never synced. It holds the vault root key
// twice: sealed under a key stretched from the passphrase alone, and sealed
// under a key derived from the security key alone. Either secret therefore
// opens this device's copy; the passphrase box also carries the security key
// so an unlocked device can still show it and make setup codes.
const KEYRING_MAGIC = utf8ToBytes('KSKEYS01');
const KEYRING_HEADER = 40;
const PASS_BOX = NONCE + 64 + 16;
const KEY_BOX = NONCE + 32 + 16;
export const KEYRING_BYTES = KEYRING_HEADER + PASS_BOX + KEY_BOX;

function keyringParts(bytes) {
  if (!(bytes instanceof Uint8Array) || bytes.length !== KEYRING_BYTES || !equal(bytes.subarray(0, 8), KEYRING_MAGIC)) {
    throw new Error('Unsupported or damaged Keyshoal key file.');
  }
  return {
    header: bytes.subarray(0, KEYRING_HEADER),
    id: bytes.subarray(8, 24),
    salt: bytes.subarray(24, KEYRING_HEADER),
    pass: bytes.subarray(KEYRING_HEADER, KEYRING_HEADER + PASS_BOX),
    key: bytes.subarray(KEYRING_HEADER + PASS_BOX)
  };
}

export function keyringVaultId(bytes) { return bytesToHex(keyringParts(bytes).id); }

async function passphraseKek(passphrase, salt, id, creating) {
  const pass = passphraseBytes(passphrase, creating);
  let stretched;
  try {
    stretched = await argon2idAsync(pass, salt, KDF);
    return hkdf(sha256, stretched, id, name('keyring/passphrase'), 32);
  } finally {
    pass.fill(0);
    stretched?.fill(0);
  }
}

function recoveryKek(securityKey, id) {
  if (!isKey(securityKey)) throw new Error('Enter the 64-character security key.');
  const key = hexToBytes(securityKey);
  try { return hkdf(sha256, key, id, name('keyring/recovery'), 32); }
  finally { key.fill(0); }
}

function seal(random, key, aad, plaintext) {
  const nonce = checkedRandom(random, NONCE);
  return concatBytes(nonce, xchacha20poly1305(key, nonce, aad).encrypt(plaintext));
}

function open(key, aad, sealed, message) {
  try { return xchacha20poly1305(key, sealed.subarray(0, NONCE), aad).decrypt(sealed.subarray(NONCE)); }
  catch { throw new Error(message); }
}

// Returns { root, securityKey } for a passphrase, or { root } for a security key.
export async function openKeyring(bytes, vaultId, { passphrase, securityKey }) {
  const parts = keyringParts(bytes);
  if (vaultId !== undefined && bytesToHex(parts.id) !== vaultId) throw new Error('This key file belongs to a different vault.');
  let kek, plain;
  try {
    if (passphrase !== undefined) {
      kek = await passphraseKek(passphrase, parts.salt, parts.id, false);
      plain = open(kek, concatBytes(parts.header, name('keyring/passphrase')), parts.pass, 'Wrong passphrase.');
      return { root: plain.slice(0, 32), securityKey: bytesToHex(plain.subarray(32)) };
    }
    kek = recoveryKek(securityKey, parts.id);
    plain = open(kek, concatBytes(parts.header, name('keyring/recovery')), parts.key, 'Wrong security key.');
    return { root: plain.slice() };
  } finally {
    kek?.fill(0);
    plain?.fill(0);
  }
}

function normalizedMeta(fields) {
  if (!fields || typeof fields !== 'object' || typeof fields.title !== 'string' ||
      !fields.title.trim() || fields.title.length > 128 || typeof fields.username !== 'string' ||
      fields.username.length > 512) throw new Error('Enter a title and a valid username.');
  return { title: fields.title.trim(), origin: allowedOrigin(fields.origin), username: fields.username };
}

function parse(bytes) {
  if (!(bytes instanceof Uint8Array) || bytes.length < HEADER + TAG || bytes.length > MAX_VAULT ||
      !equal(bytes.subarray(0, 8), MAGIC)) throw new Error('Unsupported or damaged Keyshoal vault.');
  return { raw: bytes, id: Uint8Array.from(bytes.subarray(8, 24)), salt: Uint8Array.from(bytes.subarray(24, 40)) };
}

function bodyEntries(raw) {
  const view = new DataView(raw.buffer, raw.byteOffset, raw.byteLength);
  const count = view.getUint32(40);
  const end = raw.length - TAG;
  if (count > MAX_ITEMS) throw new Error('Invalid vault record count.');
  const entries = new Map();
  let at = HEADER;
  let prev = '';
  for (let i = 0; i < count; i++) {
    if (at + 24 > end) throw new Error('Truncated vault record.');
    const id = bytesToHex(raw.subarray(at, at + 16));
    const metaLength = view.getUint32(at + 16);
    const passwordLength = view.getUint32(at + 20);
    if (id <= prev || metaLength < MIN_BOX || passwordLength < MIN_BOX ||
        metaLength > MAX_BOX || passwordLength > MAX_BOX || at + 24 + metaLength + passwordLength > end) {
      throw new Error('Invalid vault record.');
    }
    at += 24;
    const catalogue = Uint8Array.from(raw.subarray(at, at + metaLength));
    at += metaLength;
    const password = Uint8Array.from(raw.subarray(at, at + passwordLength));
    at += passwordLength;
    prev = id;
    entries.set(id, { catalogue, password });
  }
  if (at !== end) throw new Error('Unexpected vault data.');
  return entries;
}

function box(random, key, aad, value) {
  const plaintext = utf8ToBytes(JSON.stringify(value));
  try {
    const nonce = checkedRandom(random, NONCE);
    return concatBytes(nonce, xchacha20poly1305(key, nonce, aad).encrypt(plaintext));
  } finally {
    plaintext.fill(0);
  }
}

function unbox(key, aad, ciphertext) {
  const plaintext = xchacha20poly1305(key, ciphertext.subarray(0, NONCE), aad).decrypt(ciphertext.subarray(NONCE));
  try {
    return JSON.parse(utf8.decode(plaintext));
  } finally {
    plaintext.fill(0);
  }
}

// The catalogue and password boxes are separate. Only reveal() opens a password box.
export class Vault {
  #root;
  #keys;
  #id;
  #salt;
  #random;
  #records;
  constructor(root, id, salt, random, records = new Map()) {
    this.#root = Uint8Array.from(root);
    this.#keys = keysFromRoot(this.#root, id);
    this.#id = id;
    this.#salt = salt;
    this.#random = random;
    this.#records = records;
  }

  static async create(passphrase, random) {
    const id = checkedRandom(random, 16);
    const salt = checkedRandom(random, 16);
    const secret = checkedRandom(random, 32);
    const securityKey = bytesToHex(secret);
    secret.fill(0);
    const root = await deriveRoot(passphrase, securityKey, salt, true);
    try { return { vault: new Vault(root, id, salt, random), securityKey }; }
    finally { root.fill(0); }
  }

  static async unlock(bytes, passphrase, securityKey, random) {
    const { salt } = parse(bytes);
    const root = await deriveRoot(passphrase, securityKey, salt);
    try { return Vault.withRoot(bytes, root, random); }
    finally { root.fill(0); }
  }

  // Opens a vault from a root key unsealed from this device's key file.
  static withRoot(bytes, root, random) {
    const { raw, id, salt } = parse(bytes);
    const vault = new Vault(root, id, salt, random);
    try {
      vault.replace(raw);
      return vault;
    } catch (error) {
      vault.close();
      throw error;
    }
  }

  get vaultId() { return bytesToHex(this.#id); }

  // Seals this vault's root key into a new local key file. Pass creating=true
  // for a passphrase the user just chose, so it must meet the creation rules.
  async sealKeyring(passphrase, securityKey, creating = false) {
    this.#requireOpen();
    const salt = checkedRandom(this.#random, 16);
    const header = concatBytes(KEYRING_MAGIC, this.#id, salt);
    let key, plain, passKek, keyKek;
    try {
      if (!isKey(securityKey)) throw new Error('Enter the 64-character security key.');
      key = hexToBytes(securityKey);
      plain = concatBytes(this.#root, key);
      passKek = await passphraseKek(passphrase, salt, this.#id, creating);
      keyKek = recoveryKek(securityKey, this.#id);
      this.#requireOpen();
      return concatBytes(header,
        seal(this.#random, passKek, concatBytes(header, name('keyring/passphrase')), plain),
        seal(this.#random, keyKek, concatBytes(header, name('keyring/recovery')), this.#root));
    } finally {
      for (const bytes of [key, plain, passKek, keyKek]) bytes?.fill(0);
    }
  }

  #requireOpen() {
    if (!this.#keys) throw new Error('Unlock your vault first.');
  }

  #read(bytes) {
    this.#requireOpen();
    const { raw, id, salt } = parse(bytes);
    const end = raw.length - TAG;
    if (!equal(this.#id, id) || !equal(this.#salt, salt) ||
        !equal(hmac(sha256, this.#keys.file, raw.subarray(0, end)), raw.subarray(end))) {
      throw new Error('Wrong security key or passphrase, or the vault is damaged.');
    }
    return bodyEntries(raw);
  }

  #serialize(records) {
    this.#requireOpen();
    if (records.size > MAX_ITEMS) throw new Error('The vault has too many entries.');
    let size = HEADER + TAG;
    for (const { catalogue, password } of records.values()) size += 24 + catalogue.length + password.length;
    if (size > MAX_VAULT) throw new Error('The vault reached its size limit.');
    const out = new Uint8Array(size);
    const view = new DataView(out.buffer);
    out.set(MAGIC);
    out.set(this.#id, 8);
    out.set(this.#salt, 24);
    view.setUint32(40, records.size);
    let at = HEADER;
    for (const id of [...records.keys()].sort()) {
      const { catalogue, password } = records.get(id);
      out.set(hexToBytes(id), at);
      view.setUint32(at + 16, catalogue.length);
      view.setUint32(at + 20, password.length);
      at += 24;
      out.set(catalogue, at);
      at += catalogue.length;
      out.set(password, at);
      at += password.length;
    }
    out.set(hmac(sha256, this.#keys.file, out.subarray(0, at)), at);
    return out;
  }

  bytes() { return this.#serialize(this.#records); }
  revision(bytes = this.bytes()) { return bytesToHex(sha256(bytes)); }
  validate(bytes) { this.#read(bytes); }
  replace(bytes) { this.#records = this.#read(bytes); }
  #aad(label, id) { return concatBytes(name(label), this.#id, hexToBytes(id)); }

  catalogue() {
    this.#requireOpen();
    return [...this.#records].map(([id, record]) => ({
      id, stamp: this.recordStamp(id), ...normalizedMeta(unbox(this.#keys.catalogue, this.#aad('catalogue', id), record.catalogue))
    }));
  }

  recordStamp(id) {
    this.#requireOpen();
    const record = this.#records.get(id);
    if (!record) throw new Error('That login no longer exists.');
    return this.revision(concatBytes(record.catalogue, record.password));
  }

  reveal(id) {
    this.#requireOpen();
    const record = this.#records.get(id);
    if (!record) throw new Error('That login no longer exists.');
    return unbox(this.#keys.password, this.#aad('password', id), record.password);
  }

  withLogin(fields, id = undefined) {
    this.#requireOpen();
    const meta = normalizedMeta(fields);
    if (typeof fields.password !== 'string' || fields.password.length < 1 || fields.password.length > 1024) {
      throw new Error('Enter a password of 1–1024 characters.');
    }
    if (id !== undefined && !this.#records.has(id)) throw new Error('That login no longer exists.');
    if (id === undefined) {
      do { id = bytesToHex(checkedRandom(this.#random, 16)); } while (this.#records.has(id));
    }
    const records = new Map(this.#records);
    records.set(id, {
      catalogue: box(this.#random, this.#keys.catalogue, this.#aad('catalogue', id), meta),
      password: box(this.#random, this.#keys.password, this.#aad('password', id), fields.password)
    });
    return { bytes: this.#serialize(records), id };
  }

  withoutLogin(id) {
    this.#requireOpen();
    if (!this.#records.has(id)) throw new Error('That login no longer exists.');
    const records = new Map(this.#records);
    records.delete(id);
    return this.#serialize(records);
  }

  // Replica storage uses the same authenticated, independently sealed record
  // boxes. The empty snapshot only carries the vault's authenticated header.
  bootstrap() { return this.#serialize(new Map()); }

  encryptedRecords() {
    this.#requireOpen();
    return [...this.#records].map(([id, record]) => ({
      id, box: this.#serialize(new Map([[id, record]]))
    }));
  }

  sealRecord(fields, id) {
    this.#requireOpen();
    if (!isId(id)) throw new Error('Invalid record ID.');
    const meta = normalizedMeta(fields);
    if (typeof fields.password !== 'string' || fields.password.length < 1 || fields.password.length > 1024) {
      throw new Error('Enter a password of 1–1024 characters.');
    }
    return this.#serialize(new Map([[id, {
      catalogue: box(this.#random, this.#keys.catalogue, this.#aad('catalogue', id), meta),
      password: box(this.#random, this.#keys.password, this.#aad('password', id), fields.password)
    }]]));
  }

  readRecord(bytes, id, mode = 'validate') {
    const records = this.#read(bytes);
    const record = records.get(id);
    if (records.size !== 1 || !record) throw new Error('Invalid encrypted record.');
    if (mode === 'catalogue') {
      return normalizedMeta(unbox(this.#keys.catalogue, this.#aad('catalogue', id), record.catalogue));
    }
    if (mode === 'password') return unbox(this.#keys.password, this.#aad('password', id), record.password);
  }

  journalTag(domain, bytes) {
    this.#requireOpen();
    return hmac(sha256, this.#keys.journal, concatBytes(name(domain), bytes));
  }

  wrapPacket(domain, bytes, binding = new Uint8Array()) {
    this.#requireOpen();
    const nonce = checkedRandom(this.#random, NONCE);
    return concatBytes(nonce, xchacha20poly1305(this.#keys.transport, nonce, concatBytes(name(domain), binding)).encrypt(bytes));
  }

  unwrapPacket(domain, packet, binding = new Uint8Array()) {
    this.#requireOpen();
    if (!(packet instanceof Uint8Array) || packet.length < NONCE + 16) throw new Error('Invalid packet.');
    return xchacha20poly1305(this.#keys.transport, packet.subarray(0, NONCE), concatBytes(name(domain), binding))
      .decrypt(packet.subarray(NONCE));
  }

  close() {
    if (this.#keys) Object.values(this.#keys).forEach(key => key.fill(0));
    this.#root?.fill(0);
    this.#root = null;
    this.#keys = null;
    this.#records.clear();
  }
}
