# Verification

Run quick builds and focused tests locally for the platforms a pull request affects. Include the results in the pull request. Keep commit messages and pull request titles free of CI skip tags. Let any required lightweight GitHub checks run.

## Manual GitHub builds

**Build and verify** (`.github/workflows/verify.yml`) starts only by hand. Pull requests and pushes to `main` start no builds, so there's no workflow run to wait for before merging.

For a manual build, choose **Actions → Build and verify → Run workflow**, select the branch and choose a target.

- **`all`** (default) runs every job below, including the iOS Simulator and Android emulator tests.
- **`linux-gtk`** builds and tests just the Linux package.

Both targets run the `changes` job first. It tests the job selector and Linux dev updater, then selects jobs by target. Each run lists its artifacts. The [Linux dev updater](linux.md#try-a-linux-ci-build-without-replacing-the-installed-package) can use either target's package once `linux-gtk` succeeds, even if another job fails or is still running.

| Job | Runner | What it checks | Evidence artifact |
| --- | --- | --- | --- |
| `rust` | Ubuntu 24.04 | `cargo fmt`, `clippy -D warnings`, `cargo test --workspace` (core, net, FFI, GTK glue, Chrome relay), DNS-SD between two instances, `cargo deny`, Linux FFI builds, an Android cross-build and Kotlin binding tests. | `rust-evidence-linux` |
| `rust-windows` | Windows Server 2025 | `cargo test --workspace`, including the Chrome relay's broker, pipe and ACL tests on real Windows, and an MSVC build of the core | `rust-evidence-windows` |
| `rust-apple` | macOS 26 | iOS device and simulator-target Rust libraries and Swift binding tests, without booting a simulator | `rust-evidence-apple` |
| `js` | Ubuntu 24.04 | `scripts/check-rust-vectors.mjs` independently recomputes `docs/spec.md`'s test vectors, Expo exports the iOS JS bundle, and Jest checks that a scanned setup or Emergency Kit QR fills its form. | `js-evidence` |
| `linux-gtk` | Ubuntu 24.04 | Tests the installed GTK app, LAN sync and Chrome autofill. Checks the `.deb` contents, both Electron upgrade paths, package removal and system-wide Chrome registration. | `keyshoal-gtk-evidence`, plus `keyshoal-linux-x64` |
| `windows-winui` | Windows Server 2025 | Checks the C# core and bindings, UI Automation (`main`, `lock`, `acl`, `sync`, `print`) and Chrome autofill using the extracted ZIP. | `keyshoal-winui-evidence`, plus `keyshoal-winui-x64` |
| `ios-qr` | macOS 26 | Apple Vision reads the Linux-generated setup QR fixture and compares it to the expected code. | Job log |
| `ios-simulator` | macOS 26 | The simulator app and its Maestro smoke test | `keyshoal-ios-evidence`, `keyshoal-ios-simulator-arm64` |
| `android` | Ubuntu 24.04 | Links the Rust core on both ABIs and generates the Kotlin bindings. Builds the release APK and the screenshot-enabled APK used by the test runners. | `keyshoal-android` |
| `android-ui (smoke)` | Ubuntu 24.04 | The smoke test on one emulator and that the shipped APK keeps `FLAG_SECURE` | `keyshoal-android-smoke-evidence` |
| `android-ui (sync)` | Ubuntu 24.04 | The sync test between two emulators, running in parallel with smoke | `keyshoal-android-sync-evidence` |

## Chrome autofill

`tests/gtk/chrome_smoke.mjs` (Linux) and `tests/chrome-smoke-winui.mjs` (Windows) drive the real extension popup in Chrome for Testing with a disposable profile and an HTTPS fixture site on 127.0.0.1. Chrome reaches the app through `keyshoal-chrome-host`. On Linux the packaged build checks the system registrations that the `.deb` installs. On Windows the app registers the relay from its own folder. Their screenshots show choosing a login, the filled form with the password masked, a wrong-origin refusal, the unsafe-target and registration-form refusals, a conflict blocking autofill, autofill after resolving it, and refusals after a deletion and while locked. Both then run the shared write flows in `tests/chrome-fixture.mjs` on a second origin: saving a typed login, the toolbar badge, Sign in submitting the remembered form, no submit for a changed form, a two-step sign-in, a generated login on a sign-up form (filled, not submitted), sign-up forms without `autocomplete="new-password"` (offered) and a plain sign-in form (not offered), the in-page icon on a sign-up form (a click the page makes opens nothing, the menu refuses while the page fades it, then generates, saves and fills without submitting, and a menu the page loads itself can do nothing), updating a typed password, a change-password page (filled, not submitted) with the login's password history read back from the app, the duplicate check and the **Let Chrome save logins** setting. The fixture records each form post, so the tests check what was submitted.

The relay's own tests (`crates/keyshoal-chrome-host`) run the built program: on Linux against a stand-in for the app's socket, on Windows as broker and relay together. They cover the framing limits, malformed input, exit codes, timeouts, and the folder, peer and pipe checks. `crates/keyshoal-gtk/src/bridge.rs` also tests the relay against the GTK app's real bridge.

## What the tests do not cover

The UI and sync tests run several app processes with their own vault folders on one runner, with real DNS-SD discovery and TCP. Offline is simulated by pausing sync. This does not verify discovery across separate machines, firewall prompts, access-point isolation, or Wi-Fi between platforms. Screenshots black out recovery keys, setup codes, QR codes and revealed passwords other than the fixed test passwords. See [Linux](linux.md#building-and-testing), [Windows](windows.md#tests), [Android](android.md) and [iOS](ios.md) for each app's tests.
