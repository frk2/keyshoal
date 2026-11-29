# iOS build and device tests

The iPhone app is the Expo app in `mobile/` (Expo SDK 58) on the Rust core.
The Expo module `mobile/modules/keyshoal-native` calls `keyshoal-ffi` from
Swift through its UniFFI bindings, with the library linked from a static
XCFramework, and runs nearby sync with Network.framework. Expo Go cannot load
this module. The project includes no signing data or EAS account identifiers.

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
- The vault locks after 5 minutes idle (counting time the app was
  suspended) and whenever the app goes to the background, which includes
  the device locking or sleeping. A lock closes any share or print sheet
  that may show the Emergency Kit and deletes cached kit PDFs.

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
  it and the passphrase, then the reverse. A wrong passphrase must fail.
  Check the local network permission prompt and that sync stops in the
  background.
- Edit the same login on two devices with sync paused, resume, and resolve
  the conflict on one; the other converges. Change the passphrase on one
  device and unlock another with the new one after it syncs.
