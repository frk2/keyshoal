# Linux installation

The Linux app is `keyshoal_VERSION_amd64.deb` (package `keyshoal`): the native GTK 4 and libadwaita app on the Rust core, with the Chrome extension and its relay. Its CI artifact is `keyshoal-linux-x64`. The package is not signed, and there is no auto-updater.

## Install

It needs Ubuntu 24.04 LTS or newer, or another distribution with GTK 4.14 and libadwaita 1.5 or newer.

```sh
sha256sum --check --ignore-missing SHA256SUMS
sudo apt install ./keyshoal_0.3.0_amd64.deb
```

Open **Keyshoal** from the app grid or run `keyshoal`. To pin it, right-click
its icon in the Ubuntu dock and choose **Pin to Dock** (or **Add to Favorites**
on older versions). To uninstall, run `sudo apt remove keyshoal`. Your vault stays.

### What the package installs

- `/usr/bin/keyshoal`, the app.
- `/usr/share/applications/app.keyshoal.Vault.desktop` and its icons under `/usr/share/icons/hicolor`. The app ID is `app.keyshoal.Vault`.
- `/usr/lib/keyshoal/chrome/`: the Chrome extension and the native-messaging relay `keyshoal-chrome-host` (`crates/keyshoal-chrome-host`, a small Rust program; its protocol is in [spec.md](spec.md#chrome-native-messaging-relay)).
- `com.keyshoal.desktop.json` in `/etc/opt/chrome/native-messaging-hosts`, `/etc/chromium/native-messaging-hosts` and `/etc/opt/chrome_for_testing/native-messaging-hosts`: the relay registered for the extension's fixed ID with Google Chrome, Chromium and Chrome for Testing, for every user and Chrome profile. They are ordinary package files, not conffiles, so `apt remove` deletes them.

The package depends on `librsvg2-common`, gdk-pixbuf's SVG loader. GTK 4 only recommends it, and without it GTK 4.14 draws the app's SVG icon as a missing-image placeholder.

Every file is owned by root and is not writable by users, and there are no setuid files. The package has no conffiles.

### Upgrades from the Electron app

Keyshoal on Linux used to be an Electron app on a JavaScript core, installed in `/opt/keyshoal` with the AppArmor profile `/etc/apparmor.d/keyshoal`. It is removed, and it came in two packages. Installing this package over either one:

- removes `/opt/keyshoal`, including the old Chrome extension folder, and unloads the AppArmor profile;
- prints how to move Chrome over. In `chrome://extensions`, remove the old Keyshoal extension and choose **Load unpacked** with `/usr/lib/keyshoal/chrome/extension`. The package registers the relay itself.

What happens to the profile file depends on the old package:

- **`keyshoal` before 0.3.0.** This is an upgrade of the same package, so this package's maintainer scripts unload the profile and delete the file, which dpkg would otherwise keep as an obsolete conffile (`dpkg-maintscript-helper rm_conffile`).
- **`keyshoal-electron`** (the Electron package's name once the GTK app took `keyshoal`). This package conflicts with it and replaces it, so apt removes it, and its own `prerm` unloads the profile. The file stays on disk, still owned by the removed `keyshoal-electron`, until you run `sudo apt purge keyshoal-electron`; the install prints that command. Leaving it is harmless: the profile only lets `/opt/keyshoal/keyshoal`, which no longer exists and which only root could create, make user namespaces. It confines and grants nothing else. This package does not delete a file that belongs to another package.

CI tests both upgrades on Ubuntu 24.04 with AppArmor (job `linux-gtk`): the profile is loaded before, not loaded after, and the file is gone after the upgrade or after the purge.

The new app uses a new vault format, so create or join a vault in it. The old vault's files (`logins.vault`, `logins.keys`) stay in the same folder, untouched.

**No AppArmor profile.** The Electron app needed one so that Chromium could create the user namespaces for its renderer sandbox on Ubuntu 23.10 and later. The native app is a single GTK process with no Chromium and no sandbox helper, so it needs no profile and no exception to Ubuntu's user-namespace restriction.

### Where your data lives

- The vault is in `${XDG_CONFIG_HOME:-~/.config}/keyshoal`: the folder is mode 0700, and its two files, `keyshoal-v3.vault` (the synced, encrypted journal) and `keyshoal-v3.keys` (this computer's key file), are mode 0600. If the folder or a file is a symlink, belongs to another user, or is open to other users (for example after restoring a backup), Keyshoal refuses to start and shows the `chmod` command that fixes it; it doesn't change modes by itself. Copy both files while the app is closed for a backup.
- While the app runs, the Chrome bridge listens on `$XDG_RUNTIME_DIR/keyshoal/host.sock` (folder 0700, socket 0600).

### Locking

By default, Keyshoal locks with your desktop session (logind `Lock` or `LockedHint`). Choose **Vault locking…** in the main menu to change the options for this device:

- **Lock when the computer sleeps** locks on logind `PrepareForSleep` before suspend or hibernate. When enabled, Keyshoal holds a sleep delay inhibitor until the keys are gone, up to logind's `InhibitDelayMaxSec`.
- **Lock when the desktop goes idle or blanks** includes logind `IdleHint` and GNOME or freedesktop screen saver activation. Blanking alone is not a session lock.
- **Lock after 1 hour without using Keyshoal** counts input in Keyshoal, not input in other apps. If set, `KEYSHOAL_IDLE_LOCK_SECONDS` overrides the timer on this device (`0` disables it).

Keyshoal finds the logind session with `GetSession("auto")` or falls back to your user's display session. If it can't find a session for screen locking, it tells you when you unlock. You can always choose **Lock** (Ctrl+L).

Locking closes every dialog, including the print dialog and any open confirmation (whose action then does nothing), stops sync, and clears a password Keyshoal copied if the clipboard still holds it. These events also clear the screens shown before unlocking, so a recovery key, setup code or passphrase typed there doesn't stay on screen.

If a lock, a quit or a crash comes before a new Emergency Kit (after Create or Rotate recovery key) passes its save check, the next unlock shows the kit and the check again. A small marker file in the vault folder, `keyshoal-gtk.kit-unconfirmed`, records this. It holds no secret.

Copies from Keyshoal carry the `x-kde-passwordManagerHint: secret` type, which asks clipboard managers that honour it (such as KDE's Klipper) to leave them out of their history. The recovery-key groups on screen can't be selected, so they can't be copied around this path. A copied password is otherwise cleared after 30 seconds unless you copied something else meanwhile. The clipboard timer and the optional inactivity timer count time spent suspended.

### Chrome extension

The extension's manifest holds a public key (`"key"`), so its ID is `ikoicllklhklhofambnhoemholobnobc` wherever it is loaded from. The package registers the relay for that ID in Chrome's system-wide folders (see [What the package installs](#what-the-package-installs)); Chrome reads them for every user and profile, also with a custom `--user-data-dir`. What is left is loading the extension, and **Chrome…** in the main menu walks you through it:

1. In Chrome, open `chrome://extensions`, turn on Developer mode, choose **Load unpacked**, and select `/usr/lib/keyshoal/chrome/extension` (**Copy folder path** in the Chrome dialog copies it). Do this once per Chrome profile.
2. Open and unlock Keyshoal. On the exact HTTPS site, open the extension or press **Alt+Shift+K** and choose the login: it fills and signs in, or **Fill only** lets you review the form first. On a sign-up page, click the Keyshoal icon in the password field and choose **Generate, save and fill**, or use **Create, save and fill** in the popup: Keyshoal generates and saves a new login, then fills the form. On a change-password page, **Change password** saves a new password and fills the form; the login keeps its last 5 passwords under **Previous passwords**. **Let Chrome save logins** in the main menu turns this off.

The Chrome dialog shows whether the package's registration is in place (**Keyshoal helper**: installed for Google Chrome and Chromium) and whether Chrome has reached Keyshoal since it started (**Extension**: connected, with the time of the last request). The app cannot see Chrome's extension list, so "connected" means a request arrived. Once one has, the steps are hidden.

**Upgrading from a build with `install-chrome-host.sh`.** That script wrote a per-user registration, such as `~/.config/google-chrome/NativeMessagingHosts/com.keyshoal.desktop.json`, for the extension's old path-based ID. Chrome reads a per-user registration before the system-wide one, so it would keep Chrome out. Keyshoal removes it when it starts, but only when it is a small regular file of yours for `com.keyshoal.desktop` that names the packaged relay (`/usr/lib/keyshoal/chrome/keyshoal-chrome-host`, or the Electron app's `/opt/keyshoal/...`); a registration for any other relay, such as your own build, stays. In `chrome://extensions`, remove the old Keyshoal extension and load it again: its ID changed.

For development, register your own relay per user: write a host manifest naming `target/debug/keyshoal-chrome-host` and `chrome-extension://ikoicllklhklhofambnhoemholobnobc/` to `~/.config/google-chrome/NativeMessagingHosts/com.keyshoal.desktop.json` (`tests/gtk/chrome_smoke.mjs` does the same in its test profile).

For each message, Chrome starts the relay, which passes it to the app's socket and the reply back; the app answers with the Rust core's fill rules. Without the app, the relay answers that Keyshoal is not running. The relay connects only when the socket's folder is private to you and the app on the other end runs as you.

### Try a Linux CI build without replacing the installed package

The updater uses the newest run on the selected branch (default `main`) with a
successful `linux-gtk` job and an unexpired `keyshoal-linux-x64` artifact.
Pushes no longer produce packages, so check the commit the updater prints.
A [manual build](verification.md#manual-github-builds) with target `linux-gtk`
produces a fresh package for that branch.

With `gh` authenticated to GitHub, install the updater from a checkout:

```sh
install -Dm755 scripts/keyshoal-dev-update ~/.local/bin/keyshoal-dev-update
keyshoal-dev-update                     # or: keyshoal-dev-update BRANCH
```

It verifies the CI artifact's `.deb` against its SHA-256 checksum, unpacks it
without sudo under `~/.local/opt/keyshoal-dev/`, and switches the `current`
symlink. It doesn't install or remove the system package.

- **Use the dev build.** Quit the installed Keyshoal. Run `keyshoal-dev` if you
  have the launcher wrapper, or run
  `~/.local/opt/keyshoal-dev/current/usr/bin/keyshoal`. The updater writes a
  Google Chrome per-user manifest at
  `~/.config/google-chrome/NativeMessagingHosts/com.keyshoal.desktop.json`
  that points to the dev relay. It takes precedence over the installed relay.
  To test the matching extension too, load it from
  `~/.local/opt/keyshoal-dev/current/usr/lib/keyshoal/chrome/extension`
  and reload it after updating builds.
- **Return to the installed `.deb`.** Quit the dev app, remove the per-user
  manifest above so Chrome falls back to the system registration, and open
  `/usr/bin/keyshoal`. If you loaded the dev extension, replace it in
  `chrome://extensions` with the packaged one at
  `/usr/lib/keyshoal/chrome/extension`. Both copies have the same extension
  ID, so load only the one you mean to use. See below for switching a
  dev app-grid launcher back to the package.

The manifest selects the relay binary, not the vault. The two apps normally
use the same vault location and Chrome socket, so quit one before starting
the other. Running the updater again restores the dev manifest.

### Building and testing

You need Rust (see `rust-toolchain.toml`), `dpkg-dev`, and `libgtk-4-dev` and `libadwaita-1-dev`.

```sh
cargo run -p keyshoal-gtk                     # run from the source tree
cargo test -p keyshoal-gtk                    # unit tests for the platform glue
cargo test -p keyshoal-chrome-host            # the Chrome relay: framing, limits, timeouts, peer checks
scripts/package-gtk-deb.sh dist               # build dist/keyshoal_VERSION_ARCH.deb
node tests/gtk/deb_check.mjs dist/keyshoal_*_amd64.deb
```

To add a development build to the Ubuntu app grid and dock without sudo, install
`desktop-file-utils` if needed, then register the launcher once:

```sh
cargo build -p keyshoal-gtk
scripts/install-gtk-launcher.sh
# Or, if you use a wrapper that launches an unpacked CI build:
scripts/install-gtk-launcher.sh ~/.local/bin/keyshoal-dev
```

The script installs the packaged icons and uses the same desktop ID as the
installed app. That keeps the app-grid entry, running windows (including
`cargo run -p keyshoal-gtk`), and any pin together, without a second dock icon.
If you had a separate `keyshoal-dev.desktop` launcher, remove it to avoid a
duplicate app-grid entry. Rebuilding from source or updating the wrapper's
build doesn't require reinstalling the launcher. To go back to launching the
`.deb` from the app grid, remove
`${XDG_DATA_HOME:-$HOME/.local/share}/applications/app.keyshoal.Vault.desktop`.

The UI tests drive the real app through AT-SPI, the accessibility API, each app on its own Xvfb display inside a private D-Bus session. They need `xvfb`, `at-spi2-core`, `python3-gi`, `gir1.2-atspi-2.0`, `gir1.2-gtk-4.0`, `ffmpeg` and `poppler-utils`; the Chrome test also needs `npm ci` and `npm exec -- playwright install chromium`. Without `KEYSHOAL_TEST_CHROME_DIR` (the installed `/usr/lib/keyshoal/chrome`), it uses `extension/` and builds the relay with cargo.

```sh
dbus-run-session -- python3 tests/gtk/ui_smoke.py     # create, kit, lock, recovery, logins…
dbus-run-session -- python3 tests/gtk/sync_smoke.py   # three replicas over the LAN
dbus-run-session -- node tests/gtk/chrome_smoke.mjs   # the extension fills from the app
```

`KEYSHOAL_TEST_BINARY` picks the app (default `target/debug/keyshoal`), `KEYSHOAL_EVIDENCE` a folder for screenshots, and `KEYSHOAL_XVFB` another Xvfb. Screenshots black out the recovery key, QR codes and revealed passwords other than the fixed test password. The `linux-gtk` CI job builds the `.deb` on Ubuntu 24.04, installs it, and runs all of these against `/usr/bin/keyshoal`.

The tests use two environment switches:

- `KEYSHOAL_DATA_DIR`: a vault folder per replica. It also lets several instances run side by side.
- `KEYSHOAL_TEST_LOGIND_BUS=session`: also watch a logind on the session bus, where `tests/gtk/fake_logind.py` runs. It adds a source and can't turn off the system bus's logind. The tests hide the host's logind by pointing `DBUS_SYSTEM_BUS_ADDRESS` at nothing, so it can't interfere.

The fake logind answers the same `GetSession("auto")`, `GetUser` → `Display` and `Inhibit` calls as the real one, so the session lookup and the sleep inhibitor are tested through the app's real code. The kit is printed through the real print dialog's **Print to File**.
