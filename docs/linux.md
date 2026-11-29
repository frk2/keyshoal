# Linux installation

There are two Linux builds while the native app replaces Electron:

| Package | What it is | Status |
| --- | --- | --- |
| `keyshoal_VERSION_amd64.deb` (package `keyshoal`) | The native GTK 4 and libadwaita app on the Rust core. CI artifact `keyshoal-linux-x64`. | The Ubuntu app from now on. |
| `keyshoal-electron_VERSION_amd64.deb` and `keyshoal-linux-x64.tar.xz` (package `keyshoal-electron`) | The Electron app on the JavaScript core. CI artifact `keyshoal-electron-linux-x64`. | Kept until a later change removes Electron. |

The two packages conflict, because both install `/usr/bin/keyshoal`; installing one removes the other. They do not share a vault: the Rust core uses a new format (`keyshoal-v3.*` files), and the two apps don't sync with each other.

Neither package is signed, and there is no auto-updater.

## The native app (`keyshoal`)

It needs Ubuntu 24.04 LTS or newer, or another distribution with GTK 4.14 and libadwaita 1.5 or newer.

```sh
sha256sum --check --ignore-missing SHA256SUMS
sudo apt install ./keyshoal_0.3.0_amd64.deb
```

Open **Keyshoal** from the app menu or run `keyshoal`. To uninstall, run `sudo apt remove keyshoal`. Your vault stays.

### What the package installs

- `/usr/bin/keyshoal`, the app.
- `/usr/share/applications/app.keyshoal.Vault.desktop` and its icons under `/usr/share/icons/hicolor`. The app ID is `app.keyshoal.Vault`.
- `/usr/lib/keyshoal/chrome/`: the Chrome extension, the native-messaging relay `keyshoal-chrome-host` (the unchanged `desktop/chrome-host.c`), and `install-chrome-host.sh`.

The package depends on `librsvg2-common`, gdk-pixbuf's SVG loader. GTK 4 only recommends it, and without it GTK 4.14 draws the app's SVG icon as a missing-image placeholder.

Every file is owned by root and is not writable by users. There are no maintainer scripts and no setuid files.

**No AppArmor profile.** The Electron package needs one so that Chromium can create the user namespaces for its renderer sandbox on Ubuntu 23.10 and later. The native app is a single GTK process with no Chromium and no sandbox helper, so it needs no profile and no exception to Ubuntu's user-namespace restriction.

### Where your data lives

- The vault is in `${XDG_CONFIG_HOME:-~/.config}/keyshoal`: the folder is mode 0700, and its two files, `keyshoal-v3.vault` (the synced, encrypted journal) and `keyshoal-v3.keys` (this computer's key file), are mode 0600. Keyshoal narrows looser modes, for example after you restore a backup. Copy both files while the app is closed for a backup.
- While the app runs, the Chrome bridge listens on `$XDG_RUNTIME_DIR/keyshoal/host.sock` (folder 0700, socket 0600).

### Locking

Keyshoal locks when you choose **Lock** (Ctrl+L), before the computer suspends (logind `PrepareForSleep`), when the session locks or goes idle (logind `Lock` and `IdleHint`, and the GNOME and freedesktop screen savers' `ActiveChanged`), and after 5 minutes without input in Keyshoal. `KEYSHOAL_IDLE_LOCK_SECONDS` changes that limit, and `0` turns the inactivity timer off; the other triggers stay on. Locking stops sync and clears a password Keyshoal copied, if the clipboard still holds it. A copied password is otherwise cleared after 30 seconds unless you copied something else meanwhile.

### Chrome extension

1. In Chrome, open `chrome://extensions`, turn on Developer mode, choose **Load unpacked**, and select `/usr/lib/keyshoal/chrome/extension`.
2. Copy the extension ID and run `/usr/lib/keyshoal/chrome/install-chrome-host.sh YOUR_EXTENSION_ID`. The optional second argument is `chromium` or `google-chrome-for-testing`, and the third is a custom absolute `--user-data-dir`.
3. Open and unlock Keyshoal. On the exact HTTPS site, open the extension or press **Alt+Shift+K** and choose the login. Review the form before you submit it.

The relay and the extension are the same as with Electron; the app answers the relay with the Rust core's fill rules.

### Building and testing

You need Rust (see `rust-toolchain.toml`), a C compiler, `dpkg-dev`, and `libgtk-4-dev` and `libadwaita-1-dev`.

```sh
cargo run -p keyshoal-gtk                     # run from the source tree
cargo test -p keyshoal-gtk                    # unit tests for the platform glue
scripts/package-gtk-deb.sh dist               # build dist/keyshoal_VERSION_ARCH.deb
node tests/gtk/deb_check.mjs dist/keyshoal_*_amd64.deb
```

The UI tests drive the real app through AT-SPI, the accessibility API, each app on its own Xvfb display inside a private D-Bus session. They need `xvfb`, `at-spi2-core`, `python3-gi`, `gir1.2-atspi-2.0`, `gir1.2-gtk-4.0`, `ffmpeg` and `poppler-utils`; the Chrome test also needs `npm ci` and `npm exec -- playwright install chromium`.

```sh
dbus-run-session -- python3 tests/gtk/ui_smoke.py     # create, kit, lock, recovery, logins…
dbus-run-session -- python3 tests/gtk/sync_smoke.py   # three replicas over the LAN
dbus-run-session -- node tests/gtk/chrome_smoke.mjs   # the extension fills from the app
```

`KEYSHOAL_TEST_BINARY` picks the app (default `target/debug/keyshoal`), `KEYSHOAL_EVIDENCE` a folder for screenshots, and `KEYSHOAL_XVFB` another Xvfb. Screenshots black out the recovery key, QR codes and revealed passwords other than the fixed test password. The `linux-gtk` CI job builds the `.deb` on Ubuntu 24.04, installs it, and runs all of these against `/usr/bin/keyshoal`.

The tests use three test-only switches, read from the environment: `KEYSHOAL_DATA_DIR` (a vault folder per replica; it also lets several instances run side by side), `KEYSHOAL_TEST_LOGIND_BUS=session` (listen for the logind signals on the session bus, where a test can send them), and `KEYSHOAL_TEST_KIT_PDF` (print the Emergency Kit straight to that PDF instead of opening the print dialog).

## The Electron app (`keyshoal-electron`)

Use this only if you need the Electron build; it will be removed.

```sh
sudo apt install ./keyshoal-electron_0.1.0_amd64.deb
```

It installs a root-owned copy in `/opt/keyshoal`, a `/usr/bin/keyshoal` link, a menu entry, and `/etc/apparmor.d/keyshoal`.

### Why the Electron package has an AppArmor profile

Ubuntu 23.10 and later stop programs from creating unprivileged user namespaces unless an AppArmor profile allows it. Chromium needs them for the sandbox that isolates each Keyshoal window from the vault. Without one, Electron would fall back to a setuid-root helper or refuse to start.

The profile allows user namespaces for exactly `/opt/keyshoal/keyshoal`. It does not confine or grant anything else, and it does not lower the restriction for other programs. The package loads it on install and unloads it on removal. The install folder must be root-owned for this to be safe: the profile is matched by path, so if a user could write to `/opt/keyshoal`, any program running as that user could put its own file there and get the same exception.

Keyshoal ships no setuid file. Do not make `chrome-sandbox` from another build setuid root, and do not lower `kernel.apparmor_restrict_unprivileged_userns` system-wide for Keyshoal. Never start a password vault with `--no-sandbox`.

### Portable archive

On distributions without the Ubuntu restriction, such as Fedora, Arch, or Debian 12 with defaults, extract `keyshoal-linux-x64.tar.xz` and run `./keyshoal` from the extracted folder. On Ubuntu 23.10 or later the portable folder stops with Chromium's `No usable sandbox!` error. Install the `.deb` instead.

### Chrome extension with Electron

After installing `keyshoal-electron`, load the unpacked extension from `/opt/keyshoal/chrome/extension` and run `/opt/keyshoal/chrome/install-chrome-host.sh YOUR_EXTENSION_ID`. With the portable archive, use the `chrome` folder in the extracted archive and keep that folder in place.
