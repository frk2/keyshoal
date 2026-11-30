// The Chrome autofill smoke test against the GTK app: the real extension's
// action popup, the Rust relay (crates/keyshoal-chrome-host), and the app's
// Unix socket bridge answering with the core's fill_answer. The Chrome half
// (fixture site, profile, popup driver and the write flows) is
// ../chrome-fixture.mjs, shared with the WinUI test.
//
// Run under a private D-Bus session:
//   dbus-run-session -- node tests/gtk/chrome_smoke.mjs
// KEYSHOAL_TEST_BINARY: the app (default target/debug/keyshoal).
// KEYSHOAL_TEST_CHROME_DIR: the installed package's chrome folder
//   (/usr/lib/keyshoal/chrome). The test then registers nothing: Chrome must
//   find the relay through the host manifest the package put in
//   /etc/opt/chrome_for_testing (Playwright's Chromium is Chrome for Testing).
//   Without it the test uses extension/, builds the relay with cargo
//   (target/debug/keyshoal-chrome-host) and registers it in the test profile,
//   as a developer would.
import assert from 'node:assert/strict';
import path from 'node:path';
import { execFileSync, spawn } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { extensionId, hostManifest } from '../chrome-extension.mjs';
import { chromeWriteFlows, fixtureServer, identityFlows, openChrome } from '../chrome-fixture.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, '../..');
const packaged = process.env.KEYSHOAL_TEST_CHROME_DIR;
const evidence = process.env.KEYSHOAL_EVIDENCE;
const folder = mkdtempSync(path.join(process.env.KEYSHOAL_TEST_TMP || tmpdir(), 'ks-gtk-chrome-'));

// --- The GTK apps, through tests/gtk/serve.py ---------------------------------
const driver = spawn('python3', [path.join(here, 'serve.py')], { stdio: ['pipe', 'pipe', 'inherit'] });
const replies = createInterface({ input: driver.stdout });
const waiting = [];
replies.on('line', line => waiting.shift()?.(JSON.parse(line)));
async function gtk(op, name, fn, ...args) {
  const reply = await new Promise(resolve => {
    waiting.push(resolve);
    driver.stdin.write(JSON.stringify({ op, name, fn, args }) + '\n');
  });
  if (!reply.ok) throw new Error(`${name}: ${op} ${fn ?? ''} failed: ${reply.error}\n${reply.screen ?? ''}`);
  return reply.result;
}
const start = async (name, env = {}) => {
  const reply = await new Promise(resolve => {
    waiting.push(resolve);
    driver.stdin.write(JSON.stringify({ op: 'start', name, env }) + '\n');
  });
  if (!reply.ok) throw new Error(reply.error);
  return reply.result;
};
const flow = (name, fn, ...args) => gtk('call', name, fn, ...args);
const app = (name, fn, ...args) => gtk('app', name, fn, ...args);
const find = (name, ...args) => gtk('find', name, undefined, ...args);

let chrome, server;
try {
  const run = await start('run', { KEYSHOAL_IDLE_LOCK_SECONDS: '0' });
  // Both apps start before Chrome: finding a new app on the accessibility
  // bus while Chrome is on it can take longer than the driver waits.
  await start('peer', { KEYSHOAL_IDLE_LOCK_SECONDS: '0' });
  server = await fixtureServer(folder);
  const { origin, port } = server;
  if (packaged) {
    // What the package installed: nothing is registered by hand.
    const id = extensionId(path.join(packaged, 'extension'));
    const installed = JSON.parse(readFileSync('/etc/opt/chrome_for_testing/native-messaging-hosts/com.keyshoal.desktop.json', 'utf8'));
    assert.deepEqual(installed, hostManifest(path.join(packaged, 'keyshoal-chrome-host'), id));
    for (const dir of ['/etc/opt/chrome', '/etc/chromium']) {
      assert.deepEqual(JSON.parse(readFileSync(dir + '/native-messaging-hosts/com.keyshoal.desktop.json', 'utf8')), installed, dir);
    }
    assert.ok(!existsSync(path.join(folder, 'browser', 'NativeMessagingHosts')));
  } else {
    // A developer's checkout: the relay from cargo, registered in the profile by openChrome.
    execFileSync('cargo', ['build', '--locked', '-p', 'keyshoal-chrome-host'], { cwd: repo, stdio: 'inherit' });
  }
  await flow('run', 'create_vault');
  await flow('run', 'set_paused', true);
  await flow('run', 'add_login', 'Local login', '', 'demo-login');
  const password = 'Fixture-password-1';

  chrome = await openChrome({
    folder, packagedChrome: packaged, cdp: true, register: !packaged,
    env: { ...process.env, DISPLAY: run.display, XDG_RUNTIME_DIR: run.runtime }
  });
  const { page, inspect, action } = chrome;
  const shot = async name => {
    if (evidence) await page.screenshot({ path: path.join(evidence, name) });
  };

  let popup = await action(origin + '/', 'No saved login for this exact website.');
  assert.equal(await page.getByLabel('Password').inputValue(), '');
  await popup.screenshot('00-website-less-not-offered');
  await popup.close();
  console.log('ok - Chrome does not offer a login saved without a website');

  await flow('run', 'add_login', 'Demo login', origin, 'demo-login');
  popup = await action(origin + '/', 'Choose a login. Keyshoal fills it and signs in.');
  await popup.screenshot('01-select-login');
  await popup.fill();
  await popup.waitStatus('Filled. Review');
  assert.equal(await page.getByLabel('Username').inputValue(), 'demo-login');
  assert.equal(await page.getByLabel('Password').inputValue(), password);
  assert.equal(page.url(), origin + '/');
  await popup.screenshot('02-filled-awaiting-review');
  await popup.close();
  assert.equal(await page.getByLabel('Password').getAttribute('type'), 'password');
  await shot('chrome-03-filled-form-masked.png');
  console.log('ok - the GTK app fills an exact HTTPS origin through the Rust relay; Fill only does not submit');
  // The Chrome dialog now says Chrome connected, and the setup steps are gone.
  await app('run', 'menu', 'Chrome…');
  await find('run', 'label', undefined, 'Connected · last request at');
  if (packaged) await find('run', 'label', 'Installed for Google Chrome and Chromium');
  await app('run', 'gone', 'label', 'Add the extension');
  // Chrome shares the app's display: move it aside for the screenshot.
  const { windowId, bounds } = await inspect.send('Browser.getWindowForTarget');
  await inspect.send('Browser.setWindowBounds', { windowId, bounds: { left: 4000, top: 0 } });
  await app('run', 'screenshot', 'chrome-dialog-connected');
  await inspect.send('Browser.setWindowBounds', { windowId, bounds: { left: bounds.left, top: bounds.top } });
  await app('run', 'click', 'Close');
  await app('run', 'gone', 'label', null, 'Connected · last request at');
  console.log('ok - the Chrome dialog shows that Chrome connected');
  popup = await action('https://localhost:' + port + '/', 'No saved login for this exact website.');
  assert.equal(await page.getByLabel('Password').inputValue(), '');
  await popup.screenshot('04-wrong-origin');
  await popup.close();
  for (const pathname of ['/external', '/register']) {
    popup = await action(origin + pathname, 'Choose a login');
    await popup.fill();
    await popup.waitStatus('Nothing was filled');
    assert.equal(await page.getByLabel('Password').inputValue(), '');
    await popup.screenshot(pathname === '/external' ? '05-unsafe-target' : '06-registration-field');
    await popup.close();
  }
  console.log('ok - nothing is filled for another origin, a cross-origin form or a registration form');

  // A real conflict from two offline edits on two GTK replicas.
  const code = await flow('run', 'setup_code');
  await flow('peer', 'join', code);
  await flow('run', 'set_paused', false);
  await flow('peer', 'wait_login', 'Demo login');
  await flow('run', 'wait_status', 'Synced · 1 device', 90);
  await flow('run', 'set_paused', true);
  await flow('peer', 'set_paused', true);
  await flow('run', 'edit_login', 'Demo login', 'Edited on desktop');
  const chosenPassword = await flow('peer', 'edit_login', 'Demo login', 'Edited on peer');
  await flow('run', 'set_paused', false);
  await flow('peer', 'set_paused', false);
  await flow('run', 'wait_status', 'Synced · 1 device · 1 conflict', 90);
  popup = await action(origin + '/', 'Resolve this login’s conflict in Keyshoal before filling it.');
  assert.equal(await page.getByLabel('Password').inputValue(), '');
  await popup.screenshot('07-conflict-blocked');
  await popup.close();
  const conflicted = (await flow('run', 'row_titles')).find(title => title.startsWith('Edited on'));
  await app('run', 'select_row', conflicted);
  await flow('run', 'keep_version', 'Edited on peer');
  popup = await action(origin + '/', 'Choose a login');
  await popup.fill();
  await popup.waitStatus('Filled. Review');
  assert.ok(await page.getByLabel('Password').inputValue() === chosenPassword, 'Fill gave the wrong version.');
  await popup.screenshot('08-fills-resolved-login');
  await popup.close();
  console.log('ok - a conflicted login is not filled; after choosing a version it fills that version');

  await flow('run', 'set_paused', true);
  await app('run', 'select_row', 'Edited on peer');
  await app('run', 'click', 'Delete');
  await app('run', 'click', 'Delete login');
  await app('run', 'gone', 'heading', 'Edited on peer');
  assert.deepEqual(await flow('run', 'row_titles'), ['Local login']);
  popup = await action(origin + '/', 'No saved login for this exact website.');
  assert.equal(await page.getByLabel('Password').inputValue(), '');
  await popup.screenshot('09-deleted-login-unavailable');
  await popup.close();
  await flow('run', 'lock');
  popup = await action(origin + '/', 'Open and unlock the Keyshoal desktop app first.');
  assert.equal(await page.getByLabel('Password').inputValue(), '');
  await popup.screenshot('10-locked-vault');
  await popup.close();
  console.log('ok - a deleted login and a locked vault fill nothing');

  await flow('run', 'unlock');
  await chromeWriteFlows({
    chrome, server, prefix: 'gtk-', desktop: {
      titles: () => flow('run', 'row_titles'),
      notice: text => find('run', 'label', text),
      history: (title, count) => flow('run', 'password_history', title, count),
      chromeWrites: async on => {
        await app('run', 'menu', 'Let Chrome save logins');
        await find('run', 'label', on ? 'Chrome can save logins and remember sign-in forms.' : 'Chrome can no longer save logins or remember sign-in forms.');
      }
    }
  });
  await identityFlows({
    chrome, server, prefix: 'gtk-', desktop: {
      setIdentity: (given, family, email) => flow('run', 'set_identity', given, family, email),
      notice: text => find('run', 'label', text)
    }
  });
  console.log('GTK Chrome smoke passed: real action popup, native messaging through the Rust relay (keyshoal-chrome-host), exact-origin fill, Fill only without submit, and refusal for a cross-origin form, registration form, wrong origin, conflicted login, deleted login and locked vault; then saving a typed login, the toolbar badge, Sign in with the remembered form, no submit for a changed form, two-step sign-in, a generated login on a sign-up form, updating a typed password, a change-password page with password history, the duplicate check and the Chrome writes setting; then the owner\'s identity: Fill name and email on one form without traps or submit, two forms, and a sign-up form with the email as username.');
} finally {
  await chrome?.browser.close();
  await server?.close();
  driver.stdin.end();
  await new Promise(resolve => driver.once('exit', resolve));
  rmSync(folder, { recursive: true, force: true });
}
