// Checks the GTK app's .deb without installing it: the files it ships, root
// ownership, no setuid/setgid or writable files, no AppArmor profile, no
// Electron, and package metadata that keeps it apart from keyshoal-electron.
//   node tests/gtk/deb_check.mjs dist/keyshoal_VERSION_ARCH.deb
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { extensionId, hostManifest } from '../chrome-extension.mjs';

const [deb] = process.argv.slice(2);
assert.ok(deb, 'Usage: node tests/gtk/deb_check.mjs keyshoal_VERSION_ARCH.deb');
const dpkg = (...args) => execFileSync('dpkg-deb', [...args, deb], { encoding: 'utf8', maxBuffer: 1 << 24 });

const entries = new Map();
for (const line of dpkg('--contents').trim().split('\n')) {
  const [mode, owner, , , , ...rest] = line.split(/\s+/);
  const name = rest.join(' ').replace(/ -> .*$/, '').replace(/^\.\//, '/').replace(/\/$/, '') || '/';
  assert.equal(owner, 'root/root', name + ' is not owned by root.');
  if (mode[0] !== 'l') {
    assert.doesNotMatch(mode, /[sStT]/, name + ' has a setuid, setgid or sticky bit.');
    assert.doesNotMatch(mode.slice(4), /w/, name + ' is writable by group or others.');
  }
  entries.set(name, mode);
}
const expected = {
  '/usr/bin/keyshoal': '-rwxr-xr-x',
  '/usr/share/applications/app.keyshoal.Vault.desktop': '-rw-r--r--',
  '/usr/share/icons/hicolor/scalable/apps/app.keyshoal.Vault.svg': '-rw-r--r--',
  '/usr/share/icons/hicolor/symbolic/apps/app.keyshoal.Vault-symbolic.svg': '-rw-r--r--',
  '/usr/lib/keyshoal/chrome/keyshoal-chrome-host': '-rwxr-xr-x'
};
// The relay registered for the extension's fixed ID, for every user: Google
// Chrome, Chromium, and Chrome for Testing (the tests' browser).
const hostManifests = ['/etc/opt/chrome', '/etc/chromium', '/etc/opt/chrome_for_testing']
  .map(dir => dir + '/native-messaging-hosts/com.keyshoal.desktop.json');
for (const name of hostManifests) expected[name] = '-rw-r--r--';
for (const [name, mode] of Object.entries(expected)) assert.equal(entries.get(name), mode, name);
// The same extension files as the repository's extension/ folder.
for (const file of readdirSync('extension')) {
  assert.equal(entries.get('/usr/lib/keyshoal/chrome/extension/' + file), '-rw-r--r--', 'extension/' + file);
}
for (const name of entries.keys()) {
  assert.ok(!name.startsWith('/etc/') || name === '/etc' || /^\/etc\/(opt|opt\/chrome|opt\/chrome_for_testing|chromium)(\/native-messaging-hosts)?$/.test(name) ||
    hostManifests.includes(name), 'Only the Chrome host manifests go in /etc: ' + name);
  assert.ok(!/install-chrome-host/.test(name), 'Nobody registers the relay by hand any more: ' + name);
  assert.ok(!name.startsWith('/etc/apparmor.d'), 'The GTK package needs no AppArmor profile: ' + name);
  assert.ok(!name.startsWith('/opt/'), 'The GTK package installs under /usr: ' + name);
  assert.ok(!/chrome-sandbox|electron|\.asar$/.test(name), 'Electron leftovers: ' + name);
}

const field = name => dpkg('--field').match(new RegExp('^' + name + ': (.*)$', 'm'))?.[1];
assert.equal(field('Package'), 'keyshoal');
assert.match(field('Depends'), /libgtk-4-1 \(>= 4\.14\)/);
assert.match(field('Depends'), /libadwaita-1-0 \(>= 1\.5\)/);
assert.match(field('Depends'), /\blibrsvg2-common\b/, 'The SVG icon needs the gdk-pixbuf SVG loader.');
assert.match(field('Conflicts'), /\bkeyshoal-electron\b/);
const control = execFileSync('dpkg-deb', ['--ctrl-tarfile', deb]);
const scripts = execFileSync('tar', ['-t'], { input: control, encoding: 'utf8' }).split('\n');
assert.ok(!scripts.some(name => /conffiles$/.test(name)), 'The GTK package has no conffiles.');
// Maintainer scripts only retire the old Electron `keyshoal` package's profile.
for (const name of ['preinst', 'postinst', 'postrm']) {
  const body = execFileSync('tar', ['-xO', './' + name], { input: control, encoding: 'utf8' });
  assert.match(body, /dpkg-maintscript-helper rm_conffile \/etc\/apparmor\.d\/keyshoal 0\.3\.0~ -- "\$@"/, name);
}

const files = execFileSync('dpkg-deb', ['--fsys-tarfile', deb], { maxBuffer: 1 << 28 });
const read = name => execFileSync('tar', ['-xO', '.' + name], { input: files, encoding: 'utf8', maxBuffer: 1 << 24 });
for (const name of hostManifests) {
  assert.deepEqual(JSON.parse(read(name)), hostManifest('/usr/lib/keyshoal/chrome/keyshoal-chrome-host', extensionId()), name);
}
const desktop = read('/usr/share/applications/app.keyshoal.Vault.desktop');
assert.match(desktop, /^Icon=app\.keyshoal\.Vault$/m);
assert.match(desktop, /^Exec=keyshoal$/m);
assert.match(desktop, /^StartupWMClass=keyshoal$/m);
const scratch = mkdtempSync(path.join(tmpdir(), 'ks-deb-'));
try {
  writeFileSync(path.join(scratch, 'app.keyshoal.Vault.desktop'), desktop);
  execFileSync('desktop-file-validate', [path.join(scratch, 'app.keyshoal.Vault.desktop')], { stdio: 'inherit' });

  // A user-level launcher must match the same window on Wayland and X11.
  const exe = path.join(scratch, 'keyshoal dev');
  writeFileSync(exe, '#!/bin/sh\nexit 0\n', { mode: 0o755 });
  const share = path.join(scratch, 'share');
  execFileSync('scripts/install-gtk-launcher.sh', [exe], {
    env: { ...process.env, XDG_DATA_HOME: share }, stdio: 'inherit'
  });
  const launcher = path.join(share, 'applications', 'app.keyshoal.Vault.desktop');
  execFileSync('desktop-file-validate', [launcher], { stdio: 'inherit' });
  const dev = readFileSync(launcher, 'utf8');
  assert.ok(dev.split('\n').includes(`Exec="${exe}"`));
  assert.ok(dev.split('\n').includes(`TryExec=${exe}`));
  assert.match(dev, /^Icon=app\.keyshoal\.Vault$/m);
  assert.match(dev, /^StartupWMClass=keyshoal$/m);
  for (const icon of ['scalable/apps/app.keyshoal.Vault.svg', 'symbolic/apps/app.keyshoal.Vault-symbolic.svg']) {
    assert.deepEqual(readFileSync(path.join(share, 'icons/hicolor', icon)),
      readFileSync(path.join('crates/keyshoal-gtk/data/icons/hicolor', icon)));
  }
} catch (error) {
  if (error.code !== 'ENOENT' || error.path !== 'desktop-file-validate') throw error;
} finally {
  rmSync(scratch, { recursive: true, force: true });
}
console.log(`${deb}: ${entries.size} root-owned entries, app + desktop file + icons + Chrome relay, extension and host manifests for its fixed ID, no AppArmor profile, no setuid or writable files, scripts that retire the old profile.`);
