import assert from 'node:assert/strict';
import test from 'node:test';
import { randomBytes } from 'node:crypto';
import { Replica, vaultIdOf } from '@keyshoal/vault/replica';
import { KEYRING_BYTES, keyringVaultId, openKeyring } from '@keyshoal/vault';

const pass = 'Synthetic keyring fixture only';
const fields = { title: 'Fixture login', origin: 'https://fixture.example.test', username: 'fixture', password: 'fixture original' };
function save(at, patch = {}, id) {
  const result = at.withLogin({ ...fields, ...patch }, id);
  at.replace(result.bytes);
  return result.id;
}
function pull(at, from) {
  const request = at.request();
  const applied = at.integrate(request, from.answer(request));
  if (applied.bytes) at.replace(applied.bytes);
}

test('a device key file unlocks with the passphrase alone and never stores a secret in the clear', async () => {
  const { vault, securityKey } = await Replica.create(pass, randomBytes);
  const id = save(vault);
  const data = vault.bytes();
  const keyring = await vault.sealKeyring(pass, securityKey, true);
  vault.close();
  assert.equal(keyring.length, KEYRING_BYTES);
  assert.equal(keyringVaultId(keyring), vaultIdOf(data));
  for (const value of [pass, securityKey, Buffer.from(securityKey, 'hex')]) assert.equal(Buffer.from(keyring).includes(value), false);

  const { vault: opened, securityKey: remembered } = await Replica.unlockWithPassphrase(data, keyring, pass, randomBytes);
  assert.equal(remembered, securityKey);
  assert.equal(opened.reveal(id), fields.password);
  opened.close();
  await assert.rejects(Replica.unlockWithPassphrase(data, keyring, pass + '!', randomBytes), /Wrong passphrase/);
  // The vault file alone still needs both secrets, as before.
  (await Replica.unlock(data, pass, securityKey, randomBytes)).close();
  await assert.rejects(Replica.unlock(data, pass, randomBytes(32).toString('hex'), randomBytes), /Wrong security key or passphrase/);
});

test('the security key alone opens the key file; tampering and another vault are refused', async () => {
  const { vault, securityKey } = await Replica.create(pass, randomBytes);
  const data = vault.bytes();
  const keyring = await vault.sealKeyring(pass, securityKey, true);
  vault.close();
  (await Replica.unlockWithKey(data, keyring, securityKey, randomBytes)).close();
  await assert.rejects(Replica.unlockWithKey(data, keyring, randomBytes(32).toString('hex'), randomBytes), /Wrong security key/);
  await assert.rejects(Replica.unlockWithKey(data, keyring, 'not a key', randomBytes), /64-character/);
  // The header binds both boxes; each box is authenticated on its own.
  const altered = at => { const copy = Uint8Array.from(keyring); copy[at] ^= 1; return copy; };
  await assert.rejects(openKeyring(altered(30), undefined, { securityKey }), /Wrong security key/);
  await assert.rejects(openKeyring(altered(30), undefined, { passphrase: pass }), /Wrong passphrase/);
  await assert.rejects(openKeyring(altered(60), undefined, { passphrase: pass }), /Wrong passphrase/);
  await assert.rejects(openKeyring(altered(KEYRING_BYTES - 3), undefined, { securityKey }), /Wrong security key/);
  const other = await Replica.create(pass, randomBytes);
  await assert.rejects(Replica.unlockWithPassphrase(other.vault.bytes(), keyring, pass, randomBytes), /different vault/);
  other.vault.close();
  await assert.rejects(openKeyring(keyring.subarray(1), undefined, { passphrase: pass }), /damaged Keyshoal key file/);
});

test('a joined replica gets its own key file and the same keys, so it keeps syncing', async () => {
  const { vault: a, securityKey } = await Replica.create(pass, randomBytes);
  const b = await Replica.join(a.bootstrap(), pass, securityKey, randomBytes);
  const keyring = await b.sealKeyring(pass, securityKey);
  const stored = b.bytes();
  b.close();
  const { vault: reopened } = await Replica.unlockWithPassphrase(stored, keyring, pass, randomBytes);
  const id = save(a);
  pull(reopened, a);
  assert.equal(reopened.reveal(id), fields.password);
  a.close(); reopened.close();
});

test('recovery moves current logins, including both sides of a conflict, into a new vault', async () => {
  const { vault: a, securityKey } = await Replica.create(pass, randomBytes);
  const b = await Replica.join(a.bootstrap(), pass, securityKey, randomBytes);
  const kept = save(a, { title: 'Kept login', password: 'kept secret' });
  const removed = save(a, { title: 'Removed login' });
  const shared = save(a, { title: 'Shared login' });
  pull(b, a);
  a.replace(a.withoutLogin(removed));
  save(a, { title: 'Shared login', password: 'edited on A' }, shared);
  save(b, { title: 'Shared login', password: 'edited on B' }, shared);
  pull(a, b);
  assert.equal(a.catalogue().find(item => item.id === shared).conflict, true);
  const data = a.bytes();
  const keyring = await a.sealKeyring(pass, securityKey, true);
  a.close(); b.close();

  const newPass = 'A brand new fixture passphrase';
  await assert.rejects(Replica.recover(data, keyring, randomBytes(32).toString('hex'), newPass, randomBytes), /Wrong security key/);
  await assert.rejects(Replica.recover(data, keyring, securityKey, 'too short', randomBytes), /at least 10 characters/);
  const result = await Replica.recover(data, keyring, securityKey, newPass, randomBytes);
  assert.equal(result.moved, 3);
  assert.notEqual(result.securityKey, securityKey);
  assert.notEqual(result.vault.vaultId, vaultIdOf(data));
  const byTitle = Object.fromEntries(result.vault.catalogue().map(item => [item.title, result.vault.reveal(item.id)]));
  assert.deepEqual(Object.keys(byTitle).sort(), ['Kept login', 'Shared login (version 1)', 'Shared login (version 2)']);
  assert.equal(byTitle['Kept login'], 'kept secret');
  assert.deepEqual([byTitle['Shared login (version 1)'], byTitle['Shared login (version 2)']].sort(), ['edited on A', 'edited on B']);
  assert.ok(result.vault.catalogue().every(item => item.id !== kept));

  const fresh = result.vault.bytes();
  const freshKeys = await result.vault.sealKeyring(newPass, result.securityKey, true);
  result.vault.close();
  (await Replica.unlockWithPassphrase(fresh, freshKeys, newPass, randomBytes)).vault.close();
  await assert.rejects(Replica.unlockWithPassphrase(fresh, freshKeys, pass, randomBytes), /Wrong passphrase/);
  await assert.rejects(Replica.unlock(fresh, newPass, securityKey, randomBytes), /Wrong security key or passphrase/);
});
