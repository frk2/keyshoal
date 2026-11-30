# iOS build and device tests

The iPhone app is the Expo app in `mobile/` (Expo SDK 58) on the Rust core.
The Expo module `mobile/modules/keyshoal-native` calls `keyshoal-ffi` from
Swift through its UniFFI bindings, with the library linked from a static
XCFramework, and runs nearby sync with Network.framework. Expo Go cannot load
this module. The project includes no signing data; `app.json` names the EAS
project (`extra.eas.projectId`, `owner`), which is not a secret.

## Build

On a Mac with Xcode, Node 22.22+, CocoaPods and the Rust toolchain from
`rust-toolchain.toml` with the `aarch64-apple-ios` and `aarch64-apple-ios-sim`
targets:

```sh
npm ci
npm -w @keyshoal/mobile run rust:ios    # Generated/KeyshoalFFI.xcframework and the Swift bindings
cd mobile
npx expo prebuild --platform ios --no-install
cd ios && pod install
xcodebuild -workspace Keyshoal.xcworkspace -scheme Keyshoal -configuration Release \
  -destination 'generic/platform=iOS Simulator' CODE_SIGNING_ALLOWED=NO build
```

The XCFramework holds device (`arm64`) and Apple-silicon Simulator builds.
Linux can still export the JavaScript bundle (`npm run export:ios`), but the
native build runs only on macOS. The **ios-simulator** job in CI builds the
app on `macos-26` and publishes it as `keyshoal-ios-simulator-arm64`; on a
Mac, unpack it and run `xcrun simctl install booted Keyshoal.app`. That does
not install it on a real iPhone.

For a physical iPhone, use an authorized Apple Developer team, a matching
bundle identifier and a device provisioning profile, and build from `mobile/`
with `npx expo run:ios`, or link an EAS project with `eas init` and run
`eas build --platform ios --profile preview`. Do not commit signing
credentials.

## TestFlight (EAS)

EAS Build compiles the app on Expo's macOS workers. Its `eas-build-pre-install`
hook (`mobile/scripts/eas-build-rust-ios.sh`) installs the toolchain from
`rust-toolchain.toml` and runs `rust:ios` before the pods are installed. The
`production` profile makes a store-signed build; EAS keeps the build number
(`appVersionSource: remote`) and raises it on each build. With an App Store
Connect API key with the Admin role, kept outside the repository (for example
`~/.appstoreconnect/private_keys/`, mode 600), from `mobile/`:

```sh
export EXPO_ASC_API_KEY_PATH=~/.appstoreconnect/private_keys/AuthKey_<KEY_ID>.p8
export EXPO_ASC_KEY_ID=<KEY_ID> EXPO_ASC_ISSUER_ID=<ISSUER_ID> EXPO_APPLE_TEAM_ID=<TEAM_ID>
npx eas-cli build --platform ios --profile production
```

The first build creates the distribution certificate and App Store
provisioning profile and keeps them in EAS; that step needs an interactive
terminal. `submit.production.ios.ascAppId` in `eas.json` names the App Store
Connect record ("Keyshoal"). `eas submit` does not read the variables above,
so add `ascApiKeyPath`, `ascApiKeyId` and `ascApiKeyIssuerId` to that profile
in your copy only, without committing them, then run
`npx eas-cli submit --platform ios --latest`. The build reaches TestFlight's
internal group "Team (Expo)" after Apple processes it, with no beta review.

## Data and privacy

- The core owns `Application Support/Keyshoal`: the vault file and this
  device's key file, with complete file protection and excluded from backup.
  Nothing is kept in the Keychain: on launch the app deletes the plain
  security key that the JS-core preview stored there.
  The JS-core preview's `mobile.vault` in the same folder is removed on first
  launch; the v3 format does not read it.
- Screen capture protection (expo-screen-capture) blanks screenshots and
  recordings and covers the app switcher. Only a build made with
  `xcodebuild … KEYSHOAL_ALLOW_SCREENSHOTS=YES` leaves it off, for UI tests.
- Copied passwords and setup codes are local to the device and expire after
  30 seconds.
- The default screen-lock trigger follows iOS protected-data notifications.
  Very brief locks or a device without a passcode may not emit one. In
  **Settings → Vault locking**, turn on **Lock when you leave Keyshoal** if
  you want the vault to lock every time iOS backgrounds the app. Locking
  after an hour without using Keyshoal is also optional and counts time
  suspended. Nearby sync stops in the background regardless. A lock closes
  any share or print sheet showing the Emergency Kit and deletes cached kit PDFs.

## Nearby sync

The app advertises and browses `_keyshoal-v3._tcp` (listed in
`NSBonjourServices`) with `NWListener` and `NWBrowser`, and moves
`SyncSession` packets over TCP in 4-byte big-endian length frames capped at
`max_incoming()`, with the rules of the desktop transport in
[the spec](spec.md#lan-transport-linux-windows). iOS asks for local network
access the first time sync starts (`NSLocalNetworkUsageDescription`). Sync
runs only while the app is open and unlocked.

## Real-device acceptance

- With the phone offline, create a vault, save the Emergency Kit as a PDF,
  pass the save check, add and edit a login, lock and unlock.
- Forgot passphrase with the kit's QR scanned by the camera, then the same
  logins. Delete the vault from the unlock screen.
- Show a setup QR on the phone and join an Android or desktop v3 replica with
  it and the passphrase, then the reverse: scan a desktop's setup QR with the
  camera and check that the Setup code field is filled. A wrong passphrase must fail.
  Check the local network permission prompt and that sync stops in the
  background.
- Edit the same login on two devices with sync paused, resume, and resolve
  the conflict on one; the other converges. Change the passphrase on one
  device and unlock another with the new one after it syncs.

## Scanning

The simulator has no camera, so the scan path is tested in parts. The GTK
tests check that `tests/fixtures/linux-setup-qr.png` is what the Linux app
draws for the spec's test vault and that its code joins a new device. The
**ios-qr** job reads that image with Apple's Vision barcode reader on macOS
(`mobile/tests/ios/read-qr.swift`) and requires the exact setup code. The
**js** job's Jest test (`npm -w @keyshoal/mobile test`) feeds the scanned
code to the app's camera callback and checks that it fills the Join form and
reaches `join`, and that a scanned kit QR fills the recovery key.

## Simulator UI test

The **ios-simulator** CI job also builds the app with
`KEYSHOAL_ALLOW_SCREENSHOTS=YES` and runs `mobile/tests/ios/smoke.yaml` with
the Maestro CLI: the version in `mobile/tests/ios/maestro.version`, checked
against `maestro.sha256` and unpacked into the job's `build/` folder
(`mobile/tests/ios/run-smoke.sh`). The flow creates a vault, reads the
recovery key while it is shown and hides it again, passes the save check,
adds a login, edits its password, checks masked Copy and Reveal/Hide in
Previous passwords, rejects a wrong passphrase,
changes the passphrase, and recovers with the recovery key. It verifies that
switching apps does not lock by default, then enables background locking and
checks that a lock closes the kit's share sheet. It finishes by deleting
the vault. Screenshots go to the `keyshoal-ios-evidence` artifact; the kit
appears only with its key hidden, typed text is filtered from the log, and
Maestro's debug output is not kept. On a failure the log ends with the failed
command's type and error message (withheld for commands that type or copy
text) and the exception types in Maestro's own log.

The job starts booting the simulator (`mobile/tests/ios/boot-simulator.sh`)
before it builds anything: a hosted runner's simulator spends 2 to 7 minutes
on its first-boot data migration, and the build covers that time. When the
flow fails before the app launched (the XCTest driver did not start, or the
launch failed), it runs once more.
