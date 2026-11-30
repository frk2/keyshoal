// The Chrome autofill smoke test against the GTK app: the real extension's
// action popup, the Rust relay (crates/keyshoal-chrome-host), and the app's
// Unix socket bridge answering with the core's fill_answer.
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
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:https';
import { tmpdir } from 'node:os';
import { createInterface } from 'node:readline';
import { setTimeout as delay } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';
import { extensionId, hostManifest } from '../chrome-extension.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, '../..');
const packaged = process.env.KEYSHOAL_TEST_CHROME_DIR;
const extension = packaged ? path.join(packaged, 'extension') : path.join(repo, 'extension');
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

// The extension's ID is fixed by the "key" in its manifest.
const id = extensionId(extension);
let browser, server;
try {
  const run = await start('run', { KEYSHOAL_IDLE_LOCK_SECONDS: '0' });

  const cert = path.join(folder, 'fixture-cert.pem');
  const key = path.join(folder, 'fixture-key.pem');
  execFileSync(process.env.KEYSHOAL_TEST_OPENSSL || 'openssl', ['req', '-x509', '-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:P-256', '-nodes',
    '-subj', '/CN=localhost', '-addext', 'subjectAltName=IP:127.0.0.1,DNS:localhost',
    '-days', '1', '-keyout', key, '-out', cert], { stdio: 'ignore' });
  server = createServer({ cert: readFileSync(cert), key: readFileSync(key) }, (req, res) => {
    const other = req.url === '/external' ? 'https://localhost:1/collect' : '/submit';
    const autocomplete = req.url === '/register' ? 'new-password' : 'current-password';
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(`<!doctype html><meta name="viewport" content="width=device-width"><title>Keyshoal Chrome fixture</title>
      <style>
        body { margin: 0; background: #eef2f7; color: #152036; font: 16px/1.5 system-ui, sans-serif; }
        main { max-width: 400px; margin: 60px auto; padding: 28px 36px; background: white; border: 1px solid #c7d2e1; border-radius: 12px; }
        h1 { margin: 4px 0 12px; font-size: 26px; }
        p { margin: 0 0 12px; color: #465570; }
        label { display: block; margin: 12px 0; font-weight: 600; }
        input { display: block; box-sizing: border-box; width: 100%; margin-top: 4px; padding: 8px 10px; font: inherit; border: 1px solid #8796ad; border-radius: 6px; }
        button { padding: 8px 14px; font: inherit; color: white; background: #254799; border: 0; border-radius: 6px; }
      </style>
      <main><p>SYNTHETIC TEST SITE</p><h1>Keyshoal Chrome fixture</h1><p>Autofill puts the login in these fields. It does not submit the form.</p>
      <form method="post" action="${other}">
      <label>Username<input autocomplete="username" type="email"></label>
      <label>Password<input autocomplete="${autocomplete}" type="password"></label>
      <button type="submit">Sign in</button></form></main>`);
  });
  await new Promise((resolve, reject) => {
    server.on('error', reject);
    server.listen(0, '127.0.0.1', resolve);
  });

  const profile = path.join(folder, 'browser');
  if (packaged) {
    // What the package installed: nothing is registered by hand.
    const installed = JSON.parse(readFileSync('/etc/opt/chrome_for_testing/native-messaging-hosts/com.keyshoal.desktop.json', 'utf8'));
    assert.deepEqual(installed, hostManifest(path.join(packaged, 'keyshoal-chrome-host'), id));
    for (const dir of ['/etc/opt/chrome', '/etc/chromium']) {
      assert.deepEqual(JSON.parse(readFileSync(dir + '/native-messaging-hosts/com.keyshoal.desktop.json', 'utf8')), installed, dir);
    }
    assert.ok(!existsSync(path.join(profile, 'NativeMessagingHosts')));
  } else {
    // A developer's checkout: the relay from cargo, registered in this profile.
    execFileSync('cargo', ['build', '--locked', '-p', 'keyshoal-chrome-host'], { cwd: repo, stdio: 'inherit' });
    const hostDir = path.join(folder, 'host');
    mkdirSync(hostDir);
    const relay = path.join(hostDir, 'keyshoal-chrome-host');
    cpSync(path.join(repo, 'target', 'debug', 'keyshoal-chrome-host'), relay);
    mkdirSync(path.join(profile, 'NativeMessagingHosts'), { recursive: true });
    writeFileSync(path.join(profile, 'NativeMessagingHosts', 'com.keyshoal.desktop.json'), JSON.stringify(hostManifest(relay, id)));
  }

  const port = server.address().port;
  const origin = 'https://127.0.0.1:' + port;
  await flow('run', 'create_vault');
  await flow('run', 'set_paused', true);
  await flow('run', 'add_login', 'Local login', '', 'demo-login');
  const password = 'Fixture-password-1';

  browser = await chromium.launchPersistentContext(profile, {
    channel: 'chromium', headless: false, viewport: { width: 750, height: 535 },
    ignoreDefaultArgs: ['--disable-extensions'], ignoreHTTPSErrors: true, env: {
      ...process.env, DISPLAY: run.display, XDG_RUNTIME_DIR: run.runtime, XDG_SESSION_TYPE: 'x11'
    },
    args: [
      '--ozone-platform=x11', '--enable-unsafe-extension-debugging',
      '--disable-extensions-except=' + extension, '--load-extension=' + extension
    ]
  });
  const page = browser.pages()[0];
  const inspect = await browser.newCDPSession(page);
  const browserCDP = await browser.browser().newBrowserCDPSession();
  const popupUrl = 'chrome-extension://' + id + '/popup.html';
  async function poll(check, message) {
    const until = Date.now() + 5000;
    do {
      const result = await check();
      if (result) return result;
      await delay(75);
    } while (Date.now() < until);
    throw new Error(message);
  }
  async function action(url, text) {
    await page.goto(url);
    await page.bringToFront();
    const { targetInfos } = await browserCDP.send('Target.getTargets', { filter: [{ type: 'tab', exclude: false }] });
    assert.equal(targetInfos.length, 1, 'The browser smoke uses a single disposable tab.');
    await browserCDP.send('Extensions.triggerAction', { id, targetId: targetInfos[0].targetId });
    // The action popup is a browser-owned target outside Playwright's pages.
    const target = await poll(async () => (await inspect.send('Target.getTargets')).targetInfos.find(
      info => info.url === popupUrl
    ), 'The Chrome action popup did not open.');
    const { sessionId } = await inspect.send('Target.attachToTarget', { targetId: target.targetId });
    let counter = 0;
    const pending = new Map();
    const listener = event => {
      if (event.sessionId !== sessionId) return;
      const reply = JSON.parse(event.message);
      pending.get(reply.id)?.(reply);
    };
    inspect.on('Target.receivedMessageFromTarget', listener);
    async function command(method, params = {}) {
      const id = ++counter;
      let timer;
      const answer = new Promise((resolve, reject) => {
        pending.set(id, resolve);
        timer = setTimeout(() => reject(new Error(method + ' timed out')), 5000);
      });
      try {
        await inspect.send('Target.sendMessageToTarget', { sessionId, message: JSON.stringify({ id, method, params }) });
        const reply = await answer;
        if (reply.error) throw new Error(reply.error.message);
        return reply.result;
      } finally { clearTimeout(timer); pending.delete(id); }
    }
    const evaluate = async expression => {
      const result = await command('Runtime.evaluate', { expression, returnByValue: true });
      if (result.exceptionDetails) throw new Error('Popup evaluation failed.');
      return result.result.value;
    };
    const popupStatus = () => evaluate('document.querySelector("#status")?.textContent');
    const waitStatus = text => poll(async () => (await popupStatus())?.includes(text), 'The popup did not show: ' + text)
      .catch(async error => { throw new Error(error.message + ' (status: ' + await popupStatus() + ')'); });
    await waitStatus(text);
    return {
      waitStatus,
      fill: () => evaluate('document.querySelector("#entries button").click()'),
      screenshot: async name => {
        if (!evidence) return;
        const result = await command('Page.captureScreenshot', { format: 'png' });
        mkdirSync(evidence, { recursive: true });
        writeFileSync(path.join(evidence, 'chrome-' + name + '.png'), Buffer.from(result.data, 'base64'));
      },
      close: async () => {
        inspect.off('Target.receivedMessageFromTarget', listener);
        await inspect.send('Target.closeTarget', { targetId: target.targetId });
        await poll(async () => !(await inspect.send('Target.getTargets')).targetInfos.some(
          info => info.targetId === target.targetId
        ), 'The action popup did not close.');
      }
    };
  }
  const shot = async name => {
    if (evidence) await page.screenshot({ path: path.join(evidence, name) });
  };

  let popup = await action(origin + '/', 'No saved login for this exact website.');
  assert.equal(await page.getByLabel('Password').inputValue(), '');
  await popup.screenshot('00-website-less-not-offered');
  await popup.close();
  console.log('ok - Chrome does not offer a login saved without a website');

  await flow('run', 'add_login', 'Demo login', origin, 'demo-login');
  popup = await action(origin + '/', 'Choose a login to fill.');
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
  console.log('ok - the GTK app fills an exact HTTPS origin through the Rust relay, without submitting');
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
    popup = await action(origin + pathname, 'Choose a login to fill.');
    await popup.fill();
    await popup.waitStatus('Nothing was filled');
    assert.equal(await page.getByLabel('Password').inputValue(), '');
    await popup.screenshot(pathname === '/external' ? '05-unsafe-target' : '06-registration-field');
    await popup.close();
  }
  console.log('ok - nothing is filled for another origin, a cross-origin form or a registration form');

  // A real conflict from two offline edits on two GTK replicas.
  await start('peer', { KEYSHOAL_IDLE_LOCK_SECONDS: '0' });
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
  popup = await action(origin + '/', 'Choose a login to fill.');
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
  console.log('GTK Chrome smoke passed: real action popup, native messaging through the Rust relay (keyshoal-chrome-host), exact-origin fill without submit, and refusal for a cross-origin form, registration form, wrong origin, conflicted login, deleted login and locked vault.');
} finally {
  await browser?.close();
  await server?.close();
  driver.stdin.end();
  await new Promise(resolve => driver.once('exit', resolve));
  rmSync(folder, { recursive: true, force: true });
}
