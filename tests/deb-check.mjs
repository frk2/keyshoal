// Checks the built .deb and portable archive without installing them:
// root ownership, no setuid/setgid or writable files, no chrome-sandbox,
// and the AppArmor profile installed as a conffile for the right path.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';

const [deb, archive] = process.argv.slice(2);
assert.ok(deb && archive, 'Usage: node tests/deb-check.mjs KEYSHOAL.deb KEYSHOAL.tar.xz');
const dpkg = (option, ...fields) => execFileSync('dpkg-deb', [option, deb, ...fields], { encoding: 'utf8' });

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
assert.equal(entries.get('/opt/keyshoal/keyshoal'), '-rwxr-xr-x');
assert.equal(entries.get('/opt/keyshoal/resources/app.asar'), '-rw-r--r--');
assert.equal(entries.get('/opt/keyshoal/chrome/keyshoal-chrome-host'), '-rwxr-xr-x');
assert.equal(entries.get('/etc/apparmor.d/keyshoal'), '-rw-r--r--');
assert.ok(entries.has('/usr/share/applications/keyshoal.desktop'));
assert.ok(![...entries.keys()].some(name => name.endsWith('/chrome-sandbox')), 'The .deb ships chrome-sandbox.');

const profile = execFileSync('dpkg-deb', ['--fsys-tarfile', deb], { maxBuffer: 1 << 30 });
const extracted = execFileSync('tar', ['-xO', './etc/apparmor.d/keyshoal'], { input: profile, encoding: 'utf8' });
assert.equal(extracted, readFileSync('docs/keyshoal.apparmor', 'utf8'));
assert.match(extracted, /^profile keyshoal \/opt\/keyshoal\/keyshoal flags=\(unconfined\) \{$/m);
const conffiles = execFileSync('tar', ['-xO', './conffiles'], {
  input: execFileSync('dpkg-deb', ['--ctrl-tarfile', deb], { maxBuffer: 1 << 24 }), encoding: 'utf8'
});
assert.equal(conffiles, '/etc/apparmor.d/keyshoal\n');
assert.equal(dpkg('--field', 'Package').trim(), 'keyshoal-electron');

const files = execFileSync('tar', ['-tJf', archive], { encoding: 'utf8', maxBuffer: 1 << 24 }).split('\n');
assert.ok(files.some(name => /^keyshoal-linux-[^/]+\/keyshoal$/.test(name)), 'The archive has no executable.');
assert.ok(!files.some(name => name.endsWith('/chrome-sandbox')), 'The archive ships chrome-sandbox.');
console.log(`${deb}: ${entries.size} root-owned entries, no setuid or writable files, no chrome-sandbox, AppArmor profile is a conffile.`);
console.log(`${archive}: no chrome-sandbox.`);
