using Keyshoal.Core;
using Keyshoal.Ffi;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace Keyshoal.App;

/// <summary>Change passphrase, rotate the recovery key, show the Emergency Kit, lock, the owner's identity, and the Chrome bridge and its writes.</summary>
internal sealed class SettingsPage
{
    private readonly MainWindow window;
    private readonly AppController app;
    private readonly TextBlock passphraseStatus = Ui.Secondary("").Id("PassphraseStatus");
    private readonly StackPanel changeForm = Ui.Stack(12);
    private readonly StackPanel rotateForm = Ui.Stack(12);
    private readonly TextBlock bridge = Ui.Secondary("").Id("BridgeStatus");
    private readonly ToggleSwitch chromeWrites = new() { OnContent = "On", OffContent = "Off" };
    private readonly InfoBar chromeMessage = Ui.Message("ChromeWritesMessage");
    private bool showingChromeWrites;
    private readonly TextBlock chromeRegistration = Ui.Text("").Id("ChromeRegistration");
    private readonly TextBlock chromeConnection = Ui.Text("").Id("ChromeConnection");
    private readonly StackPanel chromeSteps = Ui.Stack(8);

    public SettingsPage(MainWindow window, AppController app, string? notice)
    {
        this.window = window;
        this.app = app;
        var message = Ui.Message("SettingsMessage");
        if (notice is not null)
        {
            message.Show(notice, InfoBarSeverity.Success);
        }
        var page = Ui.Stack(10,
            Ui.Heading("Settings"),
            message,
            Section("Passphrase",
                passphraseStatus,
                Ui.Button("Change passphrase…", (_, _) => ShowChange(), id: "ChangePassphrase"),
                changeForm),
            Section("Emergency Kit",
                Ui.Text("Print your kit again, or save it as a PDF, while the vault is unlocked."),
                Ui.Button("Show Emergency Kit", (_, _) => ShowKit(), id: "ShowKit")),
            Section("Recovery key",
                Ui.Text("If your kit is lost, or someone else may have seen it, rotate the recovery key. Keyshoal makes a new vault with your logins and shows a new kit. Your other devices must then delete their vault and join again."),
                Ui.Button("Rotate recovery key…", (_, _) => ShowRotate(), id: "RotateRecoveryKey"),
                rotateForm),
            LockSection(),
            IdentitySection(),
            Section("Chrome",
                ChromeSection(),
                Ui.Text("Let Chrome save logins: on a sign-up page Keyshoal makes the password, saves the login, then fills the form; on a change-password page it makes and saves the new password. Chrome also saves a login or a new password you typed, and remembers each sign-in form so it can submit it. Every replaced password stays in the login's Previous passwords (the last 5). Chrome never deletes a login. This setting syncs to your other devices."),
                chromeWrites,
                chromeMessage),
            Section("About",
                Ui.Secondary($"Keyshoal for Windows · core {KeyshoalFfiMethods.CoreVersion()}"),
                Ui.Secondary("Vault folder: " + app.DataDir).Id("DataFolder")));
        page.MaxWidth = 760;
        page.HorizontalAlignment = HorizontalAlignment.Left;
        Root = new ScrollViewer { Content = page.Margin(20, 12, 20, 16), VerticalScrollBarVisibility = ScrollBarVisibility.Auto };
        AutomationProperties.SetAutomationId(chromeWrites, "ChromeWrites");
        AutomationProperties.SetName(chromeWrites, "Let Chrome save logins");
        chromeWrites.Header = "Let Chrome save logins";
        chromeWrites.Toggled += (_, _) =>
        {
            if (showingChromeWrites)
            {
                return;
            }
            app.Touch();
            try
            {
                app.Vault!.SetChromeWritesAllowed(chromeWrites.IsOn);
                chromeMessage.Show(Labels.ChromeWrites(chromeWrites.IsOn), InfoBarSeverity.Success);
            }
            catch (KeyshoalException error)
            {
                chromeMessage.Show(error.Message);
            }
            Update();
        };
        Update();
        app.BridgeChanged += Update;
        app.ChromeRequested += UpdateChrome;
    }

    public UIElement Root { get; }

    private UIElement LockSection()
    {
        var message = Ui.Message("LockSettingsMessage");
        ToggleSwitch Option(string label, string id, bool value, Func<LockOptions, bool, LockOptions> update)
        {
            var toggle = new ToggleSwitch { Header = label, IsOn = value }.Id(id);
            toggle.Toggled += (_, _) =>
            {
                var settings = update(app.LockSettings, toggle.IsOn);
                if (settings == app.LockSettings)
                {
                    return;
                }
                try
                {
                    app.SetLockSettings(settings);
                    message.IsOpen = false;
                }
                catch (Exception error) when (error is IOException or UnauthorizedAccessException)
                {
                    // Revert the control without trying to save again.
                    toggle.IsOn = !toggle.IsOn;
                    message.Show("Keyshoal couldn’t save the lock settings.");
                }
            };
            return toggle;
        }
        return Section("Vault locking", message,
            Option("Lock when the screen locks", "LockOnScreen", app.LockSettings.ScreenLock, (s, on) => s with { ScreenLock = on }),
            Option("Lock when the PC sleeps", "LockOnSleep", app.LockSettings.Sleep, (s, on) => s with { Sleep = on }),
            Option("Lock after 1 hour without using Keyshoal", "LockOnIdle", app.LockSettings.Inactivity, (s, on) => s with { Inactivity = on }),
            Ui.Button("Lock now", (_, _) => app.Lock(), id: "LockNow"));
    }

    /// <summary>The owner's name and email: a vault setting that syncs.</summary>
    private UIElement IdentitySection()
    {
        var given = Ui.TextBox("First name", "IdentityGivenName");
        var family = Ui.TextBox("Last name", "IdentityFamilyName");
        var email = Ui.TextBox("Email", "IdentityEmail", "name@example.com");
        email.InputScope = new Microsoft.UI.Xaml.Input.InputScope { Names = { new Microsoft.UI.Xaml.Input.InputScopeName(Microsoft.UI.Xaml.Input.InputScopeNameValue.EmailNameOrAddress) } };
        var message = Ui.Message("IdentityMessage");
        try
        {
            var me = app.Vault!.Identity();
            given.Text = me.GivenName;
            family.Text = me.FamilyName;
            email.Text = me.Email;
        }
        catch (KeyshoalException error)
        {
            message.Show(error.Message);
        }
        var save = Ui.Button("Save identity", (_, _) =>
        {
            app.Touch();
            try
            {
                app.Vault!.SetIdentity(new Identity(given.Text, family.Text, email.Text));
                var me = app.Vault!.Identity();
                given.Text = me.GivenName;
                family.Text = me.FamilyName;
                email.Text = me.Email;
                message.Show("Identity saved.", InfoBarSeverity.Success);
            }
            catch (KeyshoalException error)
            {
                message.Show(error.Message);
            }
        }, id: "SaveIdentity");
        return Section("Your identity",
            Ui.Text("Keyshoal fills these into a form when you ask it to in Chrome, and suggests your email as the username for new logins. They're encrypted in your vault and sync to your other devices."),
            given, family, email, save, message);
    }

    private static UIElement Section(string title, params UIElement[] children)
    {
        var stack = Ui.Stack(8, Ui.Text(title, "BodyStrongTextBlockStyle"));
        foreach (var child in children)
        {
            stack.Children.Add(child);
        }
        return Ui.Card(stack);
    }

    /// <summary>
    /// The registration Keyshoal makes at each start, whether Chrome has
    /// connected, and until it has, the one step left: loading the extension.
    /// </summary>
    private UIElement ChromeSection()
    {
        var extension = app.ChromeDir is { } dir ? ChromeSetup.ExtensionPath(dir) : "";
        var path = Ui.Text(extension).Id("ExtensionFolder");
        path.FontFamily = Ui.Mono;
        path.IsTextSelectionEnabled = true;
        chromeSteps.Children.Add(Ui.Label("Add the extension, once per Chrome profile"));
        chromeSteps.Children.Add(Ui.Text("1. In Chrome, open chrome://extensions and turn on Developer mode."));
        chromeSteps.Children.Add(Ui.Text("2. Choose Load unpacked and select this folder:"));
        chromeSteps.Children.Add(path);
        chromeSteps.Children.Add(Ui.Row(8,
            Ui.Button("Open extension folder", (_, _) => OpenFolder(extension), id: "OpenExtensionFolder"),
            Ui.Button("Copy folder path", (_, _) => CopyPlain(extension), id: "CopyExtensionFolder")));
        chromeSteps.Children.Add(Ui.Secondary("Then open the Keyshoal button in Chrome's toolbar, or press Alt+Shift+K, on a sign-in page."));
        return Ui.Stack(8, chromeRegistration, chromeConnection, bridge, chromeSteps);
    }

    private static void OpenFolder(string folder)
    {
        if (!Directory.Exists(folder))
        {
            return;
        }
        var explorer = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "explorer.exe");
        var info = new System.Diagnostics.ProcessStartInfo(explorer) { UseShellExecute = false };
        info.ArgumentList.Add(folder);
        try
        {
            System.Diagnostics.Process.Start(info)?.Dispose();
        }
        catch (System.ComponentModel.Win32Exception)
        {
        }
    }

    /// <summary>A folder path is not a secret: the normal clipboard, kept in history like any copy.</summary>
    private static void CopyPlain(string text)
    {
        var package = new Windows.ApplicationModel.DataTransfer.DataPackage();
        package.SetText(text);
        Windows.ApplicationModel.DataTransfer.Clipboard.SetContent(package);
    }

    /// <summary>Only app state: Chrome requests come often, and this never asks the core.</summary>
    private void UpdateChrome()
    {
        bridge.Text = app.BridgeStatus;
        chromeRegistration.Text = app.ChromeRegistrationError
            ?? "Registered with Chrome for your account. Keyshoal renews this each time it starts, so you can move its folder.";
        chromeConnection.Text = ChromeSetup.ConnectionText(app.LastChromeRequest);
        // Once Chrome has reached Keyshoal, the steps are done.
        chromeSteps.Visibility = app.LastChromeRequest is null ? Visibility.Visible : Visibility.Collapsed;
    }

    public void Update()
    {
        UpdateChrome();
        try
        {
            // Showing the synced value must not save it again.
            showingChromeWrites = true;
            chromeWrites.IsOn = app.Vault!.ChromeWritesAllowed();
        }
        catch (KeyshoalException)
        {
        }
        finally
        {
            showingChromeWrites = false;
        }
        try
        {
            var status = app.Vault!.PassphraseStatus();
            var text = "Set on " + Labels.Date(status.ChangedAtMs);
            if (status.UpdatedFromSync)
            {
                text += " on another device; it reached this PC by sync";
            }
            if (status.SupersededMs.Length > 0)
            {
                text += $". A change made at the same time on another device was replaced by this one";
            }
            text += ".";
            if (status.InvalidChanges > 0)
            {
                text += " Keyshoal ignored a damaged passphrase change from sync; your next change replaces it.";
            }
            passphraseStatus.Text = text;
        }
        catch (KeyshoalException)
        {
        }
    }

    private void ShowChange()
    {
        app.Touch();
        changeForm.Children.Clear();
        var current = Ui.Password("Current passphrase", "CurrentPassphrase");
        var next = Ui.Password("New passphrase", "ChangeNewPassphrase");
        var confirm = Ui.Password("Confirm new passphrase", "ChangeConfirmPassphrase");
        var message = Ui.Message("ChangeError");
        var save = Ui.Button("Save new passphrase", async (_, _) =>
        {
            app.Touch();
            if (next.Password.Length < 10)
            {
                message.Show("Use a passphrase of at least 10 characters.");
                return;
            }
            if (next.Password != confirm.Password)
            {
                message.Show("The passphrases don't match.");
                return;
            }
            changeForm.IsHitTestVisible = false;
            try
            {
                await app.ChangePassphraseAsync(current.Password, next.Password);
                current.Password = next.Password = confirm.Password = "";
                changeForm.Children.Clear();
                var done = Ui.Message("ChangeDone");
                done.Show("Passphrase changed. Your other devices get it when they sync.", InfoBarSeverity.Success);
                changeForm.Children.Add(done);
                Update();
            }
            catch (LockedMeanwhileException)
            {
            }
            catch (KeyshoalException error)
            {
                message.Show(error.Message);
            }
            finally
            {
                changeForm.IsHitTestVisible = true;
            }
        }, accent: true, id: "SavePassphrase");
        changeForm.Children.Add(current);
        changeForm.Children.Add(next);
        changeForm.Children.Add(confirm);
        changeForm.Children.Add(message);
        changeForm.Children.Add(Ui.Row(8, save, Ui.Button("Cancel", (_, _) => changeForm.Children.Clear(), id: "CancelChange")));
        current.Focus(FocusState.Programmatic);
    }

    private void ShowRotate()
    {
        app.Touch();
        rotateForm.Children.Clear();
        var passphrase = Ui.Password("Passphrase", "RotatePassphrase");
        var message = Ui.Message("RotateError");
        var rotate = Ui.Button("Rotate recovery key", async (_, _) =>
        {
            rotateForm.IsHitTestVisible = false;
            try
            {
                var result = await app.RotateAsync(passphrase.Password);
                passphrase.Password = "";
                window.ShowKit(result.Kit, KitMode.Rotated,
                    result.Moved == 1 ? "1 login moved to the new vault." : $"{result.Moved} logins moved to the new vault.");
            }
            catch (LockedMeanwhileException)
            {
            }
            catch (KeyshoalException error)
            {
                message.Show(error.Message);
            }
            finally
            {
                rotateForm.IsHitTestVisible = true;
            }
        }, accent: true, id: "ConfirmRotate");
        rotateForm.Children.Add(passphrase);
        rotateForm.Children.Add(message);
        rotateForm.Children.Add(Ui.Row(8, rotate, Ui.Button("Cancel", (_, _) => rotateForm.Children.Clear(), id: "CancelRotate")));
        passphrase.Focus(FocusState.Programmatic);
    }

    private void ShowKit()
    {
        try
        {
            window.ShowKit(app.Vault!.EmergencyKit(), KitMode.Reprint);
        }
        catch (KeyshoalException)
        {
        }
    }

    public void Detach()
    {
        app.BridgeChanged -= Update;
        app.ChromeRequested -= UpdateChrome;
    }
}
