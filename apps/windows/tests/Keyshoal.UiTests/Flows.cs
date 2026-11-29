using System.Text.RegularExpressions;
using FlaUI.Core.AutomationElements;

namespace Keyshoal.UiTests;

/// <summary>Steps several scenarios share.</summary>
internal static partial class Flows
{
    public static void Check(bool condition, string message)
    {
        if (!condition)
        {
            throw new CheckFailed(message);
        }
    }

    /// <summary>The 14 groups shown on the kit, read from each group's accessible name.</summary>
    public static string[] ReadKit(AppSession s)
    {
        s.Find("KitCard", TimeSpan.FromSeconds(40));
        var groups = new string[14];
        for (var i = 0; i < 14; i++)
        {
            var name = s.Find("KitGroup" + i).Name;
            groups[i] = name[(name.IndexOf(':') + 1)..].Replace(" ", "", StringComparison.Ordinal);
            Check(KitGroup().IsMatch(groups[i]), $"Kit group {i + 1} is not 4 Crockford base32 characters.");
        }
        return groups;
    }

    [GeneratedRegex("^[0-9A-HJKMNP-TV-Z]{4}$")]
    private static partial Regex KitGroup();

    [GeneratedRegex(@"Type groups (\d+) and (\d+)")]
    private static partial Regex KitPrompt();

    public static AutomationElement?[] KitSecrets(AppSession s) =>
        [.. Enumerable.Range(0, 14).Select(i => s.TryFind("KitGroup" + i)),
         s.Window.FindFirstDescendant(cf => cf.ByName("Recovery key QR code"))];

    /// <summary>Kit, then the save check: a wrong group keeps Finish disabled.</summary>
    public static void PassKitCheck(AppSession s, string[] groups, string? shot = null)
    {
        s.Click("KitContinue");
        var prompt = s.Text("KitCheckPrompt");
        var match = KitPrompt().Match(prompt);
        Check(match.Success, "The save check does not name two groups: " + prompt);
        var first = int.Parse(match.Groups[1].Value) - 1;
        var second = int.Parse(match.Groups[2].Value) - 1;
        Check(first != second && first is >= 0 and < 14 && second is >= 0 and < 14, "The save check asks for bad groups.");
        s.SetText("KitCheck0", groups[first]);
        s.SetText("KitCheck1", groups[second] == "0000" ? "1111" : "0000");
        s.WaitText("KitCheckStatus", "doesn't match");
        Check(!s.Find("FinishKit").IsEnabled, "Finish is enabled with a wrong group.");
        s.SetText("KitCheck1", groups[second]);
        s.WaitUntil(() => s.Find("FinishKit").IsEnabled, "Finish to be enabled after both groups match");
        if (shot is not null)
        {
            s.Shot(shot, s.TryFind("KitCheck0"), s.TryFind("KitCheck1"));
        }
        s.Click("FinishKit");
        s.Find("LoginList");
    }

    public static string[] CreateVault(AppSession s, string vaultName = "Personal vault", Action<string[]>? atKit = null)
    {
        s.Click("StartCreate");
        s.SetText("VaultName", vaultName);
        s.TypeSecret("NewPassphrase", AppSession.Pass);
        s.TypeSecret("ConfirmPassphrase", AppSession.Pass);
        s.Click("CreateVault");
        var groups = ReadKit(s);
        atKit?.Invoke(groups);
        return groups;
    }

    public static void AddLogin(AppSession s, string title, string website, string username, string? password)
    {
        s.Nav("Logins");
        s.Click("AddLogin");
        s.SetText("EditTitle", title);
        s.SetText("EditWebsite", website);
        s.SetText("EditUsername", username);
        if (password is null)
        {
            s.Click("GeneratePassword");
        }
        else
        {
            s.TypeSecret("EditPassword", password);
        }
        s.Click("SaveLogin");
        s.WaitText("DetailTitle", title);
    }

    public static void EditLogin(AppSession s, string title, string newTitle, string? password)
    {
        s.Nav("Logins");
        s.SelectLogin(title);
        s.Click("EditLogin");
        s.SetText("EditTitle", newTitle);
        if (password is null)
        {
            s.Click("GeneratePassword");
        }
        else
        {
            s.TypeSecret("EditPassword", password);
        }
        s.Click("SaveLogin");
        s.WaitText("DetailTitle", newTitle);
    }

    public static void Lock(AppSession s)
    {
        s.Nav("Lock");
        s.Find("UnlockPassphrase");
    }

    public static void Unlock(AppSession s, string passphrase)
    {
        s.TypeSecret("UnlockPassphrase", passphrase);
        s.Click("Unlock");
        s.Find("LoginList", TimeSpan.FromSeconds(40));
    }

    public static void SetPaused(AppSession s, bool paused)
    {
        s.Nav("Devices");
        var button = s.Find("PauseSync");
        var wanted = paused ? "Pause sync" : "Resume sync";
        if (button.Name == wanted)
        {
            AppSession.Invoke(button);
        }
        s.WaitUntil(() => s.Find("PauseSync").Name == (paused ? "Resume sync" : "Pause sync"), "the pause button to flip");
    }

    public static string SetupCode(AppSession s)
    {
        s.Nav("Devices");
        s.Click("ShowSetupCode");
        return s.Text("SetupCodeText");
    }

    public static void Join(AppSession s, string code)
    {
        s.Click("StartJoin");
        s.SetText("SetupCode", code);
        s.TypeSecret("JoinPassphrase", AppSession.Pass);
        s.Click("JoinVault");
        s.Find("LoginList", TimeSpan.FromSeconds(40));
    }
}
