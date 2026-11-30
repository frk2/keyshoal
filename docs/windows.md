# Windows x64

Keyshoal for Windows (`apps/windows`) is a native app, C# and WinUI 3 on the Rust core. Its CI artifact is `keyshoal-winui-x64`. It replaced an Electron preview, which is removed; the two use different vault formats and do not sync.

## Keyshoal for Windows (WinUI 3)

A portable, unsigned ZIP from **Build and verify** on `main` or a manual run with target `all` (job `windows-winui`, artifact `keyshoal-winui-x64`). Pull requests build and test the app folder without creating the ZIP. The ZIP holds `Keyshoal.exe` with the .NET 10 runtime and the Windows App SDK (self-contained and unpackaged, so nothing to install), `keyshoal_ffi.dll` (the Rust core), and the `chrome` folder with the extension, `keyshoal-chrome-host.exe` and its host manifest `com.keyshoal.desktop.json`. MSIX packaging comes later.

1. Check the ZIP against `SHA256SUMS` with `Get-FileHash`, extract it to a folder in your own profile (such as `%LOCALAPPDATA%\Programs\Keyshoal` or Documents), and run `Keyshoal.exe` as your normal account. The app is not signed yet, so anyone who can write its folder could replace it. Keyshoal shows a warning when an account other than you, Administrators, SYSTEM or TrustedInstaller can change its folder or program files, for example after extracting to `C:\Keyshoal`. It needs Windows 10 2004 (build 19041) or later; the Mica backdrop needs Windows 11.
2. The vault lives in `%LOCALAPPDATA%\Keyshoal` as `keyshoal-v3.vault` and `keyshoal-v3.keys`. Keyshoal creates the folder owned by you with a protected ACL that grants only you and SYSTEM, the rules that `keyshoal-chrome-host.exe --private-directory` and `--check-vault` and `tests/check-windows-vault-acl.ps1` enforce ([spec.md](spec.md#chrome-native-messaging-relay)). It refuses to open a folder that inherits permissions or grants anyone else, and a vault file that grants anyone but you and SYSTEM, and it checks the files again before each unlock. It never changes an existing folder's ACL.
3. To sync, open **Devices** on a device with your vault, choose **Show setup code**, and on this PC choose **Join with a setup code** and enter the code and your passphrase. When Windows asks about network access, allow only private networks.
4. For Chrome, see [Connect Chrome](#connect-chrome) below.

What the app does on Windows:

- **Unlock** asks only for the passphrase, with **Forgot passphrase?** (the Emergency Kit's recovery key, typed or pasted, then a new passphrase; same vault) and **Delete vault from this PC…** (type `delete`).
- **Create** shows the Emergency Kit: 14 groups of 4 characters and a QR code that holds only the recovery key. **Print or save as PDF…** opens Windows printing, where **Microsoft Print to PDF** saves a PDF. Finish stays disabled until two groups the core picks match.
- **Settings** has Change passphrase (it reaches other devices by sync), Rotate recovery key (a new vault and kit; other devices delete and join again), Show Emergency Kit, and Lock now.
- **Copy** puts the value on the clipboard with the formats that keep it out of clipboard history, cloud clipboard and clipboard monitors (`CanIncludeInClipboardHistory` = 0, `CanUploadToCloudClipboard` = 0, `ExcludeClipboardContentFromMonitorProcessing`), and empties the clipboard after 30 seconds, or on lock, if its sequence number shows nothing replaced it. The 30 seconds are wall-clock time, so time asleep counts.
- **Locks** when Windows locks the session by default. Under **Settings → Vault locking**, you can turn that off or opt into locking before sleep or hibernation and after one hour without input in Keyshoal (time asleep counts). For enabled session-lock and sleep messages, the window procedure forgets the keys before returning; only the screen reset is queued. The core stops LAN sync while locked.
- **Secrets stay off the normal clipboard.** The kit's groups and the setup code are plain, non-selectable text, and the recovery-key, setup-code and kit-check boxes block copy and cut and have text prediction off. Use the Copy buttons, which use the private clipboard.
- **On lock**, whatever was showing is emptied and replaced: revealed passwords, the kit, setup codes, and start screens such as Join or Forgot passphrase with what was typed in them. A delete dialog is hidden, and a click that lands after the lock deletes nothing. An open print dialog for the kit is closed and its document becomes a blank "locked" page. A dialog that is still loading can ignore a close, so the close is repeated for 3 seconds; then the `PrintDialog.exe` that opened for this print job is ended. A slow call still running (unlock, create, join, recover, change passphrase, rotate) has its result dropped and the vault locked again, through a lock counter (`LockGate`). A kit whose save check was not finished (a marker file, `keyshoal-kit-unconfirmed`) is shown again with its save check after the next unlock, and a passphrase change that finished after a lock is reported on the unlock screen.
- **One window per vault folder**, keyed by the resolved folder path, so two spellings of one folder cannot open two windows on one vault.
- **Release builds have no test hooks.** `KEYSHOAL_DATA_DIR` picks another vault folder (portable setups and tests); the same ACL rules apply to it.
- **Devices** shows sync status, **Pause sync**/**Resume sync** (stops and starts the LAN transport) and **Sync now** (`lan_sync_now`). The title bar shows the status, such as "Synced · 2 devices".

## Connect Chrome

Each time it starts, Keyshoal registers its relay with Chrome for your account: it points `HKCU\Software\Google\Chrome\NativeMessagingHosts\com.keyshoal.desktop` at `chrome\com.keyshoal.desktop.json` in its own folder (`Keyshoal.Core/ChromeSetup.cs`). That host manifest names `keyshoal-chrome-host.exe` relative to its folder and allows only the extension's fixed ID, `ikoicllklhklhofambnhoemholobnobc`, which the public key (`"key"`) in the extension's manifest sets. It needs no elevation, and after you move the folder the next start points Chrome at the new place. **Settings → Chrome** shows the registration, whether Chrome has reached Keyshoal since it started (with the time of the last request), and until then the one step left:

1. Open `chrome://extensions`, enable **Developer mode**, choose **Load unpacked**, and select the extracted `chrome\extension` folder (**Open extension folder** and **Copy folder path** in Settings help). Do this once per Chrome profile.
2. Open and unlock Keyshoal.
3. Visit the HTTPS site, and open the Keyshoal popup or press **Alt+Shift+K**. Pick the login: it fills and signs in, or **Fill only** lets you review the fields first. On a sign-up page, click the Keyshoal icon in the password field and choose **Generate, save and fill**, or use **Create, save and fill** in the popup: Keyshoal generates and saves a new login, then fills the form. On a change-password page, **Change password** saves a new password and fills the form; the login keeps its last 5 passwords under **Previous passwords**. **Settings > Chrome > Let Chrome save logins** turns this off. **Settings > Your identity** holds your name and email: the popup offers **Fill name and email** on a form for them, and a sign-up page gets your email as the username and its name and email fields filled.

To remove the registration, for example before deleting the folder, run `reg delete HKCU\Software\Google\Chrome\NativeMessagingHosts\com.keyshoal.desktop /f`. A registration left behind does no harm: Chrome reports the helper as missing.

While Keyshoal runs it starts `keyshoal-chrome-host.exe --broker <pid>`, which owns a named pipe only your account can open, in your session only, and answers Chrome's requests with the core's `fill_answer`. Chrome starts the same program as the relay for each message; it checks that the pipe's owner runs as you in your session before it sends anything. Only one Keyshoal window per Windows session can own the Chrome pipe. The relay is a Rust program (`crates/keyshoal-chrome-host`) built with the C runtime linked in, so it needs no Visual C++ redistributable.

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

On Windows x64, from a Visual Studio x64 Developer PowerShell (for `link.exe` and `dumpbin.exe`), with Rust (the version in `rust-toolchain.toml`), the .NET 10 SDK and `uniffi-bindgen-cs` installed:

```powershell
./apps/windows/scripts/build.ps1          # writes dist\keyshoal-winui-x64 and dist\keyshoal-winui-x64.zip
dotnet test apps/windows/tests/Keyshoal.Core.Tests -c Release
cargo test -p keyshoal-chrome-host        # the relay, the broker and the folder checks
```

`build.ps1` builds the relay with `-C target-feature=+crt-static -C control-flow-guard` and fails if `dumpbin` shows it importing a C runtime DLL or missing CFG, ASLR or DEP.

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
- `lock`: verify that session lock is on by default and sleep and inactivity are off. Turn sleep locking on and verify that the Chrome relay sees "locked" before the suspend message returns. After a lock, sensitive screens, dialogs and clipboard contents are reset. Unit tests check the one-hour threshold and preference persistence.
- `acl`: a second window for the same vault folder under another spelling exits; a copy of the app in a folder Users can change shows the folder warning; the folder and files pass `tests/check-windows-vault-acl.ps1` and `keyshoal-chrome-host.exe --private-directory/--check-vault`; with a Users grant on the key file, or an inheriting folder, the app refuses to open.
- `sync`: three replicas join with a setup code and sync over the LAN transport, then a conflict from two paused edits is resolved, a passphrase change reaches the others, and a delete propagates.
- `print`: Windows printing opens for the kit and closes when the vault locks; then the kit is printed to Microsoft Print to PDF when the runner lets the test reach the dialog's Print button.
- `tests/chrome-smoke-winui.mjs`: the Chrome autofill smoke test (its Chrome half is `tests/chrome-fixture.mjs`) with the WinUI app answering through the broker.

Screenshots go to the evidence folder. Every capture goes through `SafeCapture`, which paints over the kit, QR codes, setup codes and recovery-key fields in Keyshoal windows and the print dialog's preview, and saves nothing when it cannot find them; only the fixed test passwords appear.

The Chrome test needs OpenSSL. If it is not on your PATH, set `KEYSHOAL_TEST_OPENSSL` to an OpenSSL executable, such as the one Git for Windows ships. It installs and removes a current-user native host registration, so run it in a disposable Windows account, not next to an installed Keyshoal extension.
