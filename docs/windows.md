# Windows x64

There are two Windows builds while the native apps replace Electron:

- **Keyshoal for Windows** (`apps/windows`): the native app, C# + WinUI 3 on the Rust core. Its CI artifact is `keyshoal-winui-x64`.
- **The Electron preview** (`desktop/`), described [below](#electron-preview). It is removed in a later step.

The two use different vault formats and do not sync with each other.

## Keyshoal for Windows (WinUI 3)

A portable, unsigned ZIP from the pull request's **Build and verify** run (job `windows-winui`, artifact `keyshoal-winui-x64`). It holds `Keyshoal.exe` with the .NET 10 runtime and the Windows App SDK (self-contained and unpackaged, so nothing to install), `keyshoal_ffi.dll` (the Rust core), and the `chrome` folder with the extension, `keyshoal-chrome-host.exe` and `install-chrome-host.ps1`. MSIX packaging comes later.

1. Check the ZIP against `SHA256SUMS` with `Get-FileHash`, extract it to a folder in your own profile (such as `%LOCALAPPDATA%\Programs\Keyshoal` or Documents), and run `Keyshoal.exe` as your normal account. The app is not signed yet, so anyone who can write its folder could replace it. Keyshoal shows a warning when an account other than you, Administrators, SYSTEM or TrustedInstaller can change its folder or program files, for example after extracting to `C:\Keyshoal`. It needs Windows 10 2004 (build 19041) or later; the Mica backdrop needs Windows 11.
2. The vault lives in `%LOCALAPPDATA%\Keyshoal` as `keyshoal-v3.vault` and `keyshoal-v3.keys`. Keyshoal creates the folder owned by you with a protected ACL that grants only you and SYSTEM, the rules `desktop/chrome-host-win.c --private-directory` and `--check-vault` and `tests/check-windows-vault-acl.ps1` enforce. It refuses to open a folder that inherits permissions or grants anyone else, and a vault file that grants anyone but you and SYSTEM, and it checks the files again before each unlock. It never changes an existing folder's ACL.
3. To sync, open **Devices** on a device with your vault, choose **Show setup code**, and on this PC choose **Join with a setup code** and enter the code and your passphrase. When Windows asks about network access, allow only private networks.
4. For Chrome, load `chrome\extension` unpacked and run `.\chrome\install-chrome-host.ps1 -ExtensionId YOUR_EXTENSION_ID`, as for the Electron preview below. While Keyshoal runs it starts `keyshoal-chrome-host.exe --broker <pid>` like `desktop/windows.js` did, and answers Chrome's requests with the core's `fill_answer`. Only one Keyshoal window per Windows session can own the Chrome pipe.

What the app does on Windows:

- **Unlock** asks only for the passphrase, with **Forgot passphrase?** (the Emergency Kit's recovery key, typed or pasted, then a new passphrase; same vault) and **Delete vault from this PC…** (type `delete`).
- **Create** shows the Emergency Kit: 14 groups of 4 characters and a QR code that holds only the recovery key. **Print or save as PDF…** opens Windows printing, where **Microsoft Print to PDF** saves a PDF. Finish stays disabled until two groups the core picks match.
- **Settings** has Change passphrase (it reaches other devices by sync), Rotate recovery key (a new vault and kit; other devices delete and join again), Show Emergency Kit, and Lock now.
- **Copy** puts the value on the clipboard with the formats that keep it out of clipboard history, cloud clipboard and clipboard monitors (`CanIncludeInClipboardHistory` = 0, `CanUploadToCloudClipboard` = 0, `ExcludeClipboardContentFromMonitorProcessing`), and empties the clipboard after 30 seconds, or on lock, if its sequence number shows nothing replaced it. The 30 seconds are wall-clock time, so time asleep counts.
- **Locks** after 5 minutes without input in the window (wall-clock time, so time asleep counts), on a session lock (`WM_WTSSESSION_CHANGE`) and before sleep or hibernation (`WM_POWERBROADCAST`/`PBT_APMSUSPEND`, registered for modern standby too). For these two messages the window procedure forgets the keys before it returns, so they are gone before Windows sleeps; only the screen reset is queued. The app keeps the vault state itself and never asks the core for it on the UI thread, where a running KDF would block it. The core stops LAN sync while locked.
- **Secrets stay off the normal clipboard.** The kit's groups and the setup code are plain, non-selectable text, and the recovery-key, setup-code and kit-check boxes block copy and cut and have text prediction off. Use the Copy buttons, which use the private clipboard.
- **On lock**, whatever was showing is emptied and replaced: revealed passwords, the kit, setup codes, and start screens such as Join or Forgot passphrase with what was typed in them. A delete dialog is hidden, and a click that lands after the lock deletes nothing. An open print dialog for the kit is closed and its document becomes a blank "locked" page. A slow call still running (unlock, create, join, recover, change passphrase, rotate) has its result dropped and the vault locked again, through a lock counter (`LockGate`). A kit whose save check was not finished (a marker file, `keyshoal-kit-unconfirmed`) is shown again with its save check after the next unlock, and a passphrase change that finished after a lock is reported on the unlock screen.
- **One window per vault folder**, keyed by the resolved folder path, so two spellings of one folder cannot open two windows on one vault.
- **Release builds have no test hooks.** `KEYSHOAL_DATA_DIR` picks another vault folder (portable setups and tests); the same ACL rules apply to it.
- **Devices** shows sync status, **Pause sync**/**Resume sync** (stops and starts the LAN transport) and **Sync now** (`lan_sync_now`). The title bar shows the status, such as "Synced · 2 devices".

Strings that cross the C# boundary (a revealed password, `fill_answer` replies) are .NET strings, which cannot be wiped; byte buffers the app owns are zeroed after use.

### Bindings: uniffi-bindgen-cs

The binding spike chose NordSecurity's [`uniffi-bindgen-cs`](https://github.com/NordSecurity/uniffi-bindgen-cs) v0.12.0+v0.32.0, which matches the core's UniFFI 0.32.2. It generates one C# file from `keyshoal_ffi.dll` with every call, record, enum and error of `crates/keyshoal-ffi/src/lib.rs`. No C API or csbindgen fallback was needed. The spike checked that the bindings compile and run create, lock, wrong passphrase, unlock, save, list, reveal, search, recover, change passphrase, rotate, delete, setup code and join, a two-device sync with a conflict and its resolution, and `fill_answer` (`apps/windows/tests/Keyshoal.Core.Tests`). CI runs those tests on `windows-2025` against the `x86_64-pc-windows-msvc` DLL built with `--features lan`; they also run on Linux against `libkeyshoal_ffi.so`.

The generated file is committed as `apps/windows/src/Keyshoal.Core/Generated/keyshoal_ffi.cs`, with options in `apps/windows/uniffi.toml` (namespace `Keyshoal.Ffi`, public types). Its records are then made `partial`, so `Keyshoal.Core/Redaction.cs` can keep the recovery key and passwords out of their `ToString`. `apps/windows/scripts/build.ps1` regenerates the file from the DLL, applies the same step, and fails if the committed copy differs. To regenerate after an API change:

```sh
cargo install uniffi-bindgen-cs --git https://github.com/NordSecurity/uniffi-bindgen-cs --tag v0.12.0+v0.32.0 --locked
cargo build --release -p keyshoal-ffi --features lan    # add --target x86_64-pc-windows-msvc on Windows
uniffi-bindgen-cs --library target/release/libkeyshoal_ffi.so --config apps/windows/uniffi.toml \
  --no-format --out-dir apps/windows/src/Keyshoal.Core/Generated   # keyshoal_ffi.dll on Windows
sed -i -E 's/^public record (\w+) \(/public partial record \1 (/' apps/windows/src/Keyshoal.Core/Generated/keyshoal_ffi.cs
```

### Build

On Windows x64, from a Visual Studio x64 Developer PowerShell (for `cl.exe`), with Rust (the version in `rust-toolchain.toml`), the .NET 10 SDK and `uniffi-bindgen-cs` installed:

```powershell
./apps/windows/scripts/build.ps1          # writes dist\keyshoal-winui-x64 and dist\keyshoal-winui-x64.zip
dotnet test apps/windows/tests/Keyshoal.Core.Tests -c Release
```

The UI is written in C# without `.xaml` files: `App` merges `XamlControlsResources` and implements `IXamlMetadataProvider` with the controls' provider, which is what the XAML compiler would generate. WinUI's XAML compiler runs only on Windows, so this lets the app compile on Linux too. `apps/windows/scripts/check-compile.sh` type-checks it there; packaging and every test still run on Windows.

### Tests

```powershell
dotnet build apps/windows/tests/Keyshoal.UiTests -c Release
dotnet apps/windows/tests/Keyshoal.UiTests/bin/Release/net10.0-windows/Keyshoal.UiTests.dll `
  -app <extracted ZIP>\keyshoal-winui-x64\Keyshoal.exe -evidence build\winui-evidence [main lock acl sync print]
npm ci; npm exec -- playwright install chromium
$env:KEYSHOAL_TEST_PACKAGE = '<extracted ZIP>\keyshoal-winui-x64\Keyshoal.exe'
$env:KEYSHOAL_TEST_DRIVER = 'apps\windows\tests\Keyshoal.UiTests\bin\Release\net10.0-windows\Keyshoal.UiTests.dll'
node tests/chrome-smoke-winui.mjs
```

The UI tests drive the packaged app through UI Automation with FlaUI, each app with its own vault folder:

- `main`: create, the kit and its save check, add/edit/delete logins, reveal, search, copy (history and cloud formats, cleared after 30 s, a changed clipboard left alone), lock and a wrong passphrase, forgot passphrase, change passphrase, Show Emergency Kit, rotate the recovery key, delete the vault.
- `lock`: lock after the real 5 idle minutes, and on session-lock and suspend messages. After a lock: the revealed password leaves the UI and the copied one leaves the clipboard; Join and Forgot passphrase screens are reset; the delete dialog closes without deleting; an unchecked kit returns after unlock. After a suspend message sent synchronously, the Chrome relay already gets "locked" from the core.
- `acl`: a second window for the same vault folder under another spelling exits; a copy of the app in a folder Users can change shows the folder warning; the folder and files pass `tests/check-windows-vault-acl.ps1` and `keyshoal-chrome-host.exe --private-directory/--check-vault`; with a Users grant on the key file, or an inheriting folder, the app refuses to open.
- `sync`: three replicas join with a setup code and sync over the LAN transport, then a conflict from two paused edits is resolved, a passphrase change reaches the others, and a delete propagates.
- `print`: Windows printing opens for the kit and closes when the vault locks; then the kit is printed to Microsoft Print to PDF when the runner lets the test reach the dialog's Print button.
- `tests/chrome-smoke-winui.mjs`: the Chrome autofill smoke test (its Chrome half is `tests/chrome-fixture.mjs`, shared with the Electron test) with the WinUI app answering through the broker.

Screenshots go to the evidence folder. Every capture goes through `SafeCapture`, which paints over the kit, QR codes, setup codes and recovery-key fields in Keyshoal windows and the print dialog's preview, and saves nothing when it cannot find them; only the fixed test passwords appear.

## Electron preview

Use the Windows x64 artifact from the current pull request’s **Build and verify** run. It is a portable, unsigned ZIP containing the desktop app, Chrome extension, Windows native messaging relay, and registration script. You do not need to provide a Windows machine to produce it. GitHub Actions provisions the `windows-2025` runner declared in `.github/workflows/verify.yml`.

### Install

1. Download the artifact, verify the SHA-256 of the nested `keyshoal-win32-x64.zip` against `SHA256SUMS` with PowerShell's `Get-FileHash`, and extract the entire ZIP to a folder you own. Keep the adjacent DLLs, `resources` and `chrome` folders in place.
2. Run `keyshoal.exe` as your normal account. The app stores its encrypted journal in `%LOCALAPPDATA%\Keyshoal\logins.vault` and this device’s key file in `logins.keys` beside it. Its directory has a protected current-user and SYSTEM ACL. Let Keyshoal create it on first launch before restoring a backup. Do not run Keyshoal or Chrome as administrator for everyday use.
3. To sync, create or join a vault with a setup code from any replica. When Windows asks about network access, choose only the private network you intend to use. No global firewall rule or cloud account is needed.

### Connect Chrome

1. Open `chrome://extensions`, enable **Developer mode**, choose **Load unpacked**, and select the extracted `chrome\extension` folder. Copy the exact extension ID displayed there.
2. In PowerShell, from the extracted application directory, run:

   ```powershell
   .\chrome\install-chrome-host.ps1 -ExtensionId YOUR_EXTENSION_ID
   ```

   This registers the executable for that extension ID under your current user’s Chrome Native Messaging registry key. It does not require elevation. Run the same script with `-Uninstall` to remove the registration. Re-run it with the current extension ID if you move the extracted folder.
3. Open and unlock Keyshoal, visit the corresponding HTTPS site, and invoke the Keyshoal popup or press **Alt+Shift+K**. Pick the matching login and review the fields before submitting.

The current Windows build is an unsigned preview and is not listed in the Chrome Web Store. Windows may display an unsigned-app prompt. Verify the file’s source and checksum before running it.

### Build or reproduce checks

On Windows x64, use a Visual Studio x64 Developer PowerShell with the C++ build tools and Windows SDK installed, plus Node 22.22 or newer.

```powershell
npm ci
npm exec -- install-electron
npm run package:windows
npm exec -- playwright install chromium
$env:KEYSHOAL_TEST_PACKAGE = 'dist/keyshoal-win32-x64/keyshoal.exe'
$env:KEYSHOAL_EVIDENCE = 'build/windows-evidence'
$env:KEYSHOAL_TEST_POWERSHELL = 'pwsh.exe'
node tests/desktop-smoke.mjs
node tests/chrome-smoke.mjs
node tests/peer-smoke.mjs
node tests/check-evidence.mjs
node tests/windows-package-smoke.mjs dist/keyshoal-win32-x64/keyshoal.exe
```

Use a clean evidence directory for each run. The Chrome test needs OpenSSL. If it is not on your PATH, set `KEYSHOAL_TEST_OPENSSL` to the path of your OpenSSL executable, such as the one shipped by Git for Windows.

The tests use synthetic vaults and a disposable browser profile. The Chrome test installs and removes the current-user test registration, so run it in a disposable Windows account and not against an existing installed Keyshoal extension. Windows CI uses the packaged executable and its bundled extension, tests the vault ACL and hardened startup, and exercises three real Bonjour peers on the runner. See [verification coverage](verification.md) for the screenshot inventory and the limits of testing within one VM.
