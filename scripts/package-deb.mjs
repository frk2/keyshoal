// Builds the Debian/Ubuntu package from the packaged Linux directory.
//
// The package installs a root-owned tree at /opt/keyshoal and an AppArmor
// profile that grants Chromium's user namespace sandbox to exactly
// /opt/keyshoal/keyshoal. Hosts that restrict unprivileged user namespaces
// (Ubuntu 23.10 and later) can then run the full renderer sandbox without a
// setuid helper and without lowering the restriction for other programs.
import { execFileSync } from 'node:child_process';
import { chmod, cp, mkdir, readFile, rm, symlink, writeFile } from 'node:fs/promises';
import path from 'node:path';

const debianArch = { x64: 'amd64', arm64: 'arm64' };

// Shared libraries the Electron executable links, from its ELF NEEDED entries
// (libc and libgcc are always present; libffmpeg is bundled). The t64 names
// are Ubuntu 24.04+ and Debian 13; the alternatives are older releases.
const depends = [
  'libasound2t64 | libasound2',
  'libatk-bridge2.0-0t64 | libatk-bridge2.0-0',
  'libatk1.0-0t64 | libatk1.0-0',
  'libatspi2.0-0t64 | libatspi2.0-0',
  'libcairo2',
  'libcups2t64 | libcups2',
  'libdbus-1-3',
  'libexpat1',
  'libgbm1',
  'libglib2.0-0t64 | libglib2.0-0',
  'libgtk-3-0t64 | libgtk-3-0',
  'libnspr4',
  'libnss3',
  'libpango-1.0-0',
  'libudev1',
  'libx11-6',
  'libxcb1',
  'libxcomposite1',
  'libxdamage1',
  'libxext6',
  'libxfixes3',
  'libxkbcommon0',
  'libxrandr2'
];

const postinst = `#!/bin/sh
set -e
# Load the per-app profile so Chromium can start its user namespace sandbox.
if [ "$1" = configure ] && aa-enabled --quiet 2>/dev/null; then
  apparmor_parser -r -T -W /etc/apparmor.d/keyshoal || {
    echo 'keyshoal: the AppArmor profile did not load. Keyshoal will refuse to start without its sandbox on hosts that restrict user namespaces.' >&2
  }
fi
`;

const prerm = `#!/bin/sh
set -e
if [ "$1" = remove ] && aa-enabled --quiet 2>/dev/null; then
  apparmor_parser -R /etc/apparmor.d/keyshoal 2>/dev/null || true
fi
`;

const postrm = `#!/bin/sh
set -e
if [ "$1" = purge ]; then
  rm -f /etc/apparmor.d/cache/keyshoal /var/cache/apparmor/*/keyshoal
fi
`;

const desktopEntry = `[Desktop Entry]
Type=Application
Name=Keyshoal
Comment=Local-first password manager
Exec=/opt/keyshoal/keyshoal %U
Terminal=false
Categories=Utility;
StartupWMClass=keyshoal
`;

export async function buildDeb(directory, distributionMode) {
  const { version } = JSON.parse(await readFile('package.json', 'utf8'));
  const arch = debianArch[process.arch];
  if (!arch) throw new Error('No Debian architecture for ' + process.arch);
  const root = path.join(path.dirname(directory), 'keyshoal-deb');
  await rm(root, { recursive: true, force: true });
  const opt = path.join(root, 'opt', 'keyshoal');
  await mkdir(path.dirname(opt), { recursive: true });
  await cp(directory, opt, { recursive: true, verbatimSymlinks: true });
  await mkdir(path.join(root, 'etc', 'apparmor.d'), { recursive: true });
  await cp(path.join('docs', 'keyshoal.apparmor'), path.join(root, 'etc', 'apparmor.d', 'keyshoal'));
  await mkdir(path.join(root, 'usr', 'bin'), { recursive: true });
  await symlink('/opt/keyshoal/keyshoal', path.join(root, 'usr', 'bin', 'keyshoal'));
  await mkdir(path.join(root, 'usr', 'share', 'applications'), { recursive: true });
  await writeFile(path.join(root, 'usr', 'share', 'applications', 'keyshoal.desktop'), desktopEntry);
  // Every file is 0644 or 0755 and dpkg-deb records root ownership, so no
  // installed file is writable by a user or carries a setuid/setgid bit.
  await distributionMode(root);

  const size = execFileSync('du', ['-sk', '--apparent-size', root], { encoding: 'utf8' }).split('\t')[0];
  const control = path.join(root, 'DEBIAN');
  await mkdir(control, { mode: 0o755 });
  await writeFile(path.join(control, 'control'), [
    // The native GTK app's package is `keyshoal`; this Electron build is
    // `keyshoal-electron` until it is removed. Both install /usr/bin/keyshoal.
    'Package: keyshoal-electron',
    'Version: ' + version,
    'Section: utils',
    'Priority: optional',
    'Architecture: ' + arch,
    'Installed-Size: ' + size,
    'Maintainer: Keyshoal <keyshoal@keyshoal.invalid>',
    'Depends: ' + depends.join(', '),
    'Recommends: apparmor, python3',
    'Conflicts: keyshoal',
    'Description: Local-first password manager with peer-to-peer sync',
    ' Keyshoal keeps logins in an encrypted local vault and syncs encrypted',
    ' changes between devices over the local network. This package includes',
    ' the Chrome extension and native messaging host under /opt/keyshoal/chrome',
    ' and an AppArmor profile that lets the app start its Chromium sandbox.',
    ''
  ].join('\n'));
  await writeFile(path.join(control, 'conffiles'), '/etc/apparmor.d/keyshoal\n');
  for (const [name, body] of [['postinst', postinst], ['prerm', prerm], ['postrm', postrm]]) {
    await writeFile(path.join(control, name), body);
    await chmod(path.join(control, name), 0o755);
  }
  await chmod(path.join(control, 'control'), 0o644);
  await chmod(path.join(control, 'conffiles'), 0o644);

  const filename = path.join(path.dirname(directory), `keyshoal-electron_${version}_${arch}.deb`);
  execFileSync('dpkg-deb', ['--root-owner-group', '-Zxz', '-z3', '--build', root, filename], { stdio: 'inherit' });
  await rm(root, { recursive: true, force: true });
  return filename;
}
