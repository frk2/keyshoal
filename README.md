# Keyshoal

A local-first password manager. Keyshoal generates passwords, keeps them in a two-secret encrypted vault, and syncs encrypted changes between equal replicas over Wi-Fi. Every device keeps the whole vault and works offline. A website is optional when saving in the app. Chrome can fill a login from the unlocked desktop vault only on its saved HTTPS site.

**Early preview.** Keyshoal runs natively on Ubuntu (GTK 4), Windows (WinUI 3), iPhone and Android, all on one Rust core. The Ubuntu `.deb` and the Windows ZIP include the Chrome companion. None of the builds is signed, there is no auto-updater, and the application and protocol have not had an independent security review.

## Linux

On Ubuntu 24.04 or newer, install the review build (CI artifact `keyshoal-linux-x64`) with `sudo apt install ./keyshoal_0.3.0_amd64.deb`. It is a GTK 4 and libadwaita app on the Rust core, with the Chrome extension and its relay in `/usr/lib/keyshoal/chrome`. To build it, run `scripts/package-gtk-deb.sh dist` with Rust, `dpkg-dev`, `libgtk-4-dev` and `libadwaita-1-dev`. See [Linux installation](docs/linux.md), which also covers upgrading from the Electron app this replaced.

Create a vault, use a strong passphrase, and save the Emergency Kit offline. Unlock needs only the passphrase. **Forgot passphrase?** takes the kit's recovery key and sets a new passphrase on the same vault. **Delete vault…** removes this device's copy after a typed confirmation. There is no account or reset service: if you lose both the passphrase and the recovery key, the vault cannot be opened. The vault is in `${XDG_CONFIG_HOME:-~/.config}/keyshoal` (`keyshoal-v3.vault` and this device's key file `keyshoal-v3.keys`).

## Windows x64

Download and extract the `keyshoal-winui-x64` ZIP from the review build, then open `Keyshoal.exe` as your normal user. The ZIP includes the same Chrome extension and the relay `keyshoal-chrome-host.exe`; Keyshoal registers the relay with Chrome each time it starts. Follow the [Windows installation and Chrome steps](docs/windows.md).

## Chrome extension on Linux

The package registers Keyshoal's relay with Google Chrome and Chromium for every user, so there is no script to run. **Chrome…** in Keyshoal's main menu shows whether Chrome has connected and the one step left:

1. In Chrome, open `chrome://extensions`, enable Developer mode, and choose **Load unpacked**. Select `/usr/lib/keyshoal/chrome/extension`. Do this once per Chrome profile.
2. Open and unlock Keyshoal. On an HTTPS site, the toolbar badge shows how many logins Keyshoal has for that exact origin. Open the extension or press **Alt+Shift+K**, then choose the login: Keyshoal fills it and signs in, or choose **Fill only** to review the form first. On a sign-up page, a Keyshoal icon appears in the password field: click it and choose **Generate, save and fill** to make a new password, save the login and fill the form, or use **Create, save and fill** in the extension; you finish signing up. If you typed a login Keyshoal doesn't have yet, **Save to Keyshoal** adds it; if you typed a new password for a saved login, **Update** saves it. On a change-password page, **Change password** makes and saves a new password and fills the form. Each login keeps its last 5 passwords under **Previous passwords** in the app. Turn off **Let Chrome save logins** in the app's main menu to stop Chrome from adding or changing logins. Save your first name, last name and email under **Your identity…** in the main menu: on a page with a form for them, the popup offers **Fill name and email**; on a sign-up page it suggests your email as the username and fills the form's name and email fields too. The identity syncs with the vault, and new logins in the apps offer your email as the username.

The app must run in a Linux session with a private `XDG_RUNTIME_DIR` for the browser bridge. Keyshoal never fills HTTP, embedded frames, ambiguous forms, or forms that explicitly post to another origin, and it never submits a sign-up form. It remembers each site's sign-in form (synced with the vault) and submits only a form that still matches, or one with a single submit button. A two-step sign-in in one page works; after a full page load, press **Alt+Shift+K** again. Some custom website forms do not fit these rules.

## iPhone and Android

The Expo app in `mobile/` runs on the Rust core: [Android](docs/android.md) and [iOS](docs/ios.md). Create a vault and save its Emergency Kit as a PDF or print it; the app then asks for two groups of the recovery key before you finish. Unlock needs only the passphrase. **Forgot passphrase?** takes the recovery key, typed or scanned from the kit's QR, and sets a new passphrase for the same vault. **Delete vault…** removes this device's copy after a typed confirmation. Settings has **Change passphrase**, **Show Emergency Kit**, **Rotate recovery key** and **Your identity** (name and email, synced, suggested as a new login's username).

After changing a login's password, open the login to find up to five **Previous passwords**, newest first. They stay masked by default. You can reveal one briefly or copy it without revealing it. **Let Chrome save logins** stays in the desktop apps.

To add a device, open **Devices** on an unlocked one and choose **Show setup QR** or **Copy setup code**; join on the new device with that code and the passphrase. The code never contains the recovery key. Devices find each other on the local network (`_keyshoal-v3._tcp`) while the app is open and unlocked, and sync encrypted changes; **Pause sync** works offline. If two devices edit the same login offline, both versions are kept until you choose one. The apps don't sync with the retired Electron app or JS-core preview.

See [iOS build and device tests](docs/ios.md), [Android build and tests](docs/android.md), [Windows installation and build](docs/windows.md), and [Security design and limitations](docs/security.md).

## Development checks

Each app's own page lists its tests: [Linux](docs/linux.md#building-and-testing), [Windows](docs/windows.md#tests), [Android](docs/android.md) and [iOS](docs/ios.md). From the repository root:

```sh
npm ci                     # Playwright for the Chrome tests, the Expo app, and the vector check
npm run check:vectors      # recompute docs/spec.md's test vectors in JavaScript
npm run export:ios         # the Expo app's JS bundle
```

See [verification](docs/verification.md) for local PR checks, manual GitHub builds and their artifacts.

## Rust core for the native apps

The native apps share one Rust core, in a Cargo workspace under `crates/`:

- `keyshoal-core`: the vault, key file, journal, merge, sync protocol, setup codes, password generator and Chrome fill rules. It does no I/O of its own.
- `keyshoal-net`: the LAN transport for Linux and Windows (framed TCP and DNS-SD).
- `keyshoal-ffi`: the app API, with UniFFI.
- `keyshoal-gtk`: the Ubuntu app (GTK 4 and libadwaita), which calls `keyshoal-ffi` directly. It builds only on Linux, with `libgtk-4-dev` and `libadwaita-1-dev`; on other systems it compiles to a stub.
- `keyshoal-chrome-host`: the Chrome native-messaging relay for Linux and Windows, and on Windows the per-user pipe broker the WinUI app starts.

[docs/spec.md](docs/spec.md) gives the v3 format, key hierarchy and protocol, with test vectors, and the Chrome relay's protocol.

```sh
cargo test --workspace --all-features
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo deny check
cargo build -p keyshoal-ffi && cargo run -p keyshoal-bindgen -- generate target/debug/libkeyshoal_ffi.so --language swift --out-dir build/bindings/swift
```
