# Verification in CI

The **Build and verify** workflow (`.github/workflows/verify.yml`) selects jobs for the files changed on a pull request or a push to `main`. The `changes` job logs that selection. Platform-only changes skip unrelated apps, while shared Rust core or FFI changes select builds across platforms. CI changes and unrecognized paths select the full suite. Ordinary Markdown docs skip builds, except `docs/spec.md`, which is checked by the Rust and independent JavaScript vector tests.

**Temporary mobile CI pause.** Pull requests and pushes to `main` skip `ios-simulator` and both `android-ui` jobs. Automatic CI no longer compiles or archives the unsigned iOS Simulator app, runs its Maestro smoke test, or runs Android emulator smoke, two-emulator sync, screenshot or `FLAG_SECURE` checks. The Android APK builds, iOS JavaScript export, Rust iOS builds and Swift bindings checks still run when selected. The `ios-qr` job keeps the Apple Vision QR check on macOS without booting a simulator.

To run the paused jobs, select **Actions → Build and verify → Run workflow** with target `all`, or run `gh workflow run verify.yml --ref BRANCH -f target=all`. To restore automatic runs, set `changes.outputs.run_mobile_ui` to `${{ true }}` in `verify.yml`.

Artifacts are listed on the run that produced them. The newest passing run may not have rebuilt Linux, so for `keyshoal-dev-update` the correct lookup is the newest passing run **on that branch with an unexpired `keyshoal-linux-x64` artifact**. The PC-local updater may still assume every passing run has it. To get a fresh package without building the other apps, use **Run workflow** with target `linux-gtk` or run `gh workflow run verify.yml --ref BRANCH -f target=linux-gtk`. The default manual target `all` runs every check.

| Job | Runner | What it checks | Evidence artifact |
| --- | --- | --- | --- |
| `rust` | Ubuntu 24.04 | `cargo fmt`, `clippy -D warnings`, `cargo test --workspace` (core, net, FFI, GTK glue, Chrome relay), DNS-SD between two instances, `cargo deny`, Android and Linux builds, the Kotlin bindings | `rust-evidence-linux` |
| `rust-windows` | Windows Server 2025 | `cargo test --workspace`, including the Chrome relay's broker, pipe and ACL tests on real Windows; the MSVC build of the core | `rust-evidence-windows` |
| `rust-apple` | macOS 26 | iOS builds and the Swift bindings | `rust-evidence-apple` |
| `js` | Ubuntu 24.04 | `scripts/check-rust-vectors.mjs` recomputes `docs/spec.md`'s test vectors with `@noble/hashes` and `@noble/ciphers`, independently of the Rust code; the Expo app's JS bundle; the Jest test that a scanned setup or Emergency Kit QR fills its form (`mobile/tests/scan.test.js`) | `js-evidence` |
| `linux-gtk` | Ubuntu 24.04 | Builds the `.deb`, checks its contents, installs it as an upgrade from the old Electron `keyshoal` package, runs the UI, three-replica sync and Chrome autofill tests against the installed app, purges it, then installs it in place of `keyshoal-electron` | `keyshoal-gtk-evidence`, `keyshoal-linux-x64` |
| `windows-winui` | Windows Server 2025 | Builds the ZIP, the C# core and binding tests, the UI Automation tests (`main`, `lock`, `acl`, `sync`, `print`) and Chrome autofill against the packaged app | `keyshoal-winui-evidence`, `keyshoal-winui-x64` |
| `ios-qr` | macOS 26 | Apple Vision reads the Linux-generated setup QR fixture and compares it to the expected code | Job log |
| `ios-simulator` | macOS 26 | The simulator app and its Maestro smoke test (manual only during the pause) | `keyshoal-ios-evidence`, `keyshoal-ios-simulator-arm64` |
| `android` | Ubuntu 24.04 | Builds the release APK and the screenshot-enabled APK used only by the test runners | `keyshoal-android` |
| `android-ui (smoke)` | Ubuntu 24.04 | The smoke test on one emulator and that the shipped APK keeps `FLAG_SECURE` (manual only during the pause) | `keyshoal-android-smoke-evidence` |
| `android-ui (sync)` | Ubuntu 24.04 | The sync test between two emulators, running in parallel with smoke (manual only during the pause) | `keyshoal-android-sync-evidence` |

## Chrome autofill

`tests/gtk/chrome_smoke.mjs` (Linux) and `tests/chrome-smoke-winui.mjs` (Windows) drive the real extension popup in Chrome for Testing with a disposable profile and an HTTPS fixture site on 127.0.0.1. Chrome reaches the app through the packaged relay, `keyshoal-chrome-host`, registered by the packaged installer script. Their screenshots show choosing a login, the filled form with the password masked, a wrong-origin refusal, the unsafe-target and registration-form refusals, a conflict blocking autofill, autofill after resolving it, and refusals after a deletion and while locked. Both then run the shared write flows in `tests/chrome-fixture.mjs` on a second origin: saving a typed login, the toolbar badge, Sign in submitting the remembered form, no submit for a changed form, a two-step sign-in, a generated login on a sign-up form (filled, not submitted), sign-up forms without `autocomplete="new-password"` (offered) and a plain sign-in form (not offered), the in-page icon on a sign-up form (a click the page makes opens nothing, the menu refuses while the page fades it, then generates, saves and fills without submitting, and a menu the page loads itself can do nothing), updating a typed password, a change-password page (filled, not submitted) with the login's password history read back from the app, the duplicate check and the **Let Chrome save logins** setting. The fixture records each form post, so the tests check what was submitted.

The relay's own tests (`crates/keyshoal-chrome-host`) run the built program: on Linux against a stand-in for the app's socket, on Windows as broker and relay together. They cover the framing limits, malformed input, exit codes, timeouts, and the folder, peer and pipe checks. `crates/keyshoal-gtk/src/bridge.rs` also tests the relay against the GTK app's real bridge.

## What the tests do not cover

The UI and sync tests run several app processes with their own vault folders on one runner, with real DNS-SD discovery and TCP. Offline is simulated by pausing sync. This does not verify discovery across separate machines, firewall prompts, access-point isolation, or Wi-Fi between platforms. Screenshots black out recovery keys, setup codes, QR codes and revealed passwords other than the fixed test passwords. See [Linux](linux.md#building-and-testing), [Windows](windows.md#tests), [Android](android.md) and [iOS](ios.md) for each app's tests.
