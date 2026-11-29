import assert from 'node:assert/strict';
import { existsSync, readFileSync, rmSync, statSync } from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { instance, createVault, addLogin, evidence } from './smoke-utils.mjs';

const pass = 'Fixture42!';
const run = await instance();
const { page, env } = run;
const shot = file => evidence(page, 'desktop-' + file + '.png', run.app);
try {
  const tooShort = pass.slice(1);
  await page.locator('#passphrase').fill(tooShort);
  await page.locator('#confirm').fill(tooShort);
  await page.getByRole('button', { name: 'Create vault' }).click();
  await page.getByText('Use a passphrase with at least 10 characters.', { exact: true }).waitFor();
  await shot('01-create-vault');
  const key = await createVault(page, pass);
  const secret = await addLogin(page, 'https://login.example.test', 'Demo account', () => shot('02-add-login'));
  assert.equal(await page.locator('#secret').textContent(), '••••••••••••');
  await shot('03-saved-login');
  await page.getByRole('button', { name: 'Reveal' }).click();
  await page.waitForFunction(expected => document.getElementById('secret').textContent === expected, secret);
  await page.getByRole('button', { name: 'Hide', exact: true }).click();
  assert.equal(await page.locator('#secret').textContent(), '••••••••••••');
  await page.getByRole('button', { name: 'Copy password', exact: true }).click();
  await page.getByText('Copied. Keyshoal clears this clipboard value', { exact: false }).waitFor();
  await shot('04-copy-masked');
  const file = path.join(env.KEYSHOAL_DATA_DIR || path.join(env.XDG_CONFIG_HOME, 'keyshoal'), 'logins.vault');
  const binary = readFileSync(file);
  for (const text of [secret, key, pass, 'Demo account', 'demo-login', 'https://login.example.test']) {
    assert.equal(binary.includes(text), false);
  }
  if (process.platform === 'win32') {
    execFileSync(process.env.KEYSHOAL_TEST_POWERSHELL || 'powershell.exe', ['-NoProfile', '-File', path.resolve('tests/check-windows-vault-acl.ps1'), file],
      { windowsHide: true, stdio: 'inherit', timeout: 12000 });
  } else assert.equal(statSync(file).mode & 0o777, 0o600);
  await page.getByRole('button', { name: 'Devices' }).click();
  assert.match(await page.locator('#bridge-status').textContent(), /bridge is ready/);
  await shot('05-devices-and-chrome');
  await page.getByRole('button', { name: 'Lock', exact: true }).click();
  await page.getByRole('heading', { name: 'Unlock Keyshoal' }).waitFor();
  assert.equal(await page.getByText('Demo account', { exact: true }).count(), 0);
  await shot('06-locked');
  // Day to day, the passphrase alone unlocks this device.
  assert.equal(await page.locator('#key').isVisible(), false);
  const keyFile = path.join(path.dirname(file), 'logins.keys');
  const keyring = readFileSync(keyFile);
  for (const text of [key, pass, Buffer.from(key, 'hex')]) assert.equal(keyring.includes(text), false);
  if (process.platform !== 'win32') assert.equal(statSync(keyFile).mode & 0o777, 0o600);
  async function unlock(inputPass, inputKey) {
    await page.locator('#passphrase').fill(inputPass);
    if (inputKey) await page.locator('#key').fill(inputKey);
    await page.getByRole('button', { name: 'Unlock vault' }).click();
  }
  await unlock(pass + 'x');
  await page.getByText('Wrong passphrase.', { exact: true }).waitFor();
  await unlock(pass);
  await page.getByRole('searchbox', { name: 'Search logins' }).fill('demo account');
  await page.locator('#items button').filter({ hasText: 'Demo account' }).click();
  await shot('07-search');
  await page.getByRole('searchbox', { name: 'Search logins' }).fill('');
  await page.getByRole('button', { name: 'Edit', exact: true }).click();
  await page.getByLabel('Title').fill('Edited account');
  assert.equal(await page.getByLabel('Password', { exact: true }).getAttribute('type'), 'password');
  await shot('08-edit-login');
  await page.getByRole('button', { name: 'Save login' }).click();
  await page.getByRole('heading', { name: 'Edited account' }).waitFor();
  await page.getByRole('button', { name: 'Delete', exact: true }).click();
  await page.getByText('Delete this login from the vault?', { exact: true }).waitFor();
  await shot('09-confirm-delete');
  await page.getByRole('button', { name: 'Delete login' }).click();
  await page.getByRole('heading', { name: 'No logins yet' }).waitFor();
  await shot('10-deleted');

  // A vault restored without its key file needs both secrets once.
  rmSync(keyFile);
  await page.getByRole('button', { name: 'Lock', exact: true }).click();
  await page.getByRole('heading', { name: 'Unlock Keyshoal' }).waitFor();
  await page.locator('#key').waitFor();
  await page.getByText('Enter the passphrase and security key once', { exact: false }).waitFor();
  await shot('11-key-needed-once');
  await unlock(pass, key);
  await page.getByRole('heading', { name: 'No logins yet' }).waitFor();
  assert.ok(existsSync(keyFile));
  const recoveredSecret = await addLogin(page, 'https://recover.example.test', 'Recovered account');

  // A lost passphrase: the security key moves the logins into a new vault.
  await page.getByRole('button', { name: 'Lock', exact: true }).click();
  await page.getByRole('button', { name: 'Forgot passphrase?' }).click();
  await page.getByRole('heading', { name: 'Recover your vault' }).waitFor();
  const newPass = 'Recovered fixture 42';
  async function recover(inputKey) {
    await page.locator('#key').fill(inputKey);
    await page.getByLabel('New passphrase', { exact: true }).fill(newPass);
    await page.getByLabel('Confirm new passphrase').fill(newPass);
    await page.getByRole('button', { name: 'Recover vault' }).click();
  }
  await recover('1'.repeat(64));
  await page.getByText('Wrong security key.', { exact: true }).waitFor();
  await shot('12-recover-vault');
  await recover(key);
  const newKey = await page.locator('#backup-value').textContent({ timeout: 15_000 });
  assert.match(newKey, /^[a-f0-9]{64}$/);
  assert.notEqual(newKey, key);
  await page.getByText(/^Recovered 1 login into a new vault/).waitFor();
  await page.getByRole('button', { name: 'I saved my security key' }).click();
  await page.locator('#items button').filter({ hasText: 'Recovered account' }).click();
  await page.getByRole('button', { name: 'Reveal' }).click();
  await page.waitForFunction(expected => document.getElementById('secret').textContent === expected, recoveredSecret);
  await page.getByRole('button', { name: 'Hide', exact: true }).click();
  await shot('13-recovered');
  await page.getByRole('button', { name: 'Lock', exact: true }).click();
  await unlock(pass);
  await page.getByText('Wrong passphrase.', { exact: true }).waitFor();
  await unlock(newPass);
  await page.getByRole('heading', { name: 'Logins' }).waitFor();

  // Delete the whole vault from the locked screen.
  await page.getByRole('button', { name: 'Lock', exact: true }).click();
  await page.getByRole('button', { name: 'Delete vault…' }).click();
  await page.getByRole('heading', { name: 'Delete this vault?' }).waitFor();
  await page.locator('#delete-word').fill('remove');
  await page.getByRole('button', { name: 'Delete vault', exact: true }).click();
  await page.getByText('Type delete to confirm.', { exact: true }).waitFor();
  assert.ok(existsSync(file));
  await page.locator('#delete-word').fill('delete');
  await shot('14-confirm-delete-vault');
  await page.getByRole('button', { name: 'Delete vault', exact: true }).click();
  await page.getByRole('heading', { name: 'Create your vault' }).waitFor();
  assert.equal(existsSync(file), false);
  assert.equal(existsSync(keyFile), false);
  await shot('15-vault-deleted');
  console.log('Desktop smoke passed: reject 9-character passphrase, create with 10 characters, generate, mask/reveal/hide, copy, private ciphertext and key file, passphrase-only unlock, reject wrong passphrase, search, edit, delete login, key needed once without a key file, recover with the security key into a new vault, reject wrong key, delete the vault, native bridge ready.');
} finally {
  await run.close();
}
