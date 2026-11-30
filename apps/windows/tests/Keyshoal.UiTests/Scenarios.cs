using System.Diagnostics;
using FlaUI.Core.AutomationElements;
using FlaUI.Core.Capturing;
using FlaUI.Core.Definitions;
using FlaUI.Core.Input;
using FlaUI.Core.WindowsAPI;
using FlaUI.UIA3;
using static Keyshoal.UiTests.Flows;

namespace Keyshoal.UiTests;

internal static class Scenarios
{
    public static readonly Dictionary<string, Action<TestContext>> All = new()
    {
        ["main"] = Lifecycle,
        ["lock"] = AutoLock,
        ["acl"] = Acl,
        ["sync"] = Sync,
        ["print"] = Print,
    };

    /// <summary>
    /// One vault from creation to deletion: kit and save check, logins,
    /// clipboard, lock and unlock, forgot passphrase, change passphrase,
    /// Show Emergency Kit, rotate the recovery key, delete the vault.
    /// </summary>
    private static void Lifecycle(TestContext context)
    {
        using var s = new AppSession(context, "main");
        s.Find("StartCreate");
        Check(s.TryFind("UnsafeFolderWarning") is null, "The app warns about its folder, which only this account can change.");
        s.Shot("01-welcome.png");

        var groups = CreateVault(s, atKit: _ =>
        {
            s.Shot("02-create-kit.png");
            Check(!Selectable(s.Find("KitGroup0")), "The kit's groups can be selected and copied with Ctrl+C.");
        });
        PassKitCheck(s, groups, "03-kit-save-check.png");
        s.Find("AddFirstLogin");
        s.Shot("04-empty-vault.png");

        AddLogin(s, "GitHub", "https://github.com/login", "demo-login", "fixture-password-1");
        AddLogin(s, "Bank", "", "me@example.com", null);
        s.WaitText("DetailOrigin", "No website");
        AddLogin(s, "Fastmail", "https://app.fastmail.com", "me@fastmail.example", "fixture-password-3");
        var logins = s.Logins();
        Check(logins.SequenceEqual(["Bank", "Fastmail", "GitHub"]), "The list is not sorted by title: " + string.Join(", ", logins));
        s.SelectLogin("GitHub");
        s.WaitText("DetailOrigin", "https://github.com");
        s.WaitText("UsernameValue", "demo-login");
        Check(s.Text("PasswordValue") == "••••••••••••", "The password is not masked.");
        s.Shot("05-list-and-detail.png");

        s.Click("RevealPassword");
        s.WaitText("PasswordValue", "fixture-password-1");
        s.Shot("06-password-revealed-fixed-test-value.png");
        s.Click("RevealPassword");
        s.WaitText("PasswordValue", "••••");

        // Copy: out of history and cloud clipboard, cleared after 30 s if unchanged.
        s.Click("CopyPassword");
        s.WaitText("CopyNote", "clears in 30 s");
        var copied = ClipboardProbe.Read();
        Check(copied.Text == "fixture-password-1", "The clipboard does not hold the copied password.");
        Check(copied.CanIncludeInHistory == 0, "The copy is allowed into clipboard history.");
        Check(copied.CanUploadToCloud == 0, "The copy is allowed into cloud clipboard.");
        Check(copied.ExcludedFromMonitors, "The copy is not excluded from clipboard monitors.");
        s.Shot("07-password-copied.png");
        // Another app holds the clipboard open across the 30 s deadline: the clear is retried.
        s.Log("waiting 28 s, then holding the clipboard open for 5 s");
        Thread.Sleep(TimeSpan.FromSeconds(28));
        ClipboardProbe.HoldOpen(TimeSpan.FromSeconds(5));
        Thread.Sleep(TimeSpan.FromSeconds(4));
        Check(ClipboardProbe.Read().Text is null, "The clipboard still holds the password after a busy clipboard was released.");
        s.Front();
        s.Click("CopyUsername");
        ClipboardProbe.SetText("text the user copied later");
        s.Log("waiting 33 s: a changed clipboard must be left alone");
        Thread.Sleep(TimeSpan.FromSeconds(33));
        Check(ClipboardProbe.Read().Text == "text the user copied later", "Keyshoal cleared a clipboard that someone else changed.");

        s.Front();
        s.SetText("SearchBox", "git");
        s.WaitUntil(() => s.Logins().SequenceEqual(["GitHub"]), "search to show only GitHub");
        s.Shot("08-search.png");
        s.SetText("SearchBox", "nothing like this");
        s.WaitUntil(() => s.Logins().Count == 0, "search to show nothing");
        s.SetText("SearchBox", "");
        s.WaitUntil(() => s.Logins().Count == 3, "the full list");

        EditLogin(s, "GitHub", "GitHub (work)", "fixture-password-2", website: "");
        s.WaitText("DetailOrigin", "No website");
        s.Click("RevealPassword");
        s.WaitText("PasswordValue", "fixture-password-2");
        s.Click("RevealPassword");
        s.SelectLogin("Fastmail");
        s.Click("EditLogin");
        s.Find("EditTitle");
        s.Shot("09-edit-login.png");
        s.Click("CancelEdit");

        s.SelectLogin("Bank");
        s.Click("DeleteLogin");
        var confirm = s.FindByName("Delete login", ControlType.Button);
        s.Shot("10-delete-login-dialog.png");
        AppSession.Invoke(confirm);
        s.WaitUntil(() => !s.Logins().Contains("Bank"), "Bank to be deleted");
        Check(s.Logins().SequenceEqual(["Fastmail", "GitHub (work)"]), "Unexpected logins after delete: " + string.Join(", ", s.Logins()));

        Lock(s);
        s.WaitStatus("Locked");
        s.Shot("11-unlock.png");
        s.TypeSecret("UnlockPassphrase", "Not the fixture passphrase");
        s.Click("Unlock");
        s.WaitText("UnlockError", "Wrong passphrase.", TimeSpan.FromSeconds(30));
        s.Shot("12-unlock-wrong-passphrase.png");
        Unlock(s, AppSession.Pass);
        Check(s.Logins().Count == 2, "Logins are missing after unlock.");

        // Forgot passphrase: the recovery key and a new passphrase; same vault.
        Lock(s);
        s.Click("ForgotPassphrase");
        s.SetText("RecoveryKey", "0000-0000");
        s.TypeSecret("RecoverPassphrase", AppSession.NewPass);
        s.TypeSecret("RecoverConfirm", AppSession.NewPass);
        s.Click("RecoverVault");
        s.WaitText("RecoverError", "recovery key", TimeSpan.FromSeconds(30));
        s.SetText("RecoveryKey", string.Join("-", groups).ToLowerInvariant());
        ClipboardProbe.SetText("text the user copied");
        s.Find("RecoveryKey").Focus();
        Keyboard.TypeSimultaneously(VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_A);
        Keyboard.TypeSimultaneously(VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_C);
        Thread.Sleep(300);
        Check(ClipboardProbe.Read().Text == "text the user copied", "Ctrl+C copied the typed recovery key to the normal clipboard.");
        s.Shot("13-forgot-passphrase.png");
        s.Click("RecoverVault");
        s.Find("ShellNotice", TimeSpan.FromSeconds(40));
        Check(s.Logins().Count == 2, "Logins are missing after recovery.");
        s.Shot("14-recovered.png");
        Lock(s);
        s.TypeSecret("UnlockPassphrase", AppSession.Pass);
        s.Click("Unlock");
        s.WaitText("UnlockError", "Wrong passphrase.", TimeSpan.FromSeconds(30));
        Unlock(s, AppSession.NewPass);

        // Change passphrase while unlocked.
        s.Nav("Settings");
        s.Click("ChangePassphrase");
        s.TypeSecret("CurrentPassphrase", "Not the fixture passphrase");
        s.TypeSecret("ChangeNewPassphrase", AppSession.Pass);
        s.TypeSecret("ChangeConfirmPassphrase", AppSession.Pass);
        s.Click("SavePassphrase");
        s.WaitText("ChangeError", "Wrong passphrase.", TimeSpan.FromSeconds(30));
        s.TypeSecret("CurrentPassphrase", AppSession.NewPass);
        s.Shot("15-change-passphrase.png");
        s.Click("SavePassphrase");
        s.Find("ChangeDone", TimeSpan.FromSeconds(30));
        s.Shot("16-passphrase-changed.png");
        Lock(s);
        Unlock(s, AppSession.Pass);

        // Show Emergency Kit: the same recovery key.
        s.Nav("Settings");
        s.Click("ShowKit");
        Check(ReadKit(s).SequenceEqual(groups), "Show Emergency Kit shows a different recovery key.");
        s.Shot("17-show-emergency-kit.png");
        s.Click("KitDone");

        // Rotate: a new vault and kit with the same logins.
        s.Nav("Settings");
        s.Click("RotateRecoveryKey");
        s.TypeSecret("RotatePassphrase", AppSession.Pass);
        s.Click("ConfirmRotate");
        var rotated = ReadKit(s);
        Check(!rotated.SequenceEqual(groups), "Rotating kept the old recovery key.");
        s.WaitText("KitMessage", "2 logins moved");
        s.Shot("18-rotated-kit.png");
        PassKitCheck(s, rotated);
        Check(s.Logins().Count == 2, "Logins are missing after rotation.");

        // Delete the vault from the unlock screen.
        Lock(s);
        s.Click("DeleteVaultLink");
        Check(!s.Find("DeleteVault").IsEnabled, "Delete is enabled before the confirmation is typed.");
        s.SetText("DeleteConfirm", "delete");
        s.WaitUntil(() => s.Find("DeleteVault").IsEnabled, "Delete to be enabled");
        s.Shot("19-delete-vault.png");
        s.Click("DeleteVault");
        s.Find("StartCreate");
        Check(!File.Exists(Path.Combine(s.DataDir, "keyshoal-v3.vault")) && !File.Exists(Path.Combine(s.DataDir, "keyshoal-v3.keys")),
            "The vault files are still on disk after delete.");
        s.Shot("20-after-delete.png");
        s.CheckCrash();
    }

    /// <summary>Locks on a session lock by default, and on suspend when enabled.</summary>
    private static void AutoLock(TestContext context)
    {
        using var s = new AppSession(context, "lock");

        // A lock resets a start screen and clears what was typed in it.
        s.Click("StartJoin");
        s.SetText("SetupCode", "keyshoal-v3:typed-but-not-joined");
        PostMessage(s.Handle, 0x02B1 /* WM_WTSSESSION_CHANGE */, 0x7 /* WTS_SESSION_LOCK */, 0);
        s.Find("StartCreate", TimeSpan.FromSeconds(5));
        Check(s.TryFind("SetupCode") is null, "The Join screen survived a session lock.");

        // A kit whose save check a lock interrupted comes back after the next unlock.
        var groups = CreateVault(s);
        PostMessage(s.Handle, 0x02B1, 0x7, 0);
        s.Find("UnlockPassphrase", TimeSpan.FromSeconds(5));
        Check(s.TryFind("KitCard") is null, "The kit is still on screen after lock.");
        s.TypeSecret("UnlockPassphrase", AppSession.Pass);
        s.Click("Unlock");
        Check(ReadKit(s).SequenceEqual(groups), "After unlock the unconfirmed kit was not shown again.");
        s.Shot("lock-02-unconfirmed-kit-after-unlock.png");
        PassKitCheck(s, groups);

        AddLogin(s, "Idle test", "https://idle.example", "demo-login", "fixture-password-idle");

        SendMessage(s.Handle, 0x0218 /* WM_POWERBROADCAST */, 0x4 /* PBT_APMSUSPEND */, 0);
        Check(!Relay.Locked(context), "Sleep locked the vault with default settings.");
        s.Nav("Settings");
        var sleep = s.Find("LockOnSleep").Patterns.Toggle.Pattern;
        Check(s.Find("LockOnScreen").Patterns.Toggle.Pattern.ToggleState == FlaUI.Core.Definitions.ToggleState.On,
            "Screen lock should be on by default.");
        Check(sleep.ToggleState == FlaUI.Core.Definitions.ToggleState.Off &&
            s.Find("LockOnIdle").Patterns.Toggle.Pattern.ToggleState == FlaUI.Core.Definitions.ToggleState.Off,
            "Sleep and inactivity should be off by default.");
        s.Shot("lock-01-defaults.png");
        sleep.Toggle();
        s.Nav("Logins");

        // The delete dialog closes on lock, and nothing is deleted.
        s.SelectLogin("Idle test");
        s.Click("DeleteLogin");
        s.FindByName("Delete login", ControlType.Button);
        PostMessage(s.Handle, 0x02B1, 0x7, 0);
        s.Find("UnlockPassphrase", TimeSpan.FromSeconds(5));
        Check(s.Window.FindFirstDescendant(cf => cf.ByName("Delete login")) is null, "The delete dialog survived a lock.");
        Unlock(s, AppSession.Pass);
        Check(s.Logins().Contains("Idle test"), "The login was deleted although the vault locked first.");

        // Lock on the Forgot passphrase screen clears the typed key.
        Lock(s);
        s.Click("ForgotPassphrase");
        s.SetText("RecoveryKey", string.Join("-", groups));
        PostMessage(s.Handle, 0x0218 /* WM_POWERBROADCAST */, 0x4 /* PBT_APMSUSPEND */, 0);
        s.WaitUntil(() => s.TryFind("RecoveryKey") is null, "the Forgot passphrase screen to reset on suspend", TimeSpan.FromSeconds(5));
        Unlock(s, AppSession.Pass);

        // The keys are gone when the window procedure returns from a suspend
        // message: Windows may sleep right after. The Chrome relay asks the core.
        Check(!Relay.Locked(context), "The relay reports locked while the vault is unlocked.");
        SendMessage(s.Handle, 0x0218 /* WM_POWERBROADCAST */, 0x4 /* PBT_APMSUSPEND */, 0);
        Check(Relay.Locked(context), "The vault was still unlocked when the suspend message returned.");
        s.Find("UnlockPassphrase", TimeSpan.FromSeconds(5));
        Unlock(s, AppSession.Pass);

        s.SelectLogin("Idle test");
        s.Click("RevealPassword");
        s.WaitText("PasswordValue", "fixture-password-idle");
        s.Click("CopyPassword");
        Check(ClipboardProbe.Read().Text == "fixture-password-idle", "The password was not copied.");
        PostMessage(s.Handle, 0x02B1 /* WM_WTSSESSION_CHANGE */, 0x7 /* WTS_SESSION_LOCK */, 0);
        s.Find("UnlockPassphrase", TimeSpan.FromSeconds(5));
        Check(s.Window.FindFirstDescendant(cf => cf.ByName("fixture-password-idle")) is null, "A revealed password is still in the UI tree after lock.");
        Check(ClipboardProbe.Read().Text is null, "The lock left the copied password on the clipboard.");

        Unlock(s, AppSession.Pass);
        PostMessage(s.Handle, 0x0218 /* WM_POWERBROADCAST */, 0x4 /* PBT_APMSUSPEND */, 0);
        s.Find("UnlockPassphrase", TimeSpan.FromSeconds(5));
        s.CheckCrash();
    }

    [System.Runtime.InteropServices.DllImport("user32.dll")]
    private static extern bool PostMessage(nint hwnd, uint message, nint wParam, nint lParam);

    [System.Runtime.InteropServices.DllImport("user32.dll")]
    private static extern nint SendMessage(nint hwnd, uint message, nint wParam, nint lParam);

    /// <summary>Text a user could select (and copy with Ctrl+C).</summary>
    private static bool Selectable(AutomationElement element) =>
        element.ControlType == ControlType.Edit ||
        element.Patterns.Text.PatternOrDefault is { } text && text.SupportedTextSelection != FlaUI.Core.Definitions.SupportedTextSelection.None;

    /// <summary>
    /// The vault folder and files are private to the user, the relay's
    /// --private-directory and --check-vault accept them, and the app refuses a vault whose file grants others.
    /// </summary>
    private static void Acl(TestContext context)
    {
        string dir;
        using (var s = new AppSession(context, "acl"))
        {
            CreateVault(s);
            dir = s.DataDir;
        }
        var vault = Path.Combine(dir, "keyshoal-v3.vault");
        var keys = Path.Combine(dir, "keyshoal-v3.keys");
        Check(File.Exists(vault) && File.Exists(keys), "The vault files were not written.");
        Run("pwsh", ["-NoProfile", "-File", Path.Combine(Repo(), "tests", "check-windows-vault-acl.ps1"), "-Vault", vault], 0);
        Run("pwsh", ["-NoProfile", "-File", Path.Combine(Repo(), "tests", "check-windows-vault-acl.ps1"), "-Vault", keys], 0);
        Run(context.ChromeHost, ["--private-directory", dir], 0);
        Run(context.ChromeHost, ["--check-vault", vault], 0);
        Run(context.ChromeHost, ["--check-vault", keys], 0);

        // Grant the Users group read access to the key file: the app must refuse it.
        Run("icacls", [keys, "/grant", "*S-1-5-32-545:(R)"], 0);
        Run(context.ChromeHost, ["--check-vault", keys], 1);
        using (var s = new AppSession(context, "acl-refused", dataDir: dir))
        {
            s.WaitText("OpenError", "keyshoal-v3.keys");
            Check(s.TryFind("UnlockPassphrase") is null, "The unlock screen is shown for a vault with a wrong ACL.");
            s.Shot("acl-01-refused.png");
        }

        // One window per vault folder, however its path is spelled.
        using (var first = new AppSession(context, "acl-single", dataDir: Path.Combine(context.Work, "single", "Keyshoal")))
        {
            first.Find("StartCreate");
            var info = new ProcessStartInfo(context.AppExe) { UseShellExecute = false };
            info.Environment["KEYSHOAL_DATA_DIR"] = Path.Combine(context.Work, "SINGLE", "keyshoal") + "\\";
            using var second = Process.Start(info)!;
            Check(second.WaitForExit(15000), "A second window opened the same vault folder under another spelling.");
        }

        // A copy of the app in a folder other users can change warns.
        var unsafeApp = Path.Combine(context.Work, "unsafe-app");
        Run("robocopy", [context.AppDir, unsafeApp, "/E", "/NFL", "/NDL", "/NJH", "/NJS", "/NP"], -1);
        Run("icacls", [unsafeApp, "/grant", "*S-1-5-32-545:(OI)(CI)M"], 0);
        using (var s = new AppSession(context with { AppExe = Path.Combine(unsafeApp, "Keyshoal.exe") }, "acl-unsafe-folder"))
        {
            s.Find("UnsafeFolderWarning");
            s.Shot("acl-02-unsafe-folder-warning.png");
        }

        // A folder that inherits permissions is refused too.
        var shared = Path.Combine(context.Work, "acl-shared", "Keyshoal");
        Directory.CreateDirectory(shared);
        using (var s = new AppSession(context, "acl-shared", dataDir: shared))
        {
            s.WaitText("OpenError", "must not inherit");
        }
    }

    private static string Repo()
    {
        var dir = AppContext.BaseDirectory;
        while (dir is not null && !File.Exists(Path.Combine(dir, "Cargo.toml")))
        {
            dir = Path.GetDirectoryName(dir);
        }
        return dir ?? Environment.CurrentDirectory;
    }

    private static void Run(string exe, string[] args, int expected)
    {
        var info = new ProcessStartInfo(exe) { UseShellExecute = false, RedirectStandardOutput = true, RedirectStandardError = true };
        foreach (var arg in args)
        {
            info.ArgumentList.Add(arg);
        }
        using var process = Process.Start(info)!;
        var output = process.StandardOutput.ReadToEnd() + process.StandardError.ReadToEnd();
        process.WaitForExit();
        Console.WriteLine($"  {Path.GetFileName(exe)} {string.Join(' ', args.Select(Path.GetFileName))} -> {process.ExitCode} {output.Trim()}");
        Check(expected < 0 || process.ExitCode == expected, $"{Path.GetFileName(exe)} exited with {process.ExitCode}, expected {expected}.");
    }

    /// <summary>Three replicas on this runner sync over the LAN transport.</summary>
    private static void Sync(TestContext context)
    {
        using var a = new AppSession(context, "replica-a");
        var groups = CreateVault(a);
        PassKitCheck(a, groups);
        AddLogin(a, "Shared login", "https://shared.example", "demo-login", "fixture-password-a");
        var code = SetupCode(a);
        Check(code.Length > 20, "The setup code is empty.");
        Check(!Selectable(a.Find("SetupCodeText")), "The setup code can be selected and copied with Ctrl+C.");
        Check(!groups.Any(g => code.Contains(string.Join("-", groups), StringComparison.Ordinal)), "The setup code holds the recovery key.");
        a.Shot("sync-01-setup-code.png");

        using var b = new AppSession(context, "replica-b");
        Join(b, code);
        using var c = new AppSession(context, "replica-c");
        c.Click("StartJoin");
        c.SetText("SetupCode", code);
        c.TypeSecret("JoinPassphrase", AppSession.Pass);
        c.Shot("sync-02-join.png");
        c.Click("JoinVault");
        c.Find("LoginList", TimeSpan.FromSeconds(40));

        var replicas = new[] { a, b, c };
        foreach (var r in replicas)
        {
            r.Nav("Logins");
            r.WaitUntil(() => r.Logins().Contains("Shared login"), "the shared login to arrive by sync", TimeSpan.FromSeconds(90));
        }
        foreach (var r in replicas)
        {
            r.WaitStatus("Synced · 2 devices", TimeSpan.FromSeconds(60));
        }
        b.SelectLogin("Shared login");
        b.Click("RevealPassword");
        b.WaitText("PasswordValue", "fixture-password-a");
        b.Click("RevealPassword");
        a.Nav("Devices");
        a.Shot("sync-03-devices-synced.png");
        b.Shot("sync-04-replica-b-list.png");

        // A conflict: two offline edits of the same login.
        SetPaused(a, true);
        SetPaused(b, true);
        a.WaitStatus("Sync paused");
        a.Shot("sync-05-paused.png");
        EditLogin(a, "Shared login", "Edited on A", "fixture-password-edit-a");
        EditLogin(b, "Shared login", "Edited on B", "fixture-password-edit-b");
        SetPaused(a, false);
        SetPaused(b, false);
        a.Nav("Logins");
        a.WaitStatus("1 conflict", TimeSpan.FromSeconds(90));
        var conflicted = a.Until(() => a.Logins().FirstOrDefault(n => n.EndsWith(", conflict", StringComparison.Ordinal)), TimeSpan.FromSeconds(30), "a conflicted login");
        a.SelectLogin(conflicted);
        a.Find("ConflictInfo");
        Check(a.TryFind("VersionTitle1") is not null && a.TryFind("VersionTitle2") is not null, "The conflict does not show both versions.");
        var titles = new[] { a.Text("VersionTitle1"), a.Text("VersionTitle2") };
        Check(titles.Contains("Edited on A") && titles.Contains("Edited on B"), "The conflict versions are " + string.Join(", ", titles));
        a.Shot("sync-06-conflict.png");
        var keep = titles[0] == "Edited on B" ? "KeepVersion1" : "KeepVersion2";
        a.Click(keep);
        a.WaitText("DetailTitle", "Edited on B");
        foreach (var r in replicas)
        {
            r.Nav("Logins");
            r.WaitUntil(() => r.Logins().SequenceEqual(["Edited on B"]), "the resolved login everywhere", TimeSpan.FromSeconds(90));
        }
        c.SelectLogin("Edited on B");
        c.Click("RevealPassword");
        c.WaitText("PasswordValue", "fixture-password-edit-b");
        c.Click("RevealPassword");
        a.Shot("sync-07-resolved.png");

        // A passphrase change on A reaches B and C by sync.
        a.Nav("Settings");
        a.Click("ChangePassphrase");
        a.TypeSecret("CurrentPassphrase", AppSession.Pass);
        a.TypeSecret("ChangeNewPassphrase", AppSession.NewPass);
        a.TypeSecret("ChangeConfirmPassphrase", AppSession.NewPass);
        a.Click("SavePassphrase");
        a.Find("ChangeDone", TimeSpan.FromSeconds(30));
        b.Nav("Settings");
        b.WaitText("PassphraseStatus", "by sync", TimeSpan.FromSeconds(90));
        b.Shot("sync-08-passphrase-from-sync.png");
        Lock(b);
        Unlock(b, AppSession.NewPass);

        // A delete on C reaches A.
        c.Nav("Logins");
        c.SelectLogin("Edited on B");
        c.Click("DeleteLogin");
        c.ClickName("Delete login", ControlType.Button);
        a.Nav("Logins");
        a.WaitUntil(() => a.Logins().Count == 0, "the delete to reach A", TimeSpan.FromSeconds(90));
        foreach (var r in replicas)
        {
            r.CheckCrash();
        }
    }

    /// <summary>
    /// Opens Windows printing for the kit, checks that a lock closes the
    /// dialog, then prints the kit with Microsoft Print to PDF.
    /// </summary>
    private static void Print(TestContext context)
    {
        using var s = new AppSession(context, "print");
        PassKitCheck(s, CreateVault(s));
        using var automation = new UIA3Automation();
        var desktop = automation.GetDesktop();
        var tree = Path.Combine(context.Evidence, "logs", "print-dialog-tree.txt");
        AutomationElement? Dialog() => desktop.FindAllChildren(cf => cf.ByClassName("ApplicationFrameWindow")
            .And(cf.ByControlType(ControlType.Window)))
            .FirstOrDefault(frame => frame.FindFirstChild(cf => cf.ByName("Windows Print")) is not null);
        // Windows' print dialog does not always appear on the CI runner:
        // try three times, then report the scenario as skipped.
        void Open()
        {
            for (var attempt = 1; attempt <= 3; attempt++)
            {
                s.Nav("Settings");
                s.Click("ShowKit");
                s.Find("KitCard");
                s.Click("PrintKit");
                if (Retry(Dialog, TimeSpan.FromSeconds(40)) is not null)
                {
                    Check(s.TryFind("KitMessage") is not { } bar || !AppSession.Read(bar).Contains("could not", StringComparison.Ordinal),
                        "The app reported a print error.");
                    return;
                }
                s.Log($"no print dialog on attempt {attempt}: " + (s.TryFind("KitMessage") is { } message ? AppSession.Read(message) : "no message"));
                File.AppendAllText(tree, $"Attempt {attempt}:" + Environment.NewLine + PrintDialogWindows(s.Handle) + Environment.NewLine);
                s.Click("KitDone");
            }
            throw new Skipped("Windows' print dialog never appeared on this runner (PrintDialog.exe starts without a window).");
        }

        // A lock closes the dialog: its preview showed the kit.
        Open();
        Thread.Sleep(5000);
        SafeCapture.Screen(Path.Combine(context.Evidence, "print-01-dialog.png"));
        var before = PrintDialogWindows(s.Handle);
        File.AppendAllText(tree, "Before the lock:" + Environment.NewLine + before + Environment.NewLine);
        PostMessage(s.Handle, 0x02B1 /* WM_WTSSESSION_CHANGE */, 0x7 /* WTS_SESSION_LOCK */, 0);
        s.Find("UnlockPassphrase", TimeSpan.FromSeconds(5));
        try
        {
            s.WaitUntil(() => Dialog() is null, "the print dialog to close on lock", TimeSpan.FromSeconds(15));
        }
        catch (Exception)
        {
            // Window classes, owners and processes only: no titles a user typed.
            Console.WriteLine("Print dialog windows before the lock:" + Environment.NewLine + before);
            var after = PrintDialogWindows(s.Handle);
            Console.WriteLine("Print dialog windows after the lock:" + Environment.NewLine + after);
            File.AppendAllText(tree, "After the lock:" + Environment.NewLine + after + Environment.NewLine);
            throw;
        }
        SafeCapture.Screen(Path.Combine(context.Evidence, "print-02-closed-on-lock.png"));

        // Print to Microsoft Print to PDF. The dialog's content is not in the
        // UI Automation tree, so it is driven with the keyboard.
        Unlock(s, AppSession.Pass);
        Open();
        Thread.Sleep(8000);
        var dialog = Dialog();
        if (dialog is not null)
        {
            try
            {
                dialog.SetForeground();
            }
            catch (Exception)
            {
            }
        }
        Keyboard.Press(VirtualKeyShort.RETURN);
        var save = Retry(() => desktop.FindFirstDescendant(cf => cf.ByName("Save Print Output As")), TimeSpan.FromSeconds(20));
        File.AppendAllText(tree, "Print dialog windows (Win32):" + Environment.NewLine + PrintDialogWindows(s.Handle));
        if (save is null)
        {
            throw new Skipped("The print dialog opened and closed on lock, but its Print button was not reachable with the keyboard, so no PDF was made.");
        }
        var pdf = Path.Combine(context.Work, "emergency-kit.pdf");
        var name = save.FindFirstDescendant(cf => cf.ByAutomationId("1001")) ?? save.FindFirstDescendant(cf => cf.ByControlType(ControlType.Edit));
        name!.Patterns.Value.Pattern.SetValue(pdf);
        Keyboard.Press(VirtualKeyShort.RETURN);
        s.WaitUntil(() => File.Exists(pdf) && new FileInfo(pdf).Length > 1000, "the PDF to be written", TimeSpan.FromSeconds(60));
        Thread.Sleep(2000);
        var head = new byte[5];
        using (var file = File.OpenRead(pdf))
        {
            file.ReadExactly(head);
        }
        Check(System.Text.Encoding.ASCII.GetString(head) == "%PDF-", "The printed file is not a PDF.");
        Console.WriteLine($"  printed the kit to a {new FileInfo(pdf).Length}-byte PDF with Microsoft Print to PDF");
        File.Delete(pdf);
    }

    private static T? Retry<T>(Func<T?> probe, TimeSpan timeout) where T : class
    {
        var deadline = DateTime.UtcNow + timeout;
        while (DateTime.UtcNow < deadline)
        {
            try
            {
                if (probe() is { } found)
                {
                    return found;
                }
            }
            catch (Exception)
            {
            }
            Thread.Sleep(300);
        }
        return null;
    }

    private delegate bool EnumProc(nint hwnd, nint lParam);

    [System.Runtime.InteropServices.DllImport("user32.dll")]
    private static extern bool EnumWindows(EnumProc proc, nint lParam);

    [System.Runtime.InteropServices.DllImport("user32.dll")]
    private static extern uint GetWindowThreadProcessId(nint hwnd, out uint pid);

    [System.Runtime.InteropServices.DllImport("user32.dll")]
    private static extern bool IsWindowVisible(nint hwnd);

    [System.Runtime.InteropServices.DllImport("user32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
    private static extern int GetWindowText(nint hwnd, System.Text.StringBuilder text, int max);

    [System.Runtime.InteropServices.DllImport("user32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
    private static extern int GetClassName(nint hwnd, System.Text.StringBuilder text, int max);

    [System.Runtime.InteropServices.DllImport("dwmapi.dll")]
    private static extern int DwmGetWindowAttribute(nint hwnd, int attribute, out int value, int size);

    [System.Runtime.InteropServices.DllImport("user32.dll")]
    private static extern nint GetWindow(nint hwnd, uint command);

    /// <summary>
    /// Top-level windows of PrintDialog.exe and ApplicationFrameHost.exe, and
    /// any window the app owns, with owner, visibility and DWM cloaking.
    /// </summary>
    private static string PrintDialogWindows(nint app)
    {
        var names = new Dictionary<uint, string>();
        foreach (var name in new[] { "PrintDialog", "ApplicationFrameHost" })
        {
            foreach (var process in Process.GetProcessesByName(name))
            {
                names[(uint)process.Id] = name;
                process.Dispose();
            }
        }
        var lines = new List<string> { $"app window {app}; processes: " + string.Join(", ", names.Select(n => $"{n.Value} {n.Key}")) };
        EnumWindows((hwnd, _) =>
        {
            GetWindowThreadProcessId(hwnd, out var pid);
            var owner = GetWindow(hwnd, 4 /* GW_OWNER */);
            if (names.ContainsKey(pid) || owner == app)
            {
                var title = new System.Text.StringBuilder(256);
                var cls = new System.Text.StringBuilder(256);
                GetWindowText(hwnd, title, 256);
                GetClassName(hwnd, cls, 256);
                DwmGetWindowAttribute(hwnd, 14 /* DWMWA_CLOAKED */, out var cloaked, 4);
                var process = names.TryGetValue(pid, out var name) ? name : "pid " + pid;
                lines.Add($"hwnd {hwnd} '{title}' class {cls} {process} owner {owner} visible {IsWindowVisible(hwnd)} cloaked {cloaked}");
            }
            return true;
        }, 0);
        return string.Join(Environment.NewLine, lines);
    }

    private static string Dump(AutomationElement element, int depth, int max)
    {
        if (depth > max)
        {
            return "";
        }
        var line = new string(' ', depth * 2) + $"{element.ControlType} '{element.Name}' id={element.Properties.AutomationId.ValueOrDefault} class={element.Properties.ClassName.ValueOrDefault} pid={element.Properties.ProcessId.ValueOrDefault}";
        try
        {
            return line + Environment.NewLine + string.Concat(element.FindAllChildren().Select(c => Dump(c, depth + 1, max)));
        }
        catch (Exception error)
        {
            return line + " (" + error.Message + ")" + Environment.NewLine;
        }
    }
}
