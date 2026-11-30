using FlaUI.Core.Definitions;
using static Keyshoal.UiTests.Flows;

namespace Keyshoal.UiTests;

/// <summary>
/// <c>Keyshoal.UiTests drive -pid &lt;pid&gt; -name &lt;name&gt; [-evidence &lt;dir&gt;] &lt;command&gt; [args]</c>:
/// one step on a running app, for tests/chrome-smoke-winui.mjs. A value
/// comes back on the last line as <c>result: …</c>.
/// </summary>
internal static class Drive
{
    public static int Run(string[] args)
    {
        int? pid = null;
        var name = "app";
        var evidence = Path.Combine(Path.GetTempPath(), "ks-drive");
        var rest = new List<string>();
        for (var i = 1; i < args.Length; i++)
        {
            switch (args[i])
            {
                case "-pid":
                    pid = int.Parse(args[++i], System.Globalization.CultureInfo.InvariantCulture);
                    break;
                case "-name":
                    name = args[++i];
                    break;
                case "-evidence":
                    evidence = args[++i];
                    break;
                default:
                    rest.Add(args[i]);
                    break;
            }
        }
        if (pid is null || rest.Count == 0)
        {
            Console.Error.WriteLine("Usage: Keyshoal.UiTests drive -pid <pid> [-name <name>] <command> [args]");
            return 2;
        }
        Directory.CreateDirectory(Path.Combine(evidence, "logs"));
        var context = new TestContext(Environment.ProcessPath ?? "", evidence, Path.GetTempPath());
        var s = AppSession.Attach(context, name, pid.Value);
        try
        {
            var result = Step(s, rest[0], rest.Skip(1).ToArray());
            Console.WriteLine("result: " + result);
            return 0;
        }
        catch (Exception error)
        {
            Console.Error.WriteLine($"drive {rest[0]} failed: {error.Message}");
            try
            {
                SafeCapture.Screen(Path.Combine(evidence, $"failed-drive-{name}-{rest[0]}.png"));
            }
            catch (Exception)
            {
            }
            return 1;
        }
        finally
        {
            if (rest[0] != "close")
            {
                s.Detach();
            }
        }
    }

    private static string Step(AppSession s, string command, string[] a)
    {
        switch (command)
        {
            case "create-vault":
                PassKitCheck(s, CreateVault(s));
                return "";
            case "pause-sync":
                SetPaused(s, true);
                return "";
            case "resume-sync":
                SetPaused(s, false);
                return "";
            case "wait-status":
                s.WaitStatus(a[0], TimeSpan.FromSeconds(90));
                return s.SyncStatus();
            case "add-login":
                AddLogin(s, a[0], a[1], a[2], a[3]);
                return "";
            case "edit-login":
                EditLogin(s, a[0], a[1], a[2]);
                return "";
            case "wait-login":
                s.Nav("Logins");
                s.WaitUntil(() => s.Logins().Contains(a[0]), $"login '{a[0]}'", TimeSpan.FromSeconds(90));
                return "";
            case "setup-code":
                var code = SetupCode(s);
                s.Click("ShowSetupCode");
                return code;
            case "join":
                Join(s, a[0]);
                return "";
            case "resolve":
                s.Nav("Logins");
                var conflicted = s.Until(() => s.Logins().FirstOrDefault(n => n.EndsWith(", conflict", StringComparison.Ordinal)),
                    TimeSpan.FromSeconds(60), "a conflicted login");
                s.SelectLogin(conflicted);
                s.Find("ConflictInfo");
                for (var n = 1; n <= 4; n++)
                {
                    if (s.TryFind("VersionTitle" + n) is { } title && AppSession.Read(title) == a[0])
                    {
                        s.Click("KeepVersion" + n);
                        s.WaitText("DetailTitle", a[0]);
                        return "";
                    }
                }
                throw new CheckFailed($"No version titled '{a[0]}'.");
            case "delete-login":
                s.Nav("Logins");
                s.SelectLogin(a[0]);
                s.Click("DeleteLogin");
                s.ClickName("Delete login", ControlType.Button);
                s.WaitUntil(() => !s.Logins().Contains(a[0]), $"'{a[0]}' to be deleted");
                return "";
            case "chrome-status":
                // Settings → Chrome: "registration | connection | steps shown/hidden",
                // and a screenshot named by the first argument, if any.
                s.Nav("Settings");
                var connection = s.Find("ChromeConnection");
                var steps = s.TryFind("CopyExtensionFolder");
                (steps ?? connection).Patterns.ScrollItem.PatternOrDefault?.ScrollIntoView();
                if (a.Length > 0)
                {
                    s.Shot(a[0]);
                }
                return s.Text("ChromeRegistration") + " | " + AppSession.Read(connection) + " | steps " + (steps is null ? "hidden" : "shown");
            case "lock":
                Lock(s);
                return "";
            case "history":
                // The previous passwords of a login, revealed, newest first.
                s.Nav("Logins");
                s.SelectLogin(a[0]);
                s.WaitText("DetailTitle", a[0]);
                s.Find("RevealPrevious" + a[1]);
                var past = new List<string>();
                for (var n = 1; s.TryFind("RevealPrevious" + n) is { } toggle; n++)
                {
                    toggle.Patterns.Toggle.Pattern.Toggle();
                    s.WaitUntil(() => s.Text("PreviousPassword" + n) != "••••••••••••", $"previous password {n}");
                    past.Add(s.Text("PreviousPassword" + n));
                    toggle.Patterns.Toggle.Pattern.Toggle();
                }
                return System.Text.Json.JsonSerializer.Serialize(past);
            case "titles":
                s.Nav("Logins");
                return System.Text.Json.JsonSerializer.Serialize(s.Logins());
            case "wait-notice":
                s.WaitUntil(() => s.TryFind("ChromeNotice") is { } bar && bar.Name.Contains(a[0], StringComparison.Ordinal),
                    $"the Chrome notice '{a[0]}'", TimeSpan.FromSeconds(10));
                return "";
            case "chrome-writes":
            {
                var on = a[0] == "on";
                s.Nav("Settings");
                var toggle = s.Find("ChromeWrites");
                if ((toggle.Patterns.Toggle.Pattern.ToggleState.Value == ToggleState.On) != on)
                {
                    toggle.Patterns.Toggle.Pattern.Toggle();
                }
                s.WaitText("ChromeWritesMessage", on ? "Chrome can save logins" : "Chrome can no longer save logins");
                s.Nav("Logins");
                return "";
            }
            case "identity":
            {
                // Settings → Your identity: first name, last name, email.
                s.Nav("Settings");
                s.Find("IdentityGivenName").Patterns.ScrollItem.PatternOrDefault?.ScrollIntoView();
                s.SetText("IdentityGivenName", a[0]);
                s.SetText("IdentityFamilyName", a[1]);
                s.SetText("IdentityEmail", a[2]);
                s.Click("SaveIdentity");
                s.WaitText("IdentityMessage", "Identity saved.");
                if (a.Length > 3)
                {
                    s.Shot(a[3]);
                }
                // A new login offers the email as its username.
                s.Nav("Logins");
                s.Click("AddLogin");
                s.WaitText("UseEmail", "Use " + a[2]);
                s.Click("UseEmail");
                s.WaitUntil(() => s.Text("EditUsername") == a[2], "the username to be the identity email");
                s.Click("CancelEdit");
                return "";
            }
            case "close":
                s.Close();
                return "";
            default:
                throw new CheckFailed("Unknown drive command " + command);
        }
    }
}
