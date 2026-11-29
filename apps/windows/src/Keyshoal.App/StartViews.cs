using Keyshoal.Ffi;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Windows.System;

namespace Keyshoal.App;

/// <summary>The screens before a vault is open: welcome, create, join, unlock, recover and delete.</summary>
internal sealed class StartViews(MainWindow window, AppController app)
{
    private const int MinPassphrase = 10;

    private static UIElement Busy(string text)
    {
        var ring = new ProgressRing { IsActive = true, Width = 20, Height = 20 };
        return Ui.Row(10, ring, Ui.Secondary(text));
    }

    private static void OnEnter(UIElement element, Action action)
    {
        element.KeyDown += (_, e) =>
        {
            if (e.Key == VirtualKey.Enter)
            {
                e.Handled = true;
                action();
            }
        };
    }

    /// <summary>Runs a slow vault call with the form disabled and its error shown.</summary>
    private static async Task<bool> Run(Panel form, InfoBar message, Func<Task> work, string busyText)
    {
        message.Hide();
        form.IsHitTestVisible = false;
        form.Opacity = 0.7;
        var busy = Busy(busyText);
        form.Children.Add(busy);
        try
        {
            await work();
            return true;
        }
        catch (LockedMeanwhileException)
        {
            // The window already shows the unlock screen.
        }
        catch (KeyshoalException error)
        {
            message.Show(error.Message);
        }
        catch (Core.VaultAccessException error)
        {
            message.Show(error.Message);
        }
        catch (InvalidOperationException error)
        {
            message.Show(error.Message);
        }
        finally
        {
            form.Children.Remove(busy);
            form.IsHitTestVisible = true;
            form.Opacity = 1;
        }
        return false;
    }

    private static string? CheckNewPassphrase(string passphrase, string confirm)
    {
        if (passphrase.Length < MinPassphrase)
        {
            return $"Use a passphrase of at least {MinPassphrase} characters.";
        }
        return passphrase == confirm ? null : "The passphrases don't match.";
    }

    public UIElement OpenError(string message, string? dir)
    {
        App.Log("view OpenError");
        var panel = Ui.Stack(12,
            Ui.Heading("Keyshoal can't open your vault"),
            Ui.Text(message).Id("OpenError"),
            Ui.Secondary(dir is null ? "" : "Data folder: " + dir));
        return Ui.Centered(panel, 560);
    }

    public UIElement Welcome()
    {
        App.Log("view Welcome");
        var panel = Ui.Stack(12,
            Ui.Heading("Welcome to Keyshoal"),
            Ui.Text("Keyshoal keeps your website logins in an encrypted vault on this PC and syncs it with your other devices on the same network. There is no account and no cloud."),
            Ui.Button("Create a vault", (_, _) => window.Show(Create()), accent: true, id: "StartCreate").Margin(0, 8, 0, 0),
            Ui.Button("Join with a setup code", (_, _) => window.Show(Join()), id: "StartJoin"),
            Ui.Secondary("To join, open Devices on a device that has your vault and show its setup code."));
        return Ui.Centered(panel);
    }

    public UIElement Create()
    {
        App.Log("view Create");
        var name = Ui.TextBox("Vault name", "VaultName");
        name.Text = "Personal vault";
        var passphrase = Ui.Password("Passphrase", "NewPassphrase");
        var confirm = Ui.Password("Confirm passphrase", "ConfirmPassphrase");
        var message = Ui.Message("CreateError");
        StackPanel? form = null;
        async void Submit()
        {
            var problem = CheckNewPassphrase(passphrase.Password, confirm.Password);
            if (problem is not null)
            {
                message.Show(problem);
                return;
            }
            EmergencyKit? kit = null;
            if (await Run(form!, message, async () => kit = await app.CreateAsync(passphrase.Password, name.Text.Trim()), "Creating your vault…"))
            {
                passphrase.Password = confirm.Password = "";
                window.ShowKit(kit!, KitMode.Created);
            }
        }
        OnEnter(confirm, Submit);
        form = Ui.Stack(12,
            Ui.Heading("Create your vault"),
            Ui.Text("Choose a passphrase of at least 10 characters. You'll type it to unlock Keyshoal. Next, Keyshoal shows your Emergency Kit: it is the only way back if you forget the passphrase."),
            name, passphrase, confirm, message,
            Ui.Row(8,
                Ui.Button("Create vault", (_, _) => Submit(), accent: true, id: "CreateVault"),
                Ui.Button("Back", (_, _) => window.ShowStart(), id: "Back")));
        return Ui.Centered(form);
    }

    public UIElement Join()
    {
        App.Log("view Join");
        var code = Ui.Secret(Ui.TextBox("Setup code", "SetupCode", "Paste the setup code from your other device"));
        code.AcceptsReturn = false;
        code.TextWrapping = TextWrapping.Wrap;
        code.FontFamily = Ui.Mono;
        var passphrase = Ui.Password("Vault passphrase", "JoinPassphrase");
        var message = Ui.Message("JoinError");
        StackPanel? form = null;
        async void Submit()
        {
            if (await Run(form!, message, () => app.JoinAsync(code.Text, passphrase.Password), "Joining your vault…"))
            {
                passphrase.Password = "";
                code.Text = "";
                window.ShowShell();
            }
        }
        OnEnter(passphrase, Submit);
        form = Ui.Stack(12,
            Ui.Heading("Join your vault"),
            Ui.Text("On a device that has your vault, open Devices and choose Show setup code. Enter that code and your vault's passphrase. Your logins arrive with the first sync."),
            code, passphrase, message,
            Ui.Row(8,
                Ui.Button("Join vault", (_, _) => Submit(), accent: true, id: "JoinVault"),
                Ui.Button("Back", (_, _) => window.ShowStart(), id: "Back")));
        return Ui.Centered(form);
    }

    public UIElement Unlock()
    {
        App.Log("view Unlock");
        var passphrase = Ui.Password("Passphrase", "UnlockPassphrase");
        var message = Ui.Message("UnlockError");
        if (app.PendingNotice is { } notice)
        {
            message.Show(notice, InfoBarSeverity.Informational);
        }
        StackPanel? form = null;
        async void Submit()
        {
            if (passphrase.Password.Length == 0)
            {
                message.Show("Enter your passphrase.");
                return;
            }
            if (await Run(form!, message, () => app.UnlockAsync(passphrase.Password), "Unlocking…"))
            {
                passphrase.Password = "";
                window.ShowShell();
            }
            else
            {
                passphrase.SelectAll();
                passphrase.Focus(FocusState.Programmatic);
            }
        }
        OnEnter(passphrase, Submit);
        var icon = new FontIcon { Glyph = "", FontSize = 40, HorizontalAlignment = HorizontalAlignment.Left };
        form = Ui.Stack(12,
            icon,
            Ui.Heading("Unlock Keyshoal"),
            Ui.Secondary("Your vault on this PC"),
            passphrase, message,
            Ui.Button("Unlock", (_, _) => Submit(), accent: true, id: "Unlock"),
            Ui.Link("Forgot passphrase? Use your Emergency Kit", (_, _) => window.Show(Recover()), "ForgotPassphrase"),
            Ui.Link("Delete vault from this PC…", (_, _) => window.Show(DeleteVault()), "DeleteVaultLink"));
        passphrase.Loaded += (_, _) => passphrase.Focus(FocusState.Programmatic);
        return Ui.Centered(form, 400);
    }

    public UIElement Recover()
    {
        App.Log("view Recover");
        var key = Ui.Secret(Ui.TextBox("Recovery key", "RecoveryKey", "XXXX-XXXX-XXXX-…"));
        key.FontFamily = Ui.Mono;
        key.CharacterCasing = CharacterCasing.Upper;
        var passphrase = Ui.Password("New passphrase", "RecoverPassphrase");
        var confirm = Ui.Password("Confirm new passphrase", "RecoverConfirm");
        var message = Ui.Message("RecoverError");
        StackPanel? form = null;
        async void Submit()
        {
            var problem = CheckNewPassphrase(passphrase.Password, confirm.Password);
            if (problem is not null)
            {
                message.Show(problem);
                return;
            }
            if (await Run(form!, message, () => app.RecoverAsync(key.Text, passphrase.Password), "Recovering your vault…"))
            {
                passphrase.Password = confirm.Password = "";
                key.Text = "";
                window.ShowShell(notice: "Your passphrase is changed. Your other devices get the new passphrase when they sync.");
            }
        }
        OnEnter(confirm, Submit);
        form = Ui.Stack(12,
            Ui.Heading("Forgot your passphrase?"),
            Ui.Text("Type the recovery key from your Emergency Kit, or paste the text its QR code holds. Then choose a new passphrase. It stays the same vault: your other devices don't need to join again."),
            key, passphrase, confirm, message,
            Ui.Row(8,
                Ui.Button("Recover vault", (_, _) => Submit(), accent: true, id: "RecoverVault"),
                Ui.Button("Back", (_, _) => window.ShowStart(), id: "Back")));
        return Ui.Centered(form, 480);
    }

    public UIElement DeleteVault()
    {
        App.Log("view DeleteVault");
        var confirm = Ui.TextBox("Type delete to confirm", "DeleteConfirm");
        var message = Ui.Message("DeleteError");
        var delete = Ui.Button("Delete vault", (_, _) => { }, id: "DeleteVault");
        delete.IsEnabled = false;
        delete.Background = Ui.Brush("SystemFillColorCriticalBrush");
        delete.Foreground = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.White);
        confirm.TextChanged += (_, _) => delete.IsEnabled = confirm.Text.Trim() == "delete";
        delete.Click += (_, _) =>
        {
            try
            {
                app.DeleteVault();
                window.ShowStart();
            }
            catch (KeyshoalException error)
            {
                message.Show(error.Message);
            }
        };
        var form = Ui.Stack(12,
            Ui.Heading("Delete the vault from this PC?"),
            Ui.Text("Keyshoal removes this PC's vault file and key file. Your other devices keep their copies, and you can join again from one of them with a setup code."),
            Ui.Text("If this is your only device, your logins are gone for good: neither the passphrase nor the Emergency Kit can bring them back."),
            confirm, message,
            Ui.Row(8, delete, Ui.Button("Cancel", (_, _) => window.ShowStart(), id: "Back")));
        return Ui.Centered(form, 480);
    }
}
