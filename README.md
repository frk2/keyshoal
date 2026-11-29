# Keyshoal

A local-first password manager for website logins. Keyshoal generates passwords, keeps them in a two-secret encrypted vault, and syncs encrypted changes between equal replicas over Wi-Fi. Every device keeps the whole vault and works offline. Chrome can fill a login from the unlocked desktop vault.

**Early preview.** Linux x64 (`.deb` and portable) and Windows x64 packages include the Chrome companion. The Expo iOS build supports the Simulator and still needs an iPhone-signed build and real-device verification. The application and protocol have not had an independent security review.

## Linux

On Ubuntu 24.04 or newer, install the native app from the review build (CI artifact `keyshoal-linux-x64`) with `sudo apt install ./keyshoal_0.3.0_amd64.deb`. It is a GTK 4 and libadwaita app on the Rust core, with the Chrome extension and relay in `/usr/lib/keyshoal/chrome`. It needs no AppArmor profile. To build it, run `scripts/package-gtk-deb.sh dist` with Rust, a C compiler, `dpkg-dev`, `libgtk-4-dev` and `libadwaita-1-dev`. See [Linux installation](docs/linux.md).

The Electron app is still built, as the package `keyshoal-electron` (`keyshoal-electron_0.1.0_amd64.deb`, CI artifact `keyshoal-electron-linux-x64`), until it is removed. The two packages conflict. The Electron package installs a root-owned copy in `/opt/keyshoal` and a per-app AppArmor profile, so Chromium's sandbox works on Ubuntu 23.10 and later without a setuid helper. On other distributions you can use the portable `keyshoal-linux-x64.tar.xz` instead: extract it and run `./keyshoal`. Do not use `--no-sandbox` with a vault. Neither build is signed, and there is no auto-updater.

To build the Electron `.deb` and archive with Node 22.22+, a C compiler, `dpkg-deb`, and the usual Electron GTK/NSS desktop libraries:

```sh
npm ci
npm exec -- install-electron
npm run package:linux
```

The files are written to `dist/` (replace `x64`/`amd64` if building on another architecture).

Create a vault, use a strong passphrase, and save the random security key offline **separately**. Day to day you unlock a desktop with the passphrase alone. You need the security key only when you create the vault and for recovery:

- **Forgot passphrase?** on the unlock screen takes the security key and a new passphrase. Keyshoal moves the current logins, and both sides of any unresolved conflict, into a new vault with a new security key. On your other devices, delete the old vault and join again with a setup code from the recovered one.
- **Delete vault…** on the unlock screen permanently removes this device's vault and key file after you type `delete`. Other devices keep their own copies.

There is no account or reset service. If you lose both the passphrase and the security key, the vault cannot be opened. Logins are saved in `${XDG_CONFIG_HOME:-~/.config}/keyshoal/logins.vault`, and this device's key file in `logins.keys` beside it. For a backup, copy `logins.vault` while the app is closed. A restored vault without its key file needs the passphrase and the security key once.

## Windows x64

Download and extract the Windows x64 ZIP from the review build, then open `keyshoal.exe` as your normal user. The package includes the same Chrome extension and a Windows native messaging relay and registration script. Follow the [Windows installation and Chrome steps](docs/windows.md).

## Chrome extension on Linux

1. In Chrome, open `chrome://extensions`, enable Developer mode, and choose **Load unpacked**. Select `/usr/lib/keyshoal/chrome/extension` after installing the native `.deb` (`/opt/keyshoal/chrome/extension` for `keyshoal-electron`), or the `chrome/extension` folder of the extracted archive.
2. Copy the extension ID from Chrome. Run `/usr/lib/keyshoal/chrome/install-chrome-host.sh YOUR_EXTENSION_ID` (`/opt/keyshoal/chrome/…` for `keyshoal-electron`), or `./chrome/install-chrome-host.sh YOUR_EXTENSION_ID` in the extracted archive. The optional second argument is `chromium` or `google-chrome-for-testing` for those browser families. If Chrome starts with a custom `--user-data-dir`, pass that absolute path as the third argument. The installer uses Python 3.
3. Open and unlock Keyshoal. Open the extension on an exact matching HTTPS origin, or press **Alt+Shift+K**, then choose the login. Review the form before manually submitting it.

The desktop must run in a Linux session with a private `XDG_RUNTIME_DIR` for the browser bridge. If you use the portable archive, keep it at the same location. If you move it, reload the unpacked extension and re-run the installer with its current ID. Keyshoal never fills HTTP, embedded frames, ambiguous forms, registration forms, or forms that explicitly post to another origin. Some custom or multi-step website forms do not fit these rules.

## iOS and sync

Create a vault on Linux or iOS. Open **Devices** on any unlocked replica and choose **Show setup QR** or **Copy setup code**. Join from the other device with that code and the same passphrase. Setup itself works offline. The new device receives existing records as soon as it discovers a peer with them over Bonjour. There is no master and no IP address to enter.

The sync indicator shows whether the local vault is offline, waiting for changes to reach peers, or synced with the authenticated peers it can currently see. **Pause sync** lets you work offline without turning off Wi-Fi. While paused, you can create, edit, delete, and review conflicts already on that device. If two devices edit the same login offline, both versions remain available. Choose a version from the vault’s conflict screen, then resume sync to share the decision. Delete removes the active login and syncs a tombstone, but does not securely erase the encrypted history.

If you used the prior unmerged hub preview, the local vault migrates its retained encrypted logins after a successful unlock. Use your intended source copy first, then enroll other devices fresh. The prior preview did not record tombstones or original edit ancestry, so it cannot reconstruct that history.

See [iOS build and device tests](docs/ios.md), [Windows installation and build](docs/windows.md), and [Security design and limitations](docs/security.md).

## Development checks

```sh
npm test
npm run test:desktop
npm run test:chrome
npm run test:sync
npm run export:ios
```

Use isolated X11 for the UI tests. Screenshot evidence needs FFmpeg with X11 capture and xdotool. Chrome automation needs `xdotool`, OpenSSL, and `npm exec -- playwright install chromium`. On a machine with Xvfb, run the UI tests under `xvfb-run -a`. Set `KEYSHOAL_REQUIRE_LAN=1` to run the real Bonjour/TCP integration test. The peer UI test requires local multicast and TCP as well as X11.

See [visual verification](docs/verification.md) for the Windows and Linux screenshot archives and what each test covers.

## Rust core for the native apps

The native apps share one Rust core, in a Cargo workspace under `crates/`:

- `keyshoal-core`: the vault, key file, journal, merge, sync protocol, setup codes, password generator and Chrome fill rules. It does no I/O of its own.
- `keyshoal-net`: the LAN transport for Linux and Windows (framed TCP and DNS-SD).
- `keyshoal-ffi`: the app API, with UniFFI.
- `keyshoal-gtk`: the Ubuntu app (GTK 4 and libadwaita), which calls `keyshoal-ffi` directly. It builds only on Linux, with `libgtk-4-dev` and `libadwaita-1-dev`; on other systems it compiles to a stub.

[docs/spec.md](docs/spec.md) gives the v3 format, key hierarchy and protocol, with test vectors. The v3 format does not sync with the Electron app.

```sh
cargo test --workspace --all-features
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo deny check
cargo build -p keyshoal-ffi && cargo run -p keyshoal-bindgen -- generate target/debug/libkeyshoal_ffi.so --language swift --out-dir build/bindings/swift
```
