using Keyshoal.Core;
using Keyshoal.Ffi;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace Keyshoal.App;

/// <summary>Sync status, pause and resume, sync now, and the setup code for another device.</summary>
internal sealed class DevicesPage
{
    private readonly AppController app;
    private readonly TextBlock status = Ui.Text("", "SubtitleTextBlockStyle").Id("DevicesStatus");
    private readonly TextBlock details = Ui.Secondary("").Id("DevicesDetails");
    private readonly Button pause;
    private readonly Button syncNow;
    private readonly StackPanel setup = Ui.Stack(12);
    private readonly TextBlock setupNote = Ui.Secondary("").Id("SetupNote");
    private readonly Button showSetup;
    private bool setupShown;

    public DevicesPage(AppController app)
    {
        this.app = app;
        pause = Ui.Button("Pause sync", (_, _) =>
        {
            app.Touch();
            app.SetSyncPaused(!app.SyncPaused);
            Update();
        }, id: "PauseSync");
        syncNow = Ui.Button("Sync now", (_, _) =>
        {
            app.Touch();
            app.SyncNow();
        }, id: "SyncNow");
        showSetup = Ui.Button("Show setup code", (_, _) => ToggleSetup(), id: "ShowSetupCode");
        var copySetup = Ui.Button("Copy setup code", (_, _) =>
        {
            try
            {
                app.CopySecret(app.Vault!.SetupCode());
                setupNote.Text = "Setup code copied · clears in 30 s";
            }
            catch (Exception error) when (error is KeyshoalException or InvalidOperationException)
            {
                setupNote.Text = error.Message;
            }
        }, id: "CopySetupCode");

        var page = Ui.Stack(10,
            Ui.Heading("Devices"),
            Ui.Card(Ui.Stack(8,
                status,
                details,
                Ui.Row(8, pause, syncNow).Margin(0, 8, 0, 0))),
            Ui.Text("Add a device", "SubtitleTextBlockStyle"),
            Ui.Text("On the new device, choose Join with a setup code and enter this code and your passphrase. The code holds your vault key sealed under the passphrase, never your recovery key. Share it only with your own devices."),
            Ui.Row(8, showSetup, copySetup),
            setupNote,
            setup,
            Ui.Secondary("Devices find each other on the local network. When Windows asks, allow Keyshoal only on private networks."));
        page.MaxWidth = 760;
        page.HorizontalAlignment = HorizontalAlignment.Left;
        Root = new ScrollViewer { Content = page.Margin(20, 12, 20, 16), VerticalScrollBarVisibility = ScrollBarVisibility.Auto };
        Update();
    }

    public UIElement Root { get; }

    private void ToggleSetup()
    {
        app.Touch();
        setup.Children.Clear();
        setupShown = !setupShown;
        showSetup.Content = setupShown ? "Hide setup code" : "Show setup code";
        AutomationProperties.SetName(showSetup, (string)showSetup.Content);
        if (!setupShown)
        {
            return;
        }
        string code;
        try
        {
            code = app.Vault!.SetupCode();
        }
        catch (KeyshoalException error)
        {
            setupNote.Text = error.Message;
            return;
        }
        // Plain, non-selectable text: Ctrl+C would bypass the private
        // clipboard. Copy setup code is the way to copy it.
        var text = new TextBlock
        {
            Text = code,
            IsTextSelectionEnabled = false,
            TextWrapping = TextWrapping.Wrap,
            FontFamily = Ui.Mono,
            MaxWidth = 520,
            HorizontalAlignment = HorizontalAlignment.Left,
        }.Id("SetupCodeText");
        setup.Children.Add(QrView.Create(code, 220, "Setup code QR code"));
        setup.Children.Add(text);
    }

    /// <summary>Called with each new sync status.</summary>
    public void Update()
    {
        var current = app.Status;
        pause.Content = app.SyncPaused ? "Resume sync" : "Pause sync";
        AutomationProperties.SetName(pause, (string)pause.Content);
        syncNow.IsEnabled = !app.SyncPaused;
        if (current is null)
        {
            return;
        }
        status.Text = Labels.Sync(current, app.SyncPaused, app.Conflicts);
        var lines = new List<string>();
        if (app.SyncPaused)
        {
            lines.Add("Sync is paused on this PC. You can still add, edit and delete logins; they sync when you resume.");
        }
        else if (current.Mode == SyncMode.Unavailable)
        {
            lines.Add("Keyshoal could not listen on the local network. Check that a firewall allows it on private networks.");
        }
        else
        {
            lines.Add(current.LanNeighbors == 1 ? "1 device with this vault nearby" : $"{current.LanNeighbors} devices with this vault nearby");
        }
        lines.Add(Labels.LastSync(current.LastSyncMs, DateTimeOffset.Now));
        details.Text = string.Join(" · ", lines);
    }
}
