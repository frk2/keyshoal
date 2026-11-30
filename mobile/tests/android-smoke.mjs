// Android smoke test on one emulator, through the real UI of an installed
// build made with -PkeyshoalAllowScreenshots=true: create a vault, save the
// Emergency Kit as a PDF, pass the save check, add a login, lock and unlock,
// check previous passwords, change the passphrase, recover with the recovery key, lock on background,
// and delete the vault. Screenshots go to $KEYSHOAL_EVIDENCE.
//
//   node mobile/tests/android-smoke.mjs [serial]
//
// Only the fixed test passphrases and password below appear in screenshots
// or output. The recovery key is read from the screen into memory, typed
// back through adb, and never printed; kit screenshots show it hidden.
import { resolve } from 'node:path';
import { Device, assert, onFailure, step } from './android-driver.mjs';

export const PASS_1 = 'fixture-passphrase-one';
export const PASS_2 = 'fixture-passphrase-two';
export const PASS_3 = 'fixture-passphrase-three';
export const LOGIN = { title: 'Fixture Mail', origin: 'https://mail.example.test/login', username: 'fixture@example.test', password: 'Fixture-Password-1' };

export async function readRecoveryKey(device) {
  await device.tap('kit-show-key');
  const nodes = await device.dump();
  const groups = [];
  for (let i = 0; i < 14; i++) {
    const node = nodes.find(n => n.id === 'kit-group-' + i);
    assert(node && /^[0-9A-Z]{4}$/.test(node.text), 'kit group ' + i + ' is shown');
    groups.push(node.text);
  }
  await device.tap('kit-show-key');
  assert(!(await device.find('kit-group-0')), 'the recovery key is hidden again');
  return groups;
}

export async function saveCheck(device, groups) {
  await device.tap('kit-continue');
  await device.waitFor('check-prompt');
  const prompt = await device.text('check-prompt');
  const positions = [...prompt.matchAll(/\d+/g)].map(m => Number(m[0]) - 1);
  assert(positions.length === 2, 'the check asks for two groups');
  assert(!(await device.enabled('check-finish')), 'Finish is disabled before typing');
  return positions;
}

export async function typeCheck(device, groups, positions) {
  await device.type('check-group-0', groups[positions[0]]);
  await device.type('check-group-1', groups[positions[1]]);
  await device.hideKeyboard();
  await device.waitFor('check-matched');
  assert(await device.enabled('check-finish'), 'Finish is enabled once both groups match');
  await device.tap('check-finish');
}

export async function createVault(device, passphrase, { shots = true } = {}) {
  await device.tap('welcome-create');
  await device.type('create-pass', passphrase);
  await device.type('create-confirm', passphrase);
  if (shots) await device.screenshot('02-create');
  await device.tap('create-submit');
  await device.waitFor('kit-screen', { timeout: 30_000, scroll: false });
}

export async function unlock(device, passphrase) {
  await device.waitFor('unlock-pass');
  await device.type('unlock-pass', passphrase);
  await device.tap('unlock-submit');
  await device.waitFor('logins-screen', { timeout: 30_000, scroll: false });
}

export async function lock(device) {
  await device.tap('tab-settings');
  await device.tap('settings-lock');
  await device.waitFor('unlock-screen', { scroll: false });
}

export async function addLogin(device, login) {
  await device.tap('tab-logins');
  await device.tap('add-login');
  await device.type('editor-title', login.title);
  if (login.origin) await device.type('editor-origin', login.origin);
  await device.type('editor-username', login.username);
  await device.type('editor-password', login.password);
  await device.hideKeyboard();
  await device.tap('editor-save');
  await device.waitFor('detail-screen', { scroll: false });
}

export async function changePassword(device, password) {
  await device.tap('detail-edit');
  await device.clear('editor-password');
  await device.type('editor-password', password);
  await device.tap('editor-save');
  await device.waitFor('detail-screen', { scroll: false });
}

/** Saves the kit through Android's print dialog to a PDF in Downloads. */
async function savePdf(device) {
  const spooler = 'com.android.printspooler:id/';
  await device.shell('rm', '-f', '/sdcard/Download/Keyshoal-Emergency-Kit.pdf');
  await device.tap('kit-print');
  // The print preview shows the key, so nothing here is captured.
  await device.waitFor(spooler + 'destination_spinner', { timeout: 30_000, scroll: false });
  if (!(await device.findText(/^Save as PDF$/))) {
    await device.tap(spooler + 'destination_spinner', { scroll: false });
    await device.tapText(/^Save as PDF$/);
  }
  await device.tap(spooler + 'print_button', { timeout: 30_000, scroll: false });
  // DocumentsUI: name the file and save it into Downloads.
  await device.waitFor('android:id/button1', { timeout: 30_000, scroll: false });
  if (!(await device.findText(/^Files in Downloads$/))) {
    await device.tap('com.google.android.documentsui:id/toolbar', { scroll: false }).catch(() => {});
    const menu = (await device.dump()).find(n => /Show roots/i.test(n.desc));
    if (menu) { await device.shell('input', 'tap', String(menu.cx), String(menu.cy)); await device.tapText(/^Downloads$/); }
  }
  // The suggested name is the print job's name: it must not carry the PDF itself.
  const suggested = (await device.waitFor('android:id/title', { scroll: false })).text;
  assert(suggested === 'Keyshoal Emergency Kit.pdf', 'the print job is named after the file only');
  await device.clear('android:id/title');
  await device.shell('input', 'text', 'Keyshoal-Emergency-Kit.pdf');
  await new Promise(r => setTimeout(r, 300));
  await device.hideKeyboard();
  await device.tap('android:id/button1', { scroll: false });
  await device.waitFor('kit-screen', { timeout: 30_000, scroll: false });
  for (let i = 0; i < 40; i++) {
    const listing = await device.shell('ls -l /sdcard/Download/ 2>/dev/null || true');
    const match = listing.split('\n').find(line => line.includes('Keyshoal-Emergency-Kit.pdf'));
    const size = match ? Number(match.trim().split(/\s+/)[4]) : 0;
    if (size > 2000) {
      const head = await device.shell('head', '-c', '5', '/sdcard/Download/Keyshoal-Emergency-Kit.pdf');
      assert(head.startsWith('%PDF'), 'the saved file is a PDF');
      // The PDF holds the recovery key: delete it from the emulator.
      await device.shell('rm', '-f', '/sdcard/Download/Keyshoal-Emergency-Kit.pdf');
      return size;
    }
    await new Promise(r => setTimeout(r, 500));
  }
  throw new Error('The kit PDF was not saved.');
}

const serial = process.argv[2] ?? process.env.ANDROID_SERIAL ?? 'emulator-5554';
const d = new Device(serial, { evidence: resolve(process.env.KEYSHOAL_EVIDENCE ?? 'build/android-evidence'), prefix: 'android-' });

async function main() {
  let groups;

  await step('Fresh install opens on the welcome screen', async () => {
    await d.launch({ clear: true });
    await d.waitFor('welcome-create');
    await d.screenshot('01-welcome');
  });

  await step('Create a vault and see the Emergency Kit', async () => {
    await createVault(d, PASS_1);
    const vault = await d.text('kit-vault');
    assert(vault.startsWith('Personal vault · created'), 'the kit names the vault and date');
    assert(!(await d.find('kit-group-0')), 'the recovery key starts hidden');
    await d.screenshot('03-kit');
    groups = await readRecoveryKey(d);
  });

  await step('Save the kit as a PDF', async () => {
    const size = await savePdf(d);
    console.log(`  saved a ${size}-byte PDF, then deleted it from the emulator`);
  });

  await step('A lock before the save check brings the kit back after unlock', async () => {
    await d.shell('input', 'keyevent', 'KEYCODE_SLEEP');
    await new Promise(r => setTimeout(r, 1500));
    await d.shell('input', 'keyevent', 'KEYCODE_WAKEUP');
    await d.shell('wm', 'dismiss-keyguard');
    await d.shell('am', 'start', '-n', 'app.keyshoal.vault/.MainActivity');
    await d.type('unlock-pass', PASS_1);
    await d.tap('unlock-submit');
    await d.waitFor('kit-screen', { timeout: 30_000, scroll: false });
    await d.waitForText(/locked before you checked it/);
    await d.screenshot('03b-kit-after-lock');
  });

  await step('The save check keeps Finish disabled until two groups match', async () => {
    const positions = await saveCheck(d, groups);
    await d.screenshot('04-check');
    await d.type('check-group-0', '0000');
    await d.type('check-group-1', '0000');
    await d.hideKeyboard();
    await d.waitFor('check-mismatch');
    assert(!(await d.enabled('check-finish')), 'wrong groups keep Finish disabled');
    await d.clear('check-group-0');
    await d.clear('check-group-1');
    await typeCheck(d, groups, positions);
    await d.waitFor('logins-empty', { scroll: false });
    await d.screenshot('05-vault-empty');
  });

  await step('Add a login, see its detail and reveal the fixed test password', async () => {
    await addLogin(d, { ...LOGIN, origin: '' });
    await d.waitForText('No website');
    assert(!(await d.findText(/^Previous passwords$/i)), 'a new login has no history section');
    await d.screenshot('06-detail');
    await d.tap('reveal');
    await d.waitForText(LOGIN.password);
    await d.screenshot('07-detail-revealed');
    await d.tap('back');
    await d.waitFor('login-0');
    await d.screenshot('08-list');
  });

  await step('History is newest first, copies while masked, and hides when leaving the app', async () => {
    const second = 'Fixture-Password-2';
    const third = 'Fixture-Password-3';
    const mask = '••••••••••••';
    await d.tap('login-0');
    await changePassword(d, second);
    await changePassword(d, third);
    const newest = 'previous-password-0';
    const oldest = 'previous-password-1';
    assert(await d.text(newest) === mask && await d.text(oldest) === mask, 'both entries start masked');
    await d.screenshot('07a-history-masked');

    await d.tap(newest + '-copy');
    await d.waitForText('Previous password copied');
    assert(await d.text(newest) === mask, 'copy does not reveal the entry');
    // Paste into the fixture editor without saving, to check the native clipboard.
    await d.tap('detail-edit');
    await d.clear('editor-title');
    await d.shell('input', 'keyevent', 'KEYCODE_PASTE');
    await d.waitForText(new RegExp('^' + second + '$'));
    await d.hideKeyboard();
    await d.tap('back');

    await d.tap(newest + '-reveal');
    assert(await d.text(newest) === second, 'the most recently replaced password is first');
    await d.screenshot('07b-history-revealed');
    await d.tap(oldest + '-reveal');
    assert(await d.text(newest) === mask && await d.text(oldest) === LOGIN.password, 'revealing another row hides the first');
    await d.tap(oldest + '-reveal');
    assert(await d.text(oldest) === mask, 'Hide masks the previous password');

    await d.tap(newest + '-reveal');
    assert(await d.text(newest) === second, 'the entry is revealed before backgrounding');
    await d.shell('input', 'keyevent', 'KEYCODE_HOME');
    await d.shell('am', 'start', '-W', '-n', 'app.keyshoal.vault/.MainActivity');
    assert(await d.text(newest) === mask, 'returning to the unlocked app keeps history masked');
    await d.tap('reveal');
    assert(await d.text('password') === third, 'the current password remains separate');
    await d.tap('back');
    await d.waitFor('login-0');
  });

  await step('Lock, refuse a wrong passphrase, unlock', async () => {
    await d.tap('tab-devices');
    await d.waitFor('devices-screen', { scroll: false });
    await d.screenshot('09-devices');
    await lock(d);
    await d.screenshot('10-unlock');
    await d.type('unlock-pass', 'not-the-passphrase');
    await d.tap('unlock-submit');
    await d.waitForText('Wrong passphrase.', { timeout: 30_000 });
    await d.screenshot('11-unlock-wrong');
    await unlock(d, PASS_1);
    await d.waitFor('login-0');
  });

  await step('Change the passphrase in Settings', async () => {
    await d.tap('tab-settings');
    await d.waitFor('settings-screen', { scroll: false });
    await d.screenshot('12-settings');
    await d.tap('settings-change-passphrase');
    await d.type('change-current', PASS_1);
    await d.type('change-new', PASS_2);
    await d.type('change-confirm', PASS_2);
    await d.screenshot('13-change-passphrase');
    await d.tap('change-submit');
    await d.waitFor('settings-screen', { timeout: 30_000, scroll: false });
    await d.tap('settings-lock');
    await d.type('unlock-pass', PASS_1);
    await d.tap('unlock-submit');
    await d.waitForText('Wrong passphrase.', { timeout: 30_000 });
    await d.clear('unlock-pass');
    await unlock(d, PASS_2);
  });

  await step('A recovery key typed before unlock is dropped when the screen turns off', async () => {
    await lock(d);
    await d.tap('unlock-forgot');
    await d.type('forgot-key', 'AAAA-BBBB-CCCC');
    await d.shell('input', 'keyevent', 'KEYCODE_SLEEP');
    await new Promise(r => setTimeout(r, 1500));
    await d.shell('input', 'keyevent', 'KEYCODE_WAKEUP');
    await d.shell('wm', 'dismiss-keyguard');
    await d.shell('am', 'start', '-n', 'app.keyshoal.vault/.MainActivity');
    await d.waitFor('unlock-screen', { scroll: false });
    await d.tap('unlock-forgot');
    assert((await d.waitFor('forgot-key')).text === '', 'the recovery key field is empty again');
    await d.tap('back');
  });

  await step('Forgot passphrase: recover with the recovery key, same vault', async () => {
    await d.waitFor('unlock-screen', { scroll: false });
    await d.tap('unlock-forgot');
    await d.waitFor('forgot-screen', { scroll: false });
    await d.type('forgot-key', 'AAAA-BBBB');
    await d.type('forgot-pass', PASS_3);
    await d.type('forgot-confirm', PASS_3);
    await d.tap('forgot-submit');
    await d.waitFor('forgot-screen', { scroll: false });
    await d.waitForText(/recovery key/i);
    await d.clear('forgot-key');
    await d.type('forgot-key', groups.join('-').toLowerCase());
    await d.screenshot('14-forgot');
    await d.tap('forgot-submit');
    await d.waitFor('logins-screen', { timeout: 30_000, scroll: false });
    await d.waitFor('login-0');
    assert(await d.findText(LOGIN.title), 'the recovered vault still has its login');
    await d.screenshot('15-recovered');
    await lock(d);
    await unlock(d, PASS_3);
  });

  await step('Show the Emergency Kit again from Settings', async () => {
    await d.tap('tab-settings');
    await d.tap('settings-show-kit');
    await d.waitFor('kit-screen', { scroll: false });
    await d.screenshot('16-kit-again');
    const again = await readRecoveryKey(d);
    assert(again.join('') === groups.join(''), 'recovery kept the same recovery key');
    await d.tap('kit-done');
  });

  await step('Screen off while the print dialog shows the kit closes it and locks', async () => {
    await d.tap('tab-settings');
    await d.tap('settings-show-kit');
    await d.tap('kit-print');
    await d.waitFor('com.android.printspooler:id/destination_spinner', { timeout: 60_000, scroll: false });
    await d.shell('input', 'keyevent', 'KEYCODE_SLEEP');
    await new Promise(r => setTimeout(r, 2500));
    await d.shell('input', 'keyevent', 'KEYCODE_WAKEUP');
    await d.shell('wm', 'dismiss-keyguard');
    await new Promise(r => setTimeout(r, 1500));
    const activities = await d.shell('dumpsys activity activities | grep -E "PrintActivity|app.keyshoal.vault" || true');
    assert(!activities.includes('PrintActivity'), 'the print dialog is closed');
    await d.shell('am', 'start', '-n', 'app.keyshoal.vault/.MainActivity');
    await d.waitFor('unlock-screen', { scroll: false });
    await d.screenshot('17-locked-after-screen-off');
    await unlock(d, PASS_3);
  });

  await step('The vault stays unlocked when switching apps unless background lock is enabled', async () => {
    await d.shell('input', 'keyevent', 'KEYCODE_HOME');
    await new Promise(r => setTimeout(r, 1500));
    await d.shell('am', 'start', '-n', 'app.keyshoal.vault/.MainActivity');
    await d.waitFor('logins-screen', { scroll: false });
    await d.tap('tab-settings');
    await d.tap('lock-on-background');
    await d.shell('input', 'keyevent', 'KEYCODE_HOME');
    await new Promise(r => setTimeout(r, 1500));
    await d.shell('am', 'start', '-n', 'app.keyshoal.vault/.MainActivity');
    await d.waitFor('unlock-screen', { scroll: false });
  });

  await step('Delete the vault with a typed confirmation', async () => {
    await d.tap('unlock-delete');
    await d.waitFor('delete-screen', { scroll: false });
    assert(!(await d.enabled('delete-submit')), 'Delete is disabled before typing delete');
    await d.type('delete-confirm', 'delete');
    await d.screenshot('18-delete');
    await d.tap('delete-submit');
    await d.waitFor('welcome-create', { scroll: false });
    await d.screenshot('19-deleted');
    // The core reports NoVault only when both of its files are gone.
    await d.launch();
    await d.waitFor('welcome-create', { scroll: false });
  });
  console.log('Android smoke test passed.');
}

if (import.meta.url === `file://${process.argv[1]}`) {
  main().catch(error => onFailure([d], error));
}
