// The Chrome half of the autofill smoke tests: a synthetic HTTPS login page,
// a disposable Chrome profile with the unpacked extension, a check of the
// native host registration, and a driver for the real action popup. The
// WinUI test (chrome-smoke-winui.mjs) uses all of it; the GTK test
// (gtk/chrome_smoke.mjs) has its own popup driver; both take the extension
// ID and host manifest from chrome-extension.mjs.
import assert from 'node:assert/strict';
import path from 'node:path';
import { execFileSync } from 'node:child_process';
import { cpSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:https';
import { chromium } from 'playwright';
import { extensionId, hostManifest } from './chrome-extension.mjs';
import { setTimeout as delay } from 'node:timers/promises';

const windows = process.platform === 'win32';
const xdotool = (...args) => execFileSync(process.env.KEYSHOAL_XDOTOOL || 'xdotool', args, { encoding: 'utf8', timeout: 5000 }).trim();

export async function poll(check, message, timeout = 5000) {
  const until = Date.now() + timeout;
  do {
    const result = await check();
    if (result) return result;
    await delay(75);
  } while (Date.now() < until);
  throw new Error(message);
}

/** The HTTPS fixture site on 127.0.0.1 with a self-signed certificate. */
export async function fixtureServer(folder) {
  const cert = path.join(folder, 'fixture-cert.pem');
  const key = path.join(folder, 'fixture-key.pem');
  execFileSync(process.env.KEYSHOAL_TEST_OPENSSL || 'openssl', ['req', '-x509', '-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:P-256', '-nodes',
    '-subj', '/CN=localhost', '-addext', 'subjectAltName=IP:127.0.0.1,DNS:localhost',
    '-days', '1', '-keyout', key, '-out', cert], { stdio: 'ignore' });
  const server = createServer({ cert: readFileSync(cert), key: readFileSync(key) }, (req, res) => {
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
  const port = server.address().port;
  return { server, port, origin: 'https://127.0.0.1:' + port, close: () => server.close() };
}

/**
 * Opens Chrome with the extension. `packagedChrome` is the package's chrome
 * folder (extension, relay and host manifest), or undefined to use the
 * repository's extension and the relay from `cargo build -p
 * keyshoal-chrome-host` (target/debug).
 *
 * On Windows the app registered the relay when it started
 * (Keyshoal.Core/ChromeSetup.cs): this checks that registration and adds none.
 * On Linux it registers the relay in the disposable profile, as a developer
 * would; the GTK test checks the package's system-wide registration.
 */
export async function openChrome({ folder, env, packagedChrome }) {
  const extension = packagedChrome ? path.join(packagedChrome, 'extension') : path.resolve('extension');
  const hostFile = name => packagedChrome ? path.join(packagedChrome, name) : path.resolve('target', 'debug', name);
  const cdpAction = windows || process.env.KEYSHOAL_TEST_CDP_ACTION === '1';
  const id = extensionId(extension);
  const profile = path.join(folder, 'browser');
  let uninstall;
  if (windows) {
    assert.ok(packagedChrome, 'The WinUI smoke uses the packaged app, which registers the relay.');
    const manifest = path.join(packagedChrome, 'com.keyshoal.desktop.json');
    assert.deepEqual(JSON.parse(readFileSync(manifest, 'utf8')), hostManifest('keyshoal-chrome-host.exe', id));
    const key = 'HKCU\\Software\\Google\\Chrome\\NativeMessagingHosts\\com.keyshoal.desktop';
    const registered = execFileSync('reg.exe', ['query', key, '/ve'], { encoding: 'utf8', windowsHide: true });
    assert.match(registered, /REG_SZ\s+(.+?)\s*$/m);
    assert.equal(path.resolve(registered.match(/REG_SZ\s+(.+?)\s*$/m)[1]).toLowerCase(), path.resolve(manifest).toLowerCase(),
      'Keyshoal did not register its own host manifest with Chrome.');
    uninstall = () => execFileSync('reg.exe', ['delete', key, '/f'], { windowsHide: true, stdio: 'ignore' });
  } else {
    const dir = path.join(folder, 'packaged-host');
    mkdirSync(dir, { recursive: true });
    const relay = path.join(dir, 'keyshoal-chrome-host');
    cpSync(hostFile('keyshoal-chrome-host'), relay);
    mkdirSync(path.join(profile, 'NativeMessagingHosts'), { recursive: true });
    writeFileSync(path.join(profile, 'NativeMessagingHosts', 'com.keyshoal.desktop.json'), JSON.stringify(hostManifest(relay, id)));
  }
  const browser = await chromium.launchPersistentContext(profile, {
    channel: 'chromium', headless: false, viewport: { width: 750, height: 535 },
    ignoreDefaultArgs: ['--disable-extensions'], ignoreHTTPSErrors: true, env: {
      ...env, XDG_SESSION_TYPE: 'x11'
    },
    args: [
      ...(windows ? [] : ['--ozone-platform=x11']),
      ...(cdpAction ? ['--enable-unsafe-extension-debugging'] : []),
      '--disable-extensions-except=' + extension, '--load-extension=' + extension
    ]
  });
  try {
    const page = browser.pages()[0];
    const inspect = await browser.newCDPSession(page);
    const browserCDP = cdpAction ? await browser.browser().newBrowserCDPSession() : null;
    if (windows) {
      // Chrome gave the unpacked extension the ID its key fixes.
      const { extensions } = await browserCDP.send('Extensions.getExtensions');
      assert.equal(extensions.find(candidate => candidate.name === 'Keyshoal')?.id, id);
    }
    const popupUrl = 'chrome-extension://' + id + '/popup.html';

    // Opens the real action popup on `url` and waits until it shows `text`.
    async function action(url, text) {
      await page.goto(url);
      await page.bringToFront();
      if (browserCDP) {
        const { targetInfos } = await browserCDP.send('Target.getTargets', { filter: [{ type: 'tab', exclude: false }] });
        assert.equal(targetInfos.length, 1, 'The browser smoke uses a single disposable tab.');
        await browserCDP.send('Extensions.triggerAction', { id, targetId: targetInfos[0].targetId });
      } else {
        const win = xdotool('search', '--sync', '--name', 'Keyshoal Chrome fixture').split('\n').at(-1);
        xdotool('windowfocus', '--sync', win);
        xdotool('key', '--clearmodifiers', 'alt+shift+k');
      }
      // Chrome action popups are browser-owned targets and do not appear in
      // Playwright's normal BrowserContext pages, so inspect that real target.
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
          if (!process.env.KEYSHOAL_EVIDENCE) return;
          const result = await command('Page.captureScreenshot', { format: 'png' });
          mkdirSync(process.env.KEYSHOAL_EVIDENCE, { recursive: true });
          writeFileSync(path.join(process.env.KEYSHOAL_EVIDENCE, 'chrome-' + name + '.png'), Buffer.from(result.data, 'base64'));
        },
        close: async () => {
          inspect.off('Target.receivedMessageFromTarget', listener);
          if (browserCDP) await inspect.send('Target.closeTarget', { targetId: target.targetId });
          else xdotool('key', 'Escape');
          await poll(async () => !(await inspect.send('Target.getTargets')).targetInfos.some(
            info => info.targetId === target.targetId
          ), 'The action popup did not close.');
        }
      };
    }
    return { browser, page, action, uninstall };
  } catch (error) {
    try { uninstall?.(); } finally { await browser.close(); }
    throw error;
  }
}
