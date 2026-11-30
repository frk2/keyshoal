// The Chrome autofill smoke test against the WinUI app (apps/windows). The
// Chrome half is chrome-fixture.mjs, as in gtk/chrome_smoke.mjs; the app is driven
// through UI Automation by `Keyshoal.UiTests drive`. Fixed test secrets only.
//
//   KEYSHOAL_TEST_PACKAGE=<extracted ZIP>\keyshoal-winui-x64\Keyshoal.exe
//   KEYSHOAL_TEST_DRIVER=<path to Keyshoal.UiTests.dll>
//   node tests/chrome-smoke-winui.mjs
import assert from 'node:assert/strict';
import path from 'node:path';
import { execFileSync, spawn } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { chromeWriteFlows, fixtureServer, identityFlows, openChrome } from './chrome-fixture.mjs';

const executable = path.resolve(process.env.KEYSHOAL_TEST_PACKAGE ?? '');
const driver = path.resolve(process.env.KEYSHOAL_TEST_DRIVER ?? '');
const evidence = process.env.KEYSHOAL_EVIDENCE;
assert.ok(process.platform === 'win32', 'The WinUI Chrome smoke runs on Windows.');
const PASSWORD = 'fixture-password-chrome';

/** Starts Keyshoal.exe with its own vault folder; returns { pid, drive, close }. */
function launch(folder, name) {
  const env = { ...process.env, KEYSHOAL_DATA_DIR: path.join(folder, name, 'Keyshoal') };
  mkdirSync(path.join(folder, name), { recursive: true });
  const child = spawn(executable, [], { env, stdio: 'ignore', cwd: path.dirname(executable) });
  const drive = (...args) => {
    const output = execFileSync('dotnet', [driver, 'drive', '-pid', String(child.pid), '-name', name,
      ...(evidence ? ['-evidence', evidence] : []), ...args], { encoding: 'utf8', timeout: 180_000 });
    const last = output.trim().split('\n').at(-1);
    return last.startsWith('result: ') ? last.slice(8) : '';
  };
  return {
    pid: child.pid, env, drive,
    get exitCode() { return child.exitCode; },
    close: async () => {
      if (child.exitCode !== null) return;
      try { drive('close'); } catch { child.kill(); }
      await new Promise(resolve => { child.exitCode !== null ? resolve() : child.once('exit', resolve); setTimeout(resolve, 8000); });
      if (child.exitCode === null) child.kill();
    }
  };
}

const folder = mkdtempSync(path.join(tmpdir(), 'ks-chrome-'));
let chrome, server, app, peer;
try {
  server = await fixtureServer(folder);
  const { origin, port } = server;
  app = launch(folder, 'chrome-app');
  app.drive('create-vault');
  app.drive('pause-sync');
  app.drive('add-login', 'Demo login', origin, 'demo-login', PASSWORD);
  // Keyshoal registered itself with Chrome when it started; Chrome has not called yet.
  let settings = app.drive('chrome-status', ...(evidence ? ['chrome-winui-00-settings-before.png'] : []));
  assert.match(settings, /^Registered with Chrome for your account\..*\| Chrome hasn't connected since Keyshoal started\. \| steps shown$/);
  chrome = await openChrome({ folder, env: app.env, packagedChrome: path.join(path.dirname(executable), 'chrome') });
  const { page, action } = chrome;

  let popup = await action(origin + '/', 'Choose a login. Keyshoal fills it and signs in.');
  await popup.screenshot('winui-01-select-login');
  await popup.fill();
  await popup.waitStatus('Filled. Review');
  assert.equal(await page.getByLabel('Username').inputValue(), 'demo-login');
  assert.equal(await page.getByLabel('Password').inputValue(), PASSWORD);
  assert.equal(page.url(), origin + '/');
  await popup.screenshot('winui-02-filled-awaiting-review');
  await popup.close();
  settings = app.drive('chrome-status', ...(evidence ? ['chrome-winui-02b-settings-connected.png'] : []));
  assert.match(settings, /\| Connected · last request at \d\d:\d\d:\d\d \| steps hidden$/);
  assert.equal(await page.getByLabel('Password').getAttribute('type'), 'password');
  if (evidence) await page.screenshot({ path: path.join(evidence, 'chrome-winui-03-filled-form-masked.png') });
  popup = await action('https://localhost:' + port + '/', 'No saved login for this exact website.');
  assert.equal(await page.getByLabel('Password').inputValue(), '');
  await popup.screenshot('winui-04-wrong-origin');
  await popup.close();
  for (const pathname of ['/external', '/register']) {
    popup = await action(origin + pathname, 'Choose a login');
    await popup.fill();
    await popup.waitStatus('Nothing was filled');
    assert.equal(await page.getByLabel('Password').inputValue(), '');
    await popup.screenshot(pathname === '/external' ? 'winui-05-unsafe-target' : 'winui-06-registration-field');
    await popup.close();
  }

  // A real conflict from two offline edits on two replicas.
  const code = app.drive('setup-code');
  peer = launch(folder, 'chrome-peer');
  peer.drive('join', code);
  app.drive('resume-sync');
  peer.drive('wait-login', 'Demo login');
  app.drive('wait-status', 'Synced · 1 device');
  app.drive('pause-sync');
  peer.drive('pause-sync');
  app.drive('edit-login', 'Demo login', 'Edited on desktop', 'fixture-password-desktop');
  peer.drive('edit-login', 'Demo login', 'Edited on peer', 'fixture-password-peer');
  app.drive('resume-sync');
  peer.drive('resume-sync');
  app.drive('wait-status', '1 conflict');
  popup = await action(origin + '/', 'Resolve this login’s conflict in Keyshoal before filling it.');
  assert.equal(await page.getByLabel('Password').inputValue(), '');
  await popup.screenshot('winui-07-conflict-blocked');
  await popup.close();
  app.drive('resolve', 'Edited on peer');
  popup = await action(origin + '/', 'Choose a login');
  await popup.fill();
  await popup.waitStatus('Filled. Review');
  assert.equal(await page.getByLabel('Password').inputValue(), 'fixture-password-peer');
  await popup.screenshot('winui-08-fills-resolved-login');
  await popup.close();

  app.drive('delete-login', 'Edited on peer');
  popup = await action(origin + '/', 'No saved login for this exact website.');
  assert.equal(await page.getByLabel('Password').inputValue(), '');
  await popup.screenshot('winui-09-deleted-login-unavailable');
  await popup.close();

  await chromeWriteFlows({
    chrome, server, prefix: 'winui-', desktop: {
      titles: () => JSON.parse(app.drive('titles')),
      notice: text => app.drive('wait-notice', text),
      history: (title, count) => JSON.parse(app.drive('history', title, String(count))),
      chromeWrites: on => app.drive('chrome-writes', on ? 'on' : 'off')
    }
  });
  await identityFlows({
    chrome, server, prefix: 'winui-', desktop: {
      setIdentity: (given, family, email) => app.drive('identity', given, family, email, ...(evidence ? ['chrome-winui-34-identity-settings.png'] : [])),
      notice: text => app.drive('wait-notice', text)
    }
  });

  app.drive('lock');
  popup = await action(origin + '/', 'Open and unlock the Keyshoal desktop app first.');
  assert.equal(await page.getByLabel('Password').inputValue(), '');
  await popup.screenshot('winui-10-locked-vault');
  console.log('WinUI Chrome smoke passed: the app registers itself with Chrome and Settings shows the connection, real action popup, native messaging through the WinUI broker, exact-origin fill, Fill only without submit, and rejection for a cross-origin form, registration form, wrong origin, conflicted login, deleted login and locked vault. Fill works after resolving the conflict. Saving a typed login, the toolbar badge, Sign in with the remembered form, no submit for a changed form, two-step sign-in, a generated login on a sign-up form, updating a typed password, a change-password page with password history, the duplicate check and the Chrome writes setting work through the WinUI app, and so do the owner\'s identity in Settings, its email as a new login\'s username, Fill name and email, and a sign-up form filled with it.');
} catch (error) {
  // Correlate WinUI's event-log crashes with the app under test, and
  // distinguish exits during the smoke from exits during cleanup.
  for (const instance of [app, peer].filter(Boolean)) {
    console.error(`Keyshoal PID ${instance.pid}: ${instance.exitCode === null ? 'still running' : 'exited with code ' + instance.exitCode}`);
  }
  throw error;
} finally {
  await chrome?.browser.close();
  await server?.close();
  try { chrome?.uninstall?.(); } finally {
    try { await peer?.close(); } finally {
      try { await app?.close(); } finally { rmSync(folder, { recursive: true, force: true, maxRetries: 15, retryDelay: 100 }); }
    }
  }
}
