using Keyshoal.Core;
using Keyshoal.Ffi;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace Keyshoal.App;

/// <summary>Change passphrase, rotate the recovery key, show the Emergency Kit, lock, and the Chrome bridge.</summary>
internal sealed class SettingsPage
{
    private readonly MainWindow window;
    private readonly AppController app;
    private readonly TextBlock passphraseStatus = Ui.Secondary("").Id("PassphraseStatus");
    private readonly StackPanel changeForm = Ui.Stack(12);
    private readonly StackPanel rotateForm = Ui.Stack(12);
    private readonly TextBlock bridge = Ui.Secondary("").Id("BridgeStatus");

    public SettingsPage(MainWindow window, AppController app, string? notice)
    {
        this.window = window;
        this.app = app;
        var message = Ui.Message("SettingsMessage");
        if (notice is not null)
        {
            message.Show(notice, InfoBarSeverity.Success);
        }
        var page = Ui.Stack(16,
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
            Section("Chrome", bridge),
            Section("About",
                Ui.Secondary($"Keyshoal for Windows · core {KeyshoalFfiMethods.CoreVersion()}"),
                Ui.Secondary("Vault folder: " + app.DataDir).Id("DataFolder")));
        page.MaxWidth = 760;
        page.HorizontalAlignment = HorizontalAlignment.Left;
        Root = new ScrollViewer { Content = page.Margin(32, 24, 32, 32), VerticalScrollBarVisibility = ScrollBarVisibility.Auto };
        Update();
        app.BridgeChanged += Update;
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

    private static UIElement Section(string title, params UIElement[] children)
    {
        var stack = Ui.Stack(8, Ui.Text(title, "BodyStrongTextBlockStyle"));
        foreach (var child in children)
        {
            stack.Children.Add(child);
        }
        return Ui.Card(stack);
    }

    public void Update()
    {
        bridge.Text = app.BridgeStatus;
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

    public void Detach() => app.BridgeChanged -= Update;
}
