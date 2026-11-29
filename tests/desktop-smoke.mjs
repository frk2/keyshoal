import assert from 'node:assert/strict';
import { readFileSync, statSync } from 'node:fs';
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
  async function unlock(inputKey) {
    await page.locator('#passphrase').fill(pass);
    await page.locator('#key').fill(inputKey);
    await page.getByRole('button', { name: 'Unlock vault' }).click();
  }
  await unlock('0'.repeat(64));
  await page.getByText(/Wrong security key or passphrase/).waitFor();
  await unlock(key);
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
  console.log('Desktop smoke passed: reject 9-character passphrase, create and reopen with 10 characters, generate, mask/reveal/hide, copy, private ciphertext, reject wrong key, search, edit, delete, native bridge ready.');
} finally {
  await run.close();
}
