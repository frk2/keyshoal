// The Chrome half of the autofill smoke tests: a synthetic HTTPS site that
// records form posts, a disposable Chrome profile with the unpacked
// extension, a check of the native host registration, a driver for the real
// action popup, and the write flows both apps run. The GTK test
// (gtk/chrome_smoke.mjs) and the WinUI test (chrome-smoke-winui.mjs) share
// it; both take the extension ID and host manifest from chrome-extension.mjs.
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

const fixtureStyle = `<style>
        body { margin: 0; background: #eef2f7; color: #152036; font: 16px/1.5 system-ui, sans-serif; }
        main { max-width: 400px; margin: 60px auto; padding: 28px 36px; background: white; border: 1px solid #c7d2e1; border-radius: 12px; }
        h1 { margin: 4px 0 12px; font-size: 26px; }
        p { margin: 0 0 12px; color: #465570; }
        label { display: block; margin: 12px 0; font-weight: 600; }
        input:not([type=checkbox]) { display: block; box-sizing: border-box; width: 100%; margin-top: 4px; padding: 8px 10px; font: inherit; border: 1px solid #8796ad; border-radius: 6px; }
        button { padding: 8px 14px; font: inherit; color: white; background: #254799; border: 0; border-radius: 6px; }
        [hidden] { display: none !important; }
      </style>`;
const fixturePage = (heading, note, body) => `<!doctype html><meta name="viewport" content="width=device-width"><title>Keyshoal Chrome fixture</title>${fixtureStyle}
      <main><p>SYNTHETIC TEST SITE</p><h1>${heading}</h1><p>${note}</p>${body}</main>`;

/** The fixture pages, by path. */
function fixtureHtml(url) {
  const signin = (action, autocomplete) => fixturePage('Keyshoal Chrome fixture', 'Sign in. Keyshoal fills these fields and, when it knows this form, submits it.',
    `<form method="post" action="${action}">
      <label>Username<input name="login" autocomplete="username" type="text"></label>
      <label>Password<input name="pass" autocomplete="${autocomplete}" type="password"></label>
      <button type="submit">Sign in</button></form>`);
  switch (url) {
    case '/external': return signin('https://localhost:1/collect', 'current-password');
    case '/register': return signin('/submit', 'new-password');
    // The same sign-in, rebuilt: other field names and two buttons.
    case '/changed': return fixturePage('Keyshoal Chrome fixture', 'This sign-in form changed since Keyshoal learned it.',
      `<form method="post" action="/submit">
      <label>Username<input name="user_v2" autocomplete="username" type="text"></label>
      <label>Password<input name="pw_v2" autocomplete="current-password" type="password"></label>
      <button type="submit">Continue</button> <button type="submit" formaction="/submit?cancel">Cancel</button></form>`);
    // A two-step sign-in in one page, as many identity providers have.
    case '/two-step': return fixturePage('Keyshoal Chrome fixture', 'Two-step sign-in: the username first, then the password.',
      `<form id="first"><label>Username<input name="identifier" autocomplete="username" type="text"></label>
      <button type="submit">Next</button></form>
      <form id="second" method="post" action="/submit" hidden><input type="hidden" name="login">
      <label>Password<input name="pass" autocomplete="current-password" type="password"></label>
      <button type="submit">Sign in</button></form>
      <script>
        document.getElementById('first').addEventListener('submit', event => {
          event.preventDefault();
          document.querySelector('#second [name=login]').value = document.querySelector('[name=identifier]').value;
          setTimeout(() => { document.getElementById('first').hidden = true; document.getElementById('second').hidden = false; }, 300);
        });
      </script>`);
    case '/change-password': return fixturePage('Keyshoal Chrome fixture', 'Change your password. Keyshoal makes the new one and keeps the old one in its history.',
      `<form method="post" action="/password-changed">
      <label>Current password<input name="current" autocomplete="current-password" type="password"></label>
      <label>New password<input name="next" autocomplete="new-password" type="password"></label>
      <label>Confirm new password<input name="confirm" autocomplete="new-password" type="password"></label>
      <button type="submit">Change password</button></form>`);
    case '/signup': return fixturePage('Keyshoal Chrome fixture', 'Create an account. Keyshoal generates the password, saves it, then fills it here.',
      `<form method="post" action="/signup-done">
      <label>Email<input name="email" autocomplete="email" type="email"></label>
      <label>Password<input name="new" autocomplete="new-password" type="password"></label>
      <label>Confirm password<input name="confirm" autocomplete="new-password" type="password"></label>
      <label><input type="checkbox" name="terms"> I accept the terms</label>
      <button type="submit">Create account</button></form>`);
    // A form for the owner's name and email, with traps a page could use to
    // collect more: a hidden field, one moved off the page, and a phone field.
    case '/newsletter': return fixturePage('Keyshoal Chrome fixture', 'Get the newsletter. Keyshoal fills your name and email when you ask it to.',
      `<form method="post" action="/subscribed">
      <label>First name<input autocomplete="given-name" name="fn" type="text"></label>
      <label>Last name<input name="last_name" type="text"></label>
      <label>Email<input name="contact" type="email"></label>
      <label>Phone<input name="phone" autocomplete="tel" type="tel"></label>
      <input name="email_copy" type="email" hidden>
      <input name="first_name" type="text" style="position:absolute;left:-9999px">
      <button type="submit">Subscribe</button></form>`);
    case '/two-forms': return fixturePage('Keyshoal Chrome fixture', 'Two forms that each ask for an email.',
      `<form id="news" method="post" action="/subscribed"><label>Newsletter email<input name="email" type="email"></label><button type="submit">Subscribe</button></form>
      <form id="support" method="post" action="/subscribed"><label>Support email<input name="email" type="email"></label><button type="submit">Send</button></form>`);
    case '/join-named': return fixturePage('Keyshoal Chrome fixture', 'Create an account with your name.',
      `<form method="post" action="/signup-done">
      <label>First name<input name="first" autocomplete="given-name" type="text"></label>
      <label>Last name<input name="last" autocomplete="family-name" type="text"></label>
      <label>Contact email<input name="contact" autocomplete="email" type="email"></label>
      <label>Username<input name="user" autocomplete="username" type="text"></label>
      <label>Password<input name="new" autocomplete="new-password" type="password"></label>
      <label>Confirm password<input name="confirm" autocomplete="new-password" type="password"></label>
      <button type="submit">Create account</button></form>`);
    // Sign-up forms without autocomplete="new-password", as many sites have:
    // one password field under a "Create account" button, and a password
    // with its confirmation.
    case '/join': return fixturePage('Keyshoal Chrome fixture', 'Join. This form marks no field as a new password.',
      `<form method="post" action="/signup-done">
      <label>Email<input name="email" type="email"></label>
      <label>Password<input name="password" type="password"></label>
      <button type="submit">Create account</button></form>`);
    case '/register-plain': return fixturePage('Keyshoal Chrome fixture', 'Register. This form marks no field as a new password.',
      `<form method="post" action="/signup-done">
      <label>Username<input name="user" type="text"></label>
      <label>Password<input name="pw" type="password"></label>
      <label>Repeat password<input name="pw2" type="password"></label>
      <button type="submit">Continue</button></form>`);
    // A sign-in form that marks nothing: no icon, no sign-up offer.
    case '/login-plain': return fixturePage('Keyshoal Chrome fixture', 'Sign in. This form marks nothing.',
      `<form method="post" action="/submit">
      <label>Username<input name="login" type="text"></label>
      <label>Password<input name="pass" type="password"></label>
      <button type="submit">Log in</button></form>`);
    default: return signin('/submit', 'current-password');
  }
}

/** The HTTPS fixture site on 127.0.0.1 with a self-signed certificate. Form posts land in `submissions`. */
export async function fixtureServer(folder) {
  const cert = path.join(folder, 'fixture-cert.pem');
  const key = path.join(folder, 'fixture-key.pem');
  execFileSync(process.env.KEYSHOAL_TEST_OPENSSL || 'openssl', ['req', '-x509', '-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:P-256', '-nodes',
    '-subj', '/CN=localhost', '-addext', 'subjectAltName=IP:127.0.0.1,DNS:localhost',
    '-days', '1', '-keyout', key, '-out', cert], { stdio: 'ignore' });
  const submissions = [];
  const server = createServer({ cert: readFileSync(cert), key: readFileSync(key) }, (req, res) => {
    if (req.method === 'POST') {
      let body = '';
      req.on('data', chunk => { body += chunk; });
      req.on('end', () => {
        const form = Object.fromEntries(new URLSearchParams(body));
        submissions.push({ host: req.headers.host, path: req.url, form });
        res.writeHead(200, { 'content-type': 'text/html' });
        res.end(fixturePage('Signed in', 'The fixture received the form.', ''));
      });
      return;
    }
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(fixtureHtml(req.url));
  });
  await new Promise((resolve, reject) => {
    server.on('error', reject);
    server.listen(0, '127.0.0.1', resolve);
  });
  const port = server.address().port;
  return { server, port, origin: 'https://127.0.0.1:' + port, other: 'https://localhost:' + port, submissions, close: () => server.close() };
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
 * would, unless `register` is false: the GTK test against the installed
 * package checks the package's system-wide registration instead. `cdp`
 * opens the popup through the DevTools protocol instead of Alt+Shift+K.
 */
export async function openChrome({ folder, env, packagedChrome, cdp = false, register = true }) {
  const extension = packagedChrome ? path.join(packagedChrome, 'extension') : path.resolve('extension');
  const hostFile = name => packagedChrome ? path.join(packagedChrome, name) : path.resolve('target', 'debug', name);
  const cdpAction = cdp || windows || process.env.KEYSHOAL_TEST_CDP_ACTION === '1';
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
  } else if (register) {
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
    // `url` null: the page as it is.
    async function action(url, text) {
      if (url) await page.goto(url);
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
      const click = selector => evaluate(`document.querySelector(${JSON.stringify(selector)}).click()`);
      return {
        waitStatus, evaluate, click,
        // The first login's buttons: fill only, or fill and sign in.
        fill: () => click('#entries .fillonly'),
        signIn: (title = null) => title
          ? evaluate(`[...document.querySelectorAll('#entries .signin')].find(b => b.firstChild.textContent === ${JSON.stringify(title)}).click()`)
          : click('#entries .signin'),
        // The add form: its title and username, then its button.
        add: (title, username) => evaluate(`(() => {
          document.querySelector('#title').value = ${JSON.stringify(title)};
          if (${JSON.stringify(username)} !== null) document.querySelector('#username').value = ${JSON.stringify(username)};
          document.querySelector('#save').click();
        })()`),
        addShown: () => evaluate('!document.querySelector("#add").hidden'),
        detail: () => evaluate('document.querySelector("#detail").textContent'),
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
    // The toolbar badge of the active tab, read in the extension's worker.
    async function badge() {
      const worker = browser.serviceWorkers().find(w => w.url().startsWith('chrome-extension://' + id + '/')) ??
        await browser.waitForEvent('serviceworker', { predicate: w => w.url().startsWith('chrome-extension://' + id + '/') });
      return worker.evaluate(async () => {
        const [tab] = await chrome.tabs.query({ active: true, lastFocusedWindow: true });
        return chrome.action.getBadgeText({ tabId: tab.id });
      });
    }
    return { browser, page, inspect, action, badge, uninstall, id };
  } catch (error) {
    try { uninstall?.(); } finally { await browser.close(); }
    throw error;
  }
}

/**
 * The flows that add to the vault, remember forms and submit, on the fixture's
 * second origin (`other`, which has no login yet). `desktop` drives the app:
 * `titles()` lists its logins, `notice(text)` waits for its notice of a
 * login Chrome added or changed, `history(title, count)` reveals a login's
 * previous passwords, `chromeWrites(on)` flips "Let Chrome save logins".
 * `prefix` names the screenshots.
 */
export async function chromeWriteFlows({ chrome, server, desktop, prefix = '' }) {
  const { page, action, badge } = chrome;
  const { other, submissions } = server;
  const shot = async name => {
    if (process.env.KEYSHOAL_EVIDENCE) await page.screenshot({ path: path.join(process.env.KEYSHOAL_EVIDENCE, 'chrome-' + prefix + name + '.png') });
  };
  const posted = async count => poll(() => submissions.length === count, 'The fixture did not receive the form.', 8000);
  const TYPED = 'Typed-password-on-the-page-1';

  // The badge: no login on this origin yet.
  await page.goto(other + '/');
  await poll(async () => (await badge()) === '', 'The badge shows a login for a new origin.');

  // 1. Save a login typed on the page, with its form.
  await page.getByLabel('Username').fill('typed-user');
  await page.getByLabel('Password').fill(TYPED);
  let popup = await action(null, 'No saved login. You’ve typed a password on this page.');
  await popup.screenshot(prefix + '11-save-typed');
  await popup.add('Typed login', null);
  await popup.waitStatus('Saved “Typed login” in Keyshoal.');
  await popup.screenshot(prefix + '12-saved-typed');
  await popup.close();
  await desktop.notice('Chrome added “Typed login”.');
  assert.ok((await desktop.titles()).includes('Typed login'));
  console.log('ok - a login typed on a page is saved to the vault from the popup, and the app shows it');

  // 2. The badge knows the site, and Sign in fills and submits the remembered form.
  await page.goto(other + '/');
  await poll(async () => (await badge()) === '1', 'The badge does not show the saved login.');
  const before = submissions.length;
  popup = await action(other + '/', 'Choose a login. Keyshoal fills it and signs in.');
  await popup.screenshot(prefix + '13-known-site');
  await popup.signIn();
  await popup.waitStatus('Signed in with “Typed login”.');
  await posted(before + 1);
  assert.deepEqual(submissions.at(-1).form, { login: 'typed-user', pass: TYPED });
  assert.equal(submissions.at(-1).path, '/submit');
  await popup.screenshot(prefix + '14-signed-in');
  await popup.close();
  console.log('ok - the toolbar badge counts the logins for the exact origin; Sign in fills the remembered form and submits it');

  // 3. A form that changed: filled, not submitted. Fill only never submits.
  popup = await action(other + '/changed', 'Choose a login.');
  await popup.signIn();
  await popup.waitStatus('Filled. Review the form before submitting.');
  assert.equal(await page.getByLabel('Password').inputValue(), TYPED);
  await delay(500);
  assert.equal(submissions.length, before + 1, 'A changed form was submitted.');
  await popup.screenshot(prefix + '15-changed-form-not-submitted');
  await popup.close();
  popup = await action(other + '/', 'Choose a login.');
  await popup.fill();
  await popup.waitStatus('Filled. Review the form before submitting.');
  assert.equal(await page.getByLabel('Password').inputValue(), TYPED);
  await delay(500);
  assert.equal(submissions.length, before + 1, 'Fill only submitted the form.');
  await popup.close();
  console.log('ok - a form that no longer matches is filled but not submitted, and Fill only never submits');

  // 4. A two-step sign-in in one page.
  popup = await action(other + '/two-step', 'Choose a login.');
  await popup.signIn();
  await popup.waitStatus('Signed in with “Typed login”.');
  await posted(before + 2);
  assert.deepEqual(submissions.at(-1).form, { login: 'typed-user', pass: TYPED });
  await popup.screenshot(prefix + '16-two-step-signed-in');
  await popup.close();
  console.log('ok - a two-step sign-in fills the username, continues, then fills the password and submits');

  // 5. A sign-up form: Keyshoal generates, saves, then fills. It does not submit.
  popup = await action(other + '/signup', 'This page has a sign-up form.');
  await popup.screenshot(prefix + '17-signup-offer');
  await popup.add('New account', 'new-user@example.test');
  await popup.waitStatus('Saved “New account” and filled the form.');
  await popup.screenshot(prefix + '18-signup-saved-and-filled');
  await popup.close();
  const generated = await page.getByLabel('Password', { exact: true }).inputValue();
  assert.equal(generated.length, 28);
  assert.equal(await page.getByLabel('Confirm password').inputValue(), generated);
  assert.equal(await page.getByLabel('Email').inputValue(), 'new-user@example.test');
  await delay(500);
  assert.equal(submissions.length, before + 2, 'A sign-up form was submitted.');
  await shot('19-signup-filled-masked');
  await desktop.notice('Chrome added “New account”.');
  assert.ok((await desktop.titles()).includes('New account'));
  // The vault holds the same password: fill it on the sign-in page.
  popup = await action(other + '/', 'Choose a login.');
  await popup.evaluate(`[...document.querySelectorAll('#entries .login')].find(r => r.querySelector('.signin').firstChild.textContent === 'New account').querySelector('.fillonly').click()`);
  await popup.waitStatus('Filled.');
  assert.equal(await page.getByLabel('Password').inputValue(), generated);
  await popup.close();
  console.log('ok - on a sign-up form Keyshoal generates a password, saves it in the vault, fills both fields and does not submit');

  // 6. A new password typed on the sign-in form updates the login; the old
  // one is kept in its history.
  const CHANGED = 'Typed-password-changed-2';
  await page.goto(other + '/');
  await page.getByLabel('Username').fill('typed-user');
  await page.getByLabel('Password').fill(CHANGED);
  popup = await action(null, 'Choose a login, or update it with the password you typed.');
  await popup.screenshot(prefix + '21-update-typed-offer');
  await popup.click('#changes .change');
  await popup.waitStatus('Updated “Typed login”.');
  await popup.close();
  await desktop.notice('Chrome changed the password of “Typed login”.');
  assert.deepEqual(await desktop.history('Typed login', 1), [TYPED]);
  const signedIn = submissions.length;
  popup = await action(other + '/', 'Choose a login.');
  await popup.signIn('Typed login');
  await popup.waitStatus('Signed in with “Typed login”.');
  await posted(signedIn + 1);
  assert.deepEqual(submissions.at(-1).form, { login: 'typed-user', pass: CHANGED });
  await popup.close();
  console.log('ok - a new password typed on a sign-in form updates the saved login, and the old one is in its history');

  // 7. A change-password page: Keyshoal makes the new password, saves it,
  // fills the old and new fields, and does not submit.
  popup = await action(other + '/change-password', 'This page changes a password.');
  await popup.screenshot(prefix + '22-change-password-offer');
  await popup.evaluate(`[...document.querySelectorAll('#changes .change')].find(b => b.textContent.includes('Typed login')).click()`);
  await popup.waitStatus('Saved a new password for “Typed login” and filled the form.');
  await popup.screenshot(prefix + '23-change-password-filled');
  await popup.close();
  assert.equal(await page.getByLabel('Current password').inputValue(), CHANGED);
  const fresh = await page.getByLabel('New password', { exact: true }).inputValue();
  assert.equal(fresh.length, 28);
  assert.equal(await page.getByLabel('Confirm new password').inputValue(), fresh);
  await delay(500);
  assert.equal(submissions.length, signedIn + 1, 'A change-password form was submitted.');
  await shot('24-change-password-filled-masked');
  await desktop.notice('Chrome changed the password of “Typed login”.');
  assert.deepEqual(await desktop.history('Typed login', 2), [CHANGED, TYPED]);
  console.log('ok - on a change-password page Keyshoal saves a new password, fills the old and new fields, does not submit, and keeps the history');

  // 8. No duplicate login, and the setting turns browser writes off.
  popup = await action(other + '/signup', 'This page has a sign-up form.');
  await popup.add('Again', 'new-user@example.test');
  await popup.waitStatus('Keyshoal already has a login with this username for this website.');
  await popup.close();
  await desktop.chromeWrites(false);
  popup = await action(other + '/signup', 'Choose a login. Keyshoal fills it and signs in.');
  assert.equal(await popup.addShown(), false);
  await popup.screenshot(prefix + '20-writes-off');
  await popup.close();
  await desktop.chromeWrites(true);
  popup = await action(other + '/signup', 'This page has a sign-up form.');
  await popup.close();
  console.log('ok - a second login with the same username is refused, and "Let Chrome save logins" turns saving off and on');

  // 9. Sign-up forms that mark no field as a new password are found too;
  // a sign-in form that marks nothing is not.
  for (const pathname of ['/join', '/register-plain']) {
    popup = await action(other + pathname, 'This page has a sign-up form.');
    if (pathname === '/join') await popup.screenshot(prefix + '25-unmarked-signup-offer');
    await popup.close();
  }
  popup = await action(other + '/login-plain', 'Choose a login. Keyshoal fills it and signs in.');
  assert.equal(await popup.addShown(), false);
  await popup.close();
  console.log('ok - the popup offers a generated login on sign-up forms without autocomplete="new-password", and not on a plain sign-in form');

  // 10. The icon in a sign-up form's password field. The spot where it sits:
  const iconSpot = async label => {
    const box = await page.getByLabel(label, { exact: true }).boundingBox();
    return { x: box.x + box.width - 16, y: box.y + box.height / 2 };
  };
  const hit = ({ x, y }) => page.evaluate(([x, y]) => document.elementFromPoint(x, y)?.localName, [x, y]);
  const menu = () => page.frames().find(frame => frame.url() === `chrome-extension://${chrome.id}/menu.html`);
  await page.goto(other + '/login-plain');
  await delay(700);
  assert.equal(await hit(await iconSpot('Password')), 'input', 'A sign-in form got the Keyshoal icon.');
  await page.goto(other + '/register-plain');
  await poll(async () => await hit(await iconSpot('Password')) === 'keyshoal-inline', 'The sign-up form has no Keyshoal icon.');
  assert.equal(await hit(await iconSpot('Repeat password')), 'keyshoal-inline');
  // A click the page makes up opens nothing.
  const spot = await iconSpot('Password');
  await page.evaluate(([x, y]) => document.elementFromPoint(x, y).click(), [spot.x, spot.y]);
  await delay(500);
  assert.equal(menu(), undefined, 'A click made by the page opened the menu.');
  await page.getByLabel('Username').fill('inline-user');
  await page.mouse.click(spot.x, spot.y);
  let frame = await poll(() => menu(), 'The icon did not open the Keyshoal menu.');
  await frame.getByText('Generate, save and fill').waitFor();
  assert.equal(await frame.getByLabel('Username or email').inputValue(), 'inline-user');
  await delay(800);
  await shot('26-inline-menu');
  // A page that fades the menu does not get the click.
  await page.evaluate(() => { document.documentElement.style.opacity = '0.9'; });
  await delay(600);
  await frame.getByText('Generate, save and fill').click();
  await frame.getByText('can’t be seen clearly').waitFor();
  assert.equal(await page.getByLabel('Password', { exact: true }).inputValue(), '');
  await page.evaluate(() => { document.documentElement.style.opacity = ''; });
  await delay(800);
  await frame.getByText('Generate, save and fill').click();
  await frame.getByText('and filled the form').waitFor();
  await shot('27-inline-saved-and-filled');
  const inlinePassword = await page.getByLabel('Password', { exact: true }).inputValue();
  assert.equal(inlinePassword.length, 28);
  assert.equal(await page.getByLabel('Repeat password').inputValue(), inlinePassword);
  assert.equal(await page.getByLabel('Username').inputValue(), 'inline-user');
  await delay(500);
  assert.equal(submissions.length, signedIn + 1, 'The in-page menu submitted a sign-up form.');
  const host = new URL(other).hostname;
  await desktop.notice(`Chrome added “${host}”.`);
  assert.ok((await desktop.titles()).includes(host));
  // The menu's job is used once: a menu the page loads itself gets none.
  await page.evaluate(url => { const fake = document.createElement('iframe'); fake.src = url; document.body.append(fake); },
    `chrome-extension://${chrome.id}/menu.html`);
  frame = await poll(() => page.frames().find(f => f.url() === `chrome-extension://${chrome.id}/menu.html` && f !== frame), 'The page could not load the menu.');
  await frame.getByText('This Keyshoal menu has expired.').waitFor();
  console.log('ok - the icon in a sign-up field opens the Keyshoal menu only on a real click; the menu refuses while faded, then generates, saves and fills without submitting; a menu the page loads itself can do nothing');
}

/**
 * The owner's identity in Chrome, on `server.origin`, which must have no
 * login with a website by then. `desktop.setIdentity(given, family, email)`
 * saves it in the app; `desktop.notice(text)` waits for the app's notice.
 */
export async function identityFlows({ chrome, server, desktop, prefix = '' }) {
  const { page, action } = chrome;
  const { origin, submissions } = server;
  const value = name => page.locator(`[name="${name}"]`).first().inputValue();

  // No identity yet: nothing to offer.
  let popup = await action(origin + '/newsletter', 'No saved login for this exact website.');
  assert.equal(await popup.evaluate('document.querySelectorAll("#identity button").length'), 0);
  await popup.close();
  await desktop.setIdentity('Sam', 'Rivera', 'sam@example.test');

  // 1. Fill name and email: only the empty, visible fields of the one form.
  await page.goto(origin + '/newsletter');
  await page.getByLabel('Last name').fill('Typed');
  const before = submissions.length;
  popup = await action(null, 'This page has a form for your name and email.');
  assert.equal(await popup.evaluate('document.querySelector("#identity button").textContent'), 'Fill name and emailSam Rivera · sam@example.test');
  await popup.screenshot(prefix + '30-identity-offer');
  await popup.click('#identity button');
  await popup.waitStatus('Filled 2 fields.');
  await popup.screenshot(prefix + '31-identity-filled');
  await popup.close();
  assert.equal(await value('fn'), 'Sam');
  assert.equal(await value('last_name'), 'Typed', 'a typed value was replaced');
  assert.equal(await value('contact'), 'sam@example.test');
  for (const trap of ['phone', 'email_copy', 'first_name']) assert.equal(await value(trap), '', trap + ' was filled');
  await delay(500);
  assert.equal(submissions.length, before, 'Filling the identity submitted the form.');
  console.log('ok - Fill name and email fills only the empty, visible name and email fields of the form, never a hidden, off-page or phone field, and never submits');

  // 2. Two forms: only the one with the focused field.
  popup = await action(origin + '/two-forms', 'This page has more than one form for your name and email.');
  assert.equal(await popup.evaluate('document.querySelectorAll("#identity button").length'), 0);
  await popup.close();
  await page.getByLabel('Support email').focus();
  popup = await action(null, 'This page has a form for your name and email.');
  assert.equal(await popup.evaluate('document.querySelector("#identity button").firstChild.textContent'), 'Fill email');
  await popup.click('#identity button');
  await popup.waitStatus('Filled 1 field.');
  await popup.close();
  assert.equal(await page.getByLabel('Support email').inputValue(), 'sam@example.test');
  assert.equal(await page.getByLabel('Newsletter email').inputValue(), '');
  console.log('ok - with two forms Keyshoal fills nothing until a field in one is focused, then only that form');

  // 3. A sign-up form: the email is the suggested username, and the form's
  // name and email fields are filled with the new login.
  popup = await action(origin + '/join-named', 'No saved login. This page has a sign-up form.');
  assert.equal(await popup.evaluate('document.querySelector("#username").value'), 'sam@example.test');
  assert.equal(await popup.evaluate('document.querySelector("#also").textContent'), 'Also fills this form’s First name, Last name and Email.');
  await popup.screenshot(prefix + '32-signup-with-identity');
  await popup.add('Joined', null);
  await popup.waitStatus('Saved “Joined” and filled the form.');
  await popup.close();
  assert.equal(await value('first'), 'Sam');
  assert.equal(await value('last'), 'Rivera');
  assert.equal(await value('contact'), 'sam@example.test');
  assert.equal(await value('user'), 'sam@example.test');
  assert.equal((await value('new')).length, 28);
  assert.equal(await value('confirm'), await value('new'));
  await delay(500);
  assert.equal(submissions.length, before, 'A sign-up form was submitted.');
  if (process.env.KEYSHOAL_EVIDENCE) await page.screenshot({ path: path.join(process.env.KEYSHOAL_EVIDENCE, 'chrome-' + prefix + '33-signup-filled-masked.png') });
  await desktop.notice('Chrome added “Joined”.');
  console.log('ok - on a sign-up form the popup suggests the identity email as the username and also fills the form’s name and email fields');
}
