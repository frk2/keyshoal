import assert from 'node:assert/strict';
import path from 'node:path';
import { instance, executable, createVault, addLogin, evidence } from './smoke-utils.mjs';
import { link, sync, settled, edit, scanSetup, wait, row } from './peer-ui-utils.mjs';
import { fixtureServer, openChrome } from './chrome-fixture.mjs';

const run = await instance();
const packagedChrome = executable && path.join(path.dirname(executable), 'chrome');
let chrome, server, peer;
try {
  server = await fixtureServer(run.folder);
  const { origin, port } = server;
  await createVault(run.page);
  await run.page.getByRole('button', { name: 'Devices', exact: true }).click();
  const pause = run.page.getByRole('button', { name: 'Pause sync', exact: true });
  if (await pause.isVisible()) await pause.click();
  await run.page.locator('#sync-badge').filter({ hasText: 'Offline' }).waitFor();
  await run.page.getByRole('button', { name: 'Vault', exact: true }).click();
  const password = await addLogin(run.page, origin);
  chrome = await openChrome({ folder: run.folder, env: run.env, packagedChrome });
  const { page, action } = chrome;
  let popup = await action(origin + '/', 'Choose a login to fill.');
  await popup.screenshot('01-select-login');
  await popup.fill();
  await popup.waitStatus('Filled. Review');
  assert.equal(await page.getByLabel('Username').inputValue(), 'demo-login');
  assert.equal(await page.getByLabel('Password').inputValue(), password);
  assert.equal(page.url(), origin + '/');
  await popup.screenshot('02-filled-awaiting-review');
  await popup.close();
  assert.equal(await page.getByLabel('Password').getAttribute('type'), 'password');
  await evidence(page, 'chrome-03-filled-form-masked.png');
  popup = await action('https://localhost:' + port + '/', 'No saved login for this exact website.');
  assert.equal(await page.getByLabel('Password').inputValue(), '');
  await popup.screenshot('04-wrong-origin');
  await popup.close();
  for (const pathname of ['/external', '/register']) {
    popup = await action(origin + pathname, 'Choose a login to fill.');
    await popup.fill();
    await popup.waitStatus('Nothing was filled');
    assert.equal(await page.getByLabel('Password').inputValue(), '');
    await popup.screenshot(pathname === '/external' ? '05-unsafe-target' : '06-registration-field');
    await popup.close();
  }

  // Exercise the real extension against a conflict produced by two offline
  // edits, not a mocked native-host response.
  peer = await instance();
  await link(peer, await scanSetup(run));
  await sync(run, 'Resume');
  await Promise.all([settled(run, 1), settled(peer, 1)]);
  await sync(run, 'Pause');
  await sync(peer, 'Pause');
  await edit(run, 'Demo login', 'Edited on desktop');
  const chosenPassword = await edit(peer, 'Demo login', 'Edited on peer');
  await sync(run, 'Resume');
  await sync(peer, 'Resume');
  await run.page.locator('#sync-badge').filter({ hasText: '1 conflict' }).waitFor(wait);
  popup = await action(origin + '/', 'Resolve this login’s conflict in Keyshoal before filling it.');
  assert.equal(await page.getByLabel('Password').inputValue(), '');
  await popup.screenshot('07-conflict-blocked');
  await popup.close();
  await row(run.page, 'Conflict').click(wait);
  await run.page.locator('#conflict-versions section').filter({ hasText: 'Edited on peer' })
    .getByRole('button', { name: /Keep version/ }).click(wait);
  await run.page.getByRole('heading', { name: 'Edited on peer', exact: true }).waitFor(wait);
  popup = await action(origin + '/', 'Choose a login to fill.');
  await popup.fill();
  await popup.waitStatus('Filled. Review');
  assert.equal(await page.getByLabel('Password').inputValue(), chosenPassword);
  await popup.screenshot('08-fills-resolved-login');
  await popup.close();

  await run.page.getByRole('button', { name: 'Delete', exact: true }).click();
  await run.page.getByRole('button', { name: 'Delete login', exact: true }).click();
  await run.page.getByRole('heading', { name: 'No logins yet' }).waitFor();
  popup = await action(origin + '/', 'No saved login for this exact website.');
  assert.equal(await page.getByLabel('Password').inputValue(), '');
  await popup.screenshot('09-deleted-login-unavailable');
  await popup.close();
  await run.page.getByRole('button', { name: 'Lock', exact: true }).click();
  await run.page.getByRole('heading', { name: 'Unlock Keyshoal' }).waitFor();
  popup = await action(origin + '/', 'Open and unlock the Keyshoal desktop app first.');
  assert.equal(await page.getByLabel('Password').inputValue(), '');
  await popup.screenshot('10-locked-vault');
  console.log('Chrome smoke passed: real action popup, native messaging, offline exact-origin fill, no auto-submit, and rejection for a cross-origin form, registration form, wrong origin, conflicted login, deleted login and locked vault. Fill works after resolving the conflict.');
} finally {
  await chrome?.browser.close();
  await server?.close();
  try { chrome?.uninstall?.(); } finally {
    try { await peer?.close(); } finally { await run.close(); }
  }
}
