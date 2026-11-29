using Keyshoal.Core;
using Keyshoal.Ffi;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace Keyshoal.App;

internal enum KitMode
{
    /// <summary>A new vault: kit, then the save check.</summary>
    Created,

    /// <summary>A rotated recovery key: kit, then the save check.</summary>
    Rotated,

    /// <summary>Show Emergency Kit from Settings: print it again.</summary>
    Reprint,

    /// <summary>A kit made before a lock interrupted its save check.</summary>
    Unconfirmed,
}

/// <summary>The Emergency Kit and the save check.</summary>
internal sealed class KitViews(MainWindow window, AppController app)
{
    public UIElement Kit(EmergencyKit kit, KitMode mode, string? notice = null)
    {
        App.Log("kit view " + mode);
        var message = Ui.Message("KitMessage");
        if (notice is not null)
        {
            message.Show(notice, InfoBarSeverity.Success);
        }
        var print = Ui.Button("Print or save as PDF…", async (_, _) =>
        {
            app.Touch();
            try
            {
                var printer = new KitPrinter(window.Handle, kit);
                window.ActivePrinter = printer;
                var shown = await printer.ShowAsync();
                App.Log("print: dialog result " + shown);
                if (!shown)
                {
                    message.Show("Windows printing is not available on this PC. Write the recovery key down instead.", InfoBarSeverity.Warning);
                }
            }
            catch (Exception error)
            {
                App.Log("print: " + error);
                message.Show("Windows could not open the print dialog: " + error.Message, InfoBarSeverity.Warning);
            }
        }, accent: mode == KitMode.Reprint, id: "PrintKit");

        var next = mode == KitMode.Reprint
            ? Ui.Button("Done", (_, _) => window.ShowShell(ShellPage.Settings), id: "KitDone")
            : Ui.Button("Continue", (_, _) => window.Show(Check(kit, mode)), accent: true, id: "KitContinue");

        var intro = mode switch
        {
            KitMode.Created => "Your vault is ready. Print this kit, or save it as a PDF with Microsoft Print to PDF, and keep it offline, apart from your devices. If you forget your passphrase, the recovery key on it is the only way back.",
            KitMode.Unconfirmed => "Keyshoal locked before you checked this Emergency Kit. Print it, or save it as a PDF with Microsoft Print to PDF, keep it offline, then check it.",
            KitMode.Rotated => "This is your new Emergency Kit. The old kit no longer opens this vault. Print or save it, then destroy the old one. Your other devices must delete their vault and join again.",
            _ => "Print it again, or save it as a PDF with Microsoft Print to PDF. Keep it offline, apart from your devices.",
        };
        var title = mode == KitMode.Rotated ? "Your new Emergency Kit" : "Your Emergency Kit";
        var panel = Ui.Stack(14,
            Ui.Heading(title),
            Ui.Text(intro),
            message,
            KitCard.Create(kit, forPrint: false),
            Ui.Row(8, print, next));
        panel.MaxWidth = 760;
        panel.HorizontalAlignment = HorizontalAlignment.Left;
        return new ScrollViewer
        {
            Content = panel.Margin(32, 24, 32, 32),
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
        };
    }

    public UIElement Check(EmergencyKit kit, KitMode mode)
    {
        var vault = app.Vault!;
        var positions = vault.KitCheckPositions();
        var first = Ui.TextBox($"Group {positions[0] + 1}", "KitCheck0");
        var second = Ui.TextBox($"Group {positions[1] + 1}", "KitCheck1");
        var status = Ui.Secondary("").Id("KitCheckStatus");
        foreach (var box in new[] { first, second })
        {
            Ui.Secret(box);
            box.MaxLength = 4;
            box.CharacterCasing = CharacterCasing.Upper;
            box.FontFamily = Ui.Mono;
            box.Width = 120;
        }
        var finish = Ui.Button("Finish", (_, _) =>
        {
            first.Text = second.Text = "";
            app.SetKitUnconfirmed(false);
            window.ShowShell();
        }, accent: true, id: "FinishKit");
        finish.IsEnabled = false;
        void Update()
        {
            app.Touch();
            var typed = new[] { first.Text.Trim(), second.Text.Trim() };
            var complete = typed.All(t => t.Length == 4);
            var match = complete && vault.CheckKitGroups(positions, typed);
            finish.IsEnabled = match;
            status.Text = !complete ? "" : match ? "Both groups match your kit." : "That doesn't match your kit. Check each character.";
        }
        first.TextChanged += (_, _) => Update();
        second.TextChanged += (_, _) => Update();

        var panel = Ui.Stack(12,
            Ui.Heading("Check your Emergency Kit"),
            Ui.Text(Labels.KitCheck(positions) + " This makes sure the kit you saved is readable.").Id("KitCheckPrompt"),
            Ui.Row(16, first, second),
            status,
            Ui.Row(8, finish, Ui.Button("Show kit again", (_, _) => window.ShowKit(kit, mode), id: "ShowKitAgain")));
        return Ui.Centered(panel, 460);
    }
}
