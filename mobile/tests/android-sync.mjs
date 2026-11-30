// Two Android emulators on the emulator's shared virtual Wi-Fi (emulator
// 36.5+), each running the real app: join with the setup QR, sync over
// NsdManager and TCP, make an offline conflict and resolve it, and carry a
// passphrase change to the other device.
//
//   node mobile/tests/android-sync.mjs [serialA] [serialB]
//
// The setup QR is decoded from an in-memory screen capture that is never
// saved. Screenshots go to $KEYSHOAL_EVIDENCE.
import { resolve } from 'node:path';
import jsQR from 'jsqr';
import { PNG } from 'pngjs';
import { Device, assert, onFailure, step } from './android-driver.mjs';
import { LOGIN, PASS_1, PASS_2, addLogin, changePassword, createVault, readRecoveryKey, saveCheck, typeCheck, unlock } from './android-smoke.mjs';

const sleep = ms => new Promise(r => setTimeout(r, ms));
const evidence = resolve(process.env.KEYSHOAL_EVIDENCE ?? 'build/android-evidence');
const a = new Device(process.argv[2] ?? 'emulator-5554', { evidence, prefix: 'sync-a-' });
const b = new Device(process.argv[3] ?? 'emulator-5556', { evidence, prefix: 'sync-b-' });

async function readSetupQr(device) {
  await device.tap('tab-devices');
  await device.tap('setup-qr-toggle');
  await device.waitFor('setup-qr');
  const png = PNG.sync.read(await device.adb('exec-out', 'screencap', '-p'));
  const code = jsQR(new Uint8ClampedArray(png.data), png.width, png.height);
  assert(code?.data, 'the setup QR decodes');
  await device.tap('setup-qr-toggle');
  return code.data;
}

async function waitForStatus(device, pattern, timeout = 60_000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) {
    const node = await device.find('sync-status');
    if (node && pattern.test(node.text)) return node.text;
    await sleep(1000);
  }
  throw new Error(`${device.serial}: sync status never matched ${pattern}`);
}

async function editUsername(device, username) {
  await device.tap('tab-logins');
  await device.tap('login-0');
  await device.tap('detail-edit');
  await device.clear('editor-username');
  await device.type('editor-username', username);
  await device.tap('editor-save');
  await device.waitFor('detail-screen', { scroll: false });
  await device.tap('back');
}

async function setSync(device, on) {
  await device.tap('tab-devices');
  const label = (await device.waitFor('sync-toggle')).desc;
  if ((label === 'Resume sync') === on) await device.tap('sync-toggle');
  await device.waitForText(on ? 'Pause sync' : 'Resume sync');
}

async function main() {
  await step('Device A creates a vault with a login', async () => {
    await a.launch({ clear: true });
    await a.waitFor('welcome-create', { timeout: 90_000, scroll: false });
    await createVault(a, PASS_1, { shots: false });
    const groups = await readRecoveryKey(a);
    const positions = await saveCheck(a, groups);
    await typeCheck(a, groups, positions);
    await addLogin(a, LOGIN);
    await a.tap('back');
  });

  let code;
  await step('Device B joins with A’s setup QR and the passphrase', async () => {
    code = await readSetupQr(a);
    await b.launch({ clear: true });
    await b.waitFor('welcome-join', { timeout: 90_000, scroll: false });
    await b.tap('welcome-join');
    await b.type('join-code', code);
    await b.type('join-pass', PASS_1);
    await b.screenshot('01-join');
    await b.tap('join-submit');
    await b.waitFor('logins-screen', { timeout: 30_000, scroll: false });
  });

  await step('The login arrives on B and both show Synced', async () => {
    await b.waitForText(LOGIN.title, { timeout: 60_000 });
    await waitForStatus(b, /^Synced · 1 device$/);
    await b.screenshot('02-synced-list');
    await a.tap('tab-devices');
    await waitForStatus(a, /^Synced · 1 device$/);
    await a.screenshot('03-devices-synced');
  });

  await step('Both edit the same login offline, then a conflict appears on both', async () => {
    await setSync(a, false);
    await setSync(b, false);
    await a.screenshot('04-paused');
    await editUsername(a, 'fixture-a@example.test');
    await editUsername(b, 'fixture-b@example.test');
    await setSync(a, true);
    await setSync(b, true);
    for (const device of [a, b]) {
      await device.tap('tab-logins');
      await device.waitForText(/2 versions/, { timeout: 60_000 });
    }
    await b.screenshot('05-conflict-list');
    await a.tap('login-0');
    await a.waitFor('conflict-screen', { scroll: false });
    await a.screenshot('06-conflict-chooser');
  });

  let kept;
  await step('A keeps one version; B converges on it', async () => {
    await a.tap('conflict-keep-0');
    await a.waitFor('detail-screen', { timeout: 30_000, scroll: false });
    kept = (await a.dump()).find(n => /^fixture-[ab]@example\.test$/.test(n.text))?.text;
    assert(kept, 'the kept version shows its username');
    await a.screenshot('07-resolved');
    await b.waitForText(kept, { timeout: 60_000 });
    assert(!(await b.findText(/2 versions/)), 'the conflict is gone on B');
    await b.screenshot('08-converged');
  });

  await step('A password change appears in history while B is looking at the login', async () => {
    await b.tap('login-0');
    await b.waitFor('detail-screen', { scroll: false });
    assert(!(await b.find('previous-password-0')), 'the username edits did not change the password');
    await changePassword(a, 'Fixture-Synced-Password');
    const entry = await b.waitFor('previous-password-0', { timeout: 60_000, scroll: false });
    assert(entry.text === '••••••••••••', 'the synced previous password starts masked');
    await b.tap('previous-password-0-reveal');
    assert(await b.text('previous-password-0') === LOGIN.password, 'the synced entry reveals the replaced password');
    await b.tap('back');
  });

  await step('A changes the passphrase; B gets it by sync', async () => {
    await a.tap('back').catch(() => {});
    await a.tap('tab-settings');
    await a.tap('settings-change-passphrase');
    await a.type('change-current', PASS_1);
    await a.type('change-new', PASS_2);
    await a.type('change-confirm', PASS_2);
    await a.tap('change-submit');
    await a.waitFor('settings-screen', { timeout: 30_000, scroll: false });
    await a.tap('tab-devices');
    await waitForStatus(a, /^Synced · 1 device$/);
    await b.tap('tab-settings');
    const end = Date.now() + 60_000;
    while (!(await b.find('passphrase-synced'))) {
      if (Date.now() > end) throw new Error('B never reported the synced passphrase');
      await b.tap('tab-logins');
      await sleep(1500);
      await b.tap('tab-settings');
    }
    await b.screenshot('09-passphrase-synced');
    await b.tap('settings-lock');
    await b.type('unlock-pass', PASS_1);
    await b.tap('unlock-submit');
    await b.waitForText('Wrong passphrase.', { timeout: 30_000 });
    await b.clear('unlock-pass');
    await unlock(b, PASS_2);
  });

  await step('A login added on B reaches A', async () => {
    await addLogin(b, { title: 'Fixture Bank', origin: 'https://bank.example.test', username: 'fixture', password: 'Fixture-Password-2' });
    await b.tap('back');
    await a.tap('tab-logins');
    await a.waitForText('Fixture Bank', { timeout: 60_000 });
    await a.screenshot('10-list-from-b');
  });

  await step('A counts B once although B locked and paused since', async () => {
    // B keeps one DNS-SD name across pause and lock, so A must never see two peers.
    await a.tap('tab-devices');
    const end = Date.now() + 20_000;
    while (Date.now() < end) {
      const status = (await a.find('sync-status'))?.text ?? '';
      assert(!/[2-9] devices/.test(status), 'A counts B once, not as ' + status);
      await sleep(1000);
    }
    await waitForStatus(a, /^Synced · 1 device$/);
  });
  console.log('Android two-replica sync test passed.');
}

main().catch(error => onFailure([a, b], error));
