# Linux installation

Each review build publishes two Linux x64 files with their SHA-256 digests in `SHA256SUMS`:

- `keyshoal_VERSION_amd64.deb` for Ubuntu and Debian. Use this on Ubuntu 23.10 and later.
- `keyshoal-linux-x64.tar.xz`, a portable folder for distributions that allow Chromium's unprivileged user namespace sandbox.

Neither is signed, and there is no auto-updater. Install each new build, because Electron security fixes arrive with it.

## Ubuntu and Debian

```sh
sha256sum --check --ignore-missing SHA256SUMS
sudo apt install ./keyshoal_0.1.0_amd64.deb
```

Open **Keyshoal** from the app menu or run `keyshoal`. To update, install the newer `.deb` the same way. To uninstall, run `sudo apt remove keyshoal`. Your vault in `${XDG_CONFIG_HOME:-~/.config}/keyshoal` stays.

### What the package changes, and why

Ubuntu 23.10 and later stop programs from creating unprivileged user namespaces unless an AppArmor profile allows it. Chromium needs them for the sandbox that isolates each Keyshoal window from the vault. Without one, Electron would fall back to a setuid-root helper or refuse to start.

The package installs:

- The app in `/opt/keyshoal`, owned by root and not writable by users, with a `/usr/bin/keyshoal` link and a menu entry.
- `/etc/apparmor.d/keyshoal`, a profile that allows user namespaces for exactly `/opt/keyshoal/keyshoal`. It does not confine or grant anything else, and it does not lower the restriction for other programs. The package loads it on install and unloads it on removal.

The install folder must be root-owned for this to be safe. The profile is matched by path, so if a user could write to `/opt/keyshoal`, any program running as that user could put its own file there and get the same exception.

Keyshoal ships no setuid file. Do not make `chrome-sandbox` from another build setuid root, and do not lower `kernel.apparmor_restrict_unprivileged_userns` system-wide for Keyshoal. Never start a password vault with `--no-sandbox`.

## Portable archive

On distributions without the Ubuntu restriction, such as Fedora, Arch, or Debian 12 with defaults, extract the archive and run `./keyshoal` from the extracted folder. On Ubuntu 23.10 or later the portable folder stops with Chromium's `No usable sandbox!` error. Install the `.deb` instead.

## Chrome extension

After installing the `.deb`, load the unpacked extension from `/opt/keyshoal/chrome/extension` and run `/opt/keyshoal/chrome/install-chrome-host.sh YOUR_EXTENSION_ID`. With the portable archive, use the `chrome` folder in the extracted archive and keep that folder in place. The [README](../README.md#chrome-extension-on-linux) has the full steps.
