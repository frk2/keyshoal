# Android build and tests

The Android app is the Expo app in `mobile/` on the Rust core. The Expo module
`mobile/modules/keyshoal-native` calls `keyshoal-ffi` from Kotlin through its
UniFFI bindings (JNA), and runs nearby sync with `NsdManager` and TCP.

## Build

Requirements, all user-level: Node 22.22+, JDK 17, the Android SDK with
platform 37 and NDK 27.1.12297006 (the version React Native 0.88 pins), the
Rust toolchain from `rust-toolchain.toml` with the `aarch64-linux-android`
and `x86_64-linux-android` targets, and `cargo install cargo-ndk`.

```sh
npm ci
npm -w @keyshoal/mobile run rust:android     # .so files and Kotlin bindings into the module
cd mobile
npx expo prebuild --platform android --no-install
cd android && ./gradlew assembleRelease      # app/build/outputs/apk/release/app-release.apk
# For the UI tests: the same build with screen capture allowed
./gradlew assembleRelease -PkeyshoalAllowScreenshots=true
```

The Rust core is built for `arm64-v8a` (phones) and `x86_64` (the emulator)
only, and the app is limited to those two ABIs. The release build type is
signed with the debug key, so the APK installs with `adb install` but is not
for a store. The CI job **android** publishes the protected build as
`keyshoal-android.apk`; the screenshot build is used only by the tests.

## Data and privacy

- The core owns `filesDir/keyshoal`: the vault file and this device's key
  file. Android backup is off (`allowBackup="false"`).
- The window has `FLAG_SECURE`, so screenshots, screen recording and the
  recents thumbnail show nothing. Only a build made with
  `./gradlew assembleRelease -PkeyshoalAllowScreenshots=true` leaves it off;
  the UI tests use that build, and CI checks that the other one captures
  blank.
- Copying a password or setup code marks the clip sensitive and clears it
  after 30 seconds unless something else was copied since.
- The vault locks when the screen turns off by default. In **Settings → Vault
  locking**, you can change that or enable locking when you leave Keyshoal or
  after one hour without using it. Nearby sync still stops in the background.
  A print or share sheet that Keyshoal opens does not count as leaving the app.
  If an enabled screen-off or inactivity trigger locks the vault while a sheet
  is open, it closes the sheet and deletes cached kit PDFs.

## Nearby sync and permissions

The app advertises and browses `_keyshoal-v3._tcp` with `NsdManager`, under a
random `ks-` instance name, and moves `SyncSession` packets over TCP in
4-byte big-endian length frames capped at `max_incoming()`, with the rules of
the desktop transport in [the spec](spec.md#lan-transport-linux-windows).
Sync runs only while the app is open and unlocked.

The app targets API 36. Apps targeting API 36 or lower get local network
access with `INTERNET`; no runtime prompt is needed. Android 17 enforces
local network protection for apps that target API 37: moving the target to
37 means declaring `ACCESS_LOCAL_NETWORK` (in the `NEARBY_DEVICES` group) and
requesting it at runtime before starting sync, because the app also accepts
incoming connections. See [Local network permission](https://developer.android.com/privacy-and-security/local-network-permission).

## Tests

`mobile/tests/android-driver.mjs` drives the installed app through `adb` and
`uiautomator`. React Native `testID`s appear as resource IDs; the app has no
test hooks. Install the build made with `-PkeyshoalAllowScreenshots=true`.

```sh
KEYSHOAL_EVIDENCE=build/android-evidence node mobile/tests/android-smoke.mjs emulator-5554
KEYSHOAL_EVIDENCE=build/android-evidence node mobile/tests/android-sync.mjs emulator-5554 emulator-5556
```

- **Smoke** (one emulator): create a vault; the Emergency Kit, saved as a PDF
  through the system print dialog to Downloads (then deleted); the save check
  with wrong and right groups; a login with reveal and previous passwords
  with masked copy and re-hiding on background; lock, a wrong passphrase,
  unlock; change passphrase; forgot passphrase with the recovery key (same
  vault, same logins); the kit again; the screen turning off while the print
  dialog shows the kit (the dialog closes and the vault locks); lock on
  background; delete vault.
- **Sync** (two emulators on the emulator's shared virtual Wi-Fi, emulator
  36.5 or later): join with the setup QR (decoded from an unsaved capture),
  sync, an offline conflict resolved on one device and converged on the
  other, password history refreshing on an open login after sync, a passphrase
  change reaching the other device, and a login added on the joined device.

The tests type only fixed test passphrases and passwords. The recovery key
is read from the screen into memory and typed back; it is never printed, and
the kit screenshots show it hidden.
