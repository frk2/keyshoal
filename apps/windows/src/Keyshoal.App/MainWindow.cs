using Keyshoal.Core;
using Keyshoal.Ffi;
using Microsoft.UI;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Shapes;

namespace Keyshoal.App;

internal enum ShellPage
{
    Logins,
    Devices,
    Settings,
}

/// <summary>
/// The one window: Mica, a custom title bar with the sync status, and either
/// a start screen or the NavigationView shell with Logins, Devices and Settings.
/// </summary>
internal sealed class MainWindow : Window
{
    private readonly AppController app;
    private readonly StartViews start;
    private readonly KitViews kits;
    private readonly ContentControl host = new()
    {
        HorizontalContentAlignment = HorizontalAlignment.Stretch,
        VerticalContentAlignment = VerticalAlignment.Stretch,
    };
    private readonly TextBlock statusText = Ui.Text("", "CaptionTextBlockStyle", wrap: false).Id("SyncStatusText");
    private readonly Ellipse statusDot = new() { Width = 8, Height = 8 };
    private readonly StackPanel statusPanel;
    private readonly Native.WndProc wndProc;
    private nint previousWndProc;
    private Shell? shell;

    public MainWindow(AppController app)
    {
        this.app = app;
        start = new StartViews(this, app);
        kits = new KitViews(this, app);
        Title = "Keyshoal";
        Handle = WinRT.Interop.WindowNative.GetWindowHandle(this);
        app.AttachWindow(Handle);
        SystemBackdrop = new MicaBackdrop();
        ExtendsContentIntoTitleBar = true;
        AppWindow.TitleBar.PreferredHeightOption = TitleBarHeightOption.Standard;
        AppWindow.SetIcon(System.IO.Path.Combine(AppContext.BaseDirectory, "Assets", "keyshoal.ico"));
        // 1000 x 640 device-independent pixels, within 90% of the work area.
        var scale = Native.GetDpiForWindow(Handle) / 96.0;
        var area = DisplayArea.GetFromWindowId(AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
        var width = Math.Min((int)(1000 * scale), (int)(area.Width * 0.9));
        var height = Math.Min((int)(640 * scale), (int)(area.Height * 0.9));
        AppWindow.MoveAndResize(new Windows.Graphics.RectInt32(area.X + (area.Width - width) / 2, area.Y + (area.Height - height) / 2, width, height));

        statusPanel = Ui.Row(6, statusDot, statusText);
        statusPanel.VerticalAlignment = VerticalAlignment.Center;
        statusPanel.Visibility = Visibility.Collapsed;
        AutomationProperties.SetAutomationId(statusPanel, "SyncStatus");
        var titleBar = new Grid { MinHeight = 32, Padding = new Thickness(12, 0, 150, 0), ColumnSpacing = 8 };
        titleBar.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        titleBar.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        titleBar.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        var icon = new Image
        {
            Width = 18,
            Height = 18,
            Source = new Microsoft.UI.Xaml.Media.Imaging.BitmapImage(new Uri(System.IO.Path.Combine(AppContext.BaseDirectory, "Assets", "keyshoal.ico"))),
            VerticalAlignment = VerticalAlignment.Center,
        };
        var name = Ui.Text("Keyshoal", "CaptionTextBlockStyle", wrap: false);
        name.VerticalAlignment = VerticalAlignment.Center;
        titleBar.Children.Add(icon);
        Grid.SetColumn(name, 1);
        titleBar.Children.Add(name);
        Grid.SetColumn(statusPanel, 2);
        titleBar.Children.Add(statusPanel);
        SetTitleBar(titleBar);

        var root = new Grid();
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
        root.Children.Add(titleBar);
        if (app.AppFolderUnsafe)
        {
            var warning = Ui.Message("UnsafeFolderWarning");
            warning.Title = "Other accounts can change this copy of Keyshoal";
            warning.Show(
                "Its folder lets other users replace its files, and the app is not signed. Extract the ZIP to a folder in your own profile, such as Documents or AppData\\Local, and run it from there.",
                InfoBarSeverity.Warning);
            warning.Margin = new Thickness(16, 0, 16, 8);
            Grid.SetRow(warning, 1);
            root.Children.Add(warning);
        }
        Grid.SetRow(host, 2);
        root.Children.Add(host);
        // Input in Keyshoal resets the optional inactivity timer.
        root.AddHandler(UIElement.KeyDownEvent, new KeyEventHandler((_, _) => app.Touch()), true);
        root.AddHandler(UIElement.PointerPressedEvent, new PointerEventHandler((_, _) => app.Touch()), true);
        root.AddHandler(UIElement.PointerMovedEvent, new PointerEventHandler((_, _) => app.Touch()), true);
        root.AddHandler(UIElement.PointerWheelChangedEvent, new PointerEventHandler((_, _) => app.Touch()), true);
        Content = root;

        wndProc = WindowProc;
        previousWndProc = Native.Subclass(Handle, wndProc);
        Native.RegisterLockAndSuspend(Handle);

        app.StateChanged += OnStateChanged;
        app.LockRequested += Reset;
        app.StatusChanged += OnStatusChanged;
        app.LoginsChanged += () => shell?.LoginsChanged();
        app.ChromeAdded += notice => shell?.ChromeAdded(notice);
        Closed += (_, _) => app.Dispose();
        ShowStart();
    }

    public nint Handle { get; }

    /// <summary>The kit's print job, if one was started; revoked on lock.</summary>
    public KitPrinter? ActivePrinter { get; set; }

    /// <summary>An open dialog; hidden on lock.</summary>
    public ContentDialog? ActiveDialog { get; set; }

    /// <summary>Handles enabled session lock and sleep triggers.</summary>
    private nint WindowProc(nint hwnd, uint message, nint wParam, nint lParam)
    {
        if ((message == Native.WM_WTSSESSION_CHANGE && wParam == Native.WTS_SESSION_LOCK && app.LockSettings.ScreenLock) ||
            (message == Native.WM_POWERBROADCAST && wParam == Native.PBT_APMSUSPEND && app.LockSettings.Sleep))
        {
            // Before this returns (and Windows sleeps), the keys are gone.
            // Only the screen reset waits for the dispatcher.
            app.LockNow();
            DispatcherQueue.TryEnqueue(app.AfterLock);
        }
        return Native.CallPrevious(previousWndProc, hwnd, message, wParam, lParam);
    }

    public void BringToFront()
    {
        AppWindow.Show();
        if (AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Minimized } presenter)
        {
            presenter.Restore();
        }
        Native.SetForegroundWindow(Handle);
    }

    public void Show(UIElement content)
    {
        App.Log("show " + (content as FrameworkElement)?.Tag);
        if (content is not FrameworkElement { Tag: Shell })
        {
            shell?.Detach();
            shell = null;
        }
        host.Content = content;
    }

    /// <summary>The right screen for the vault's state.</summary>
    public void ShowStart()
    {
        if (app.OpenError is { } error)
        {
            Show(start.OpenError(error, app.DataDir));
            return;
        }
        switch (app.State)
        {
            case VaultState.NoVault:
                Show(start.Welcome());
                break;
            case VaultState.Locked:
                Show(start.Unlock());
                break;
            default:
                ShowShell();
                break;
        }
        OnStatusChanged();
    }

    public void ShowShell(ShellPage page = ShellPage.Logins, string? notice = null)
    {
        // A kit that was made but never checked (a lock interrupted it) comes first.
        if (app.KitUnconfirmed && app.Vault is { } vault)
        {
            try
            {
                ShowKit(vault.EmergencyKit(), KitMode.Unconfirmed);
                return;
            }
            catch (KeyshoalException)
            {
            }
        }
        shell?.Detach();
        shell = new Shell(this, app, page, notice);
        host.Content = shell.Root;
        OnStatusChanged();
    }

    public void ShowKit(EmergencyKit kit, KitMode mode, string? notice = null) => Show(kits.Kit(kit, mode, notice));

    private void OnStateChanged()
    {
        if (app.State != VaultState.Unlocked)
        {
            Reset();
        }
    }

    /// <summary>
    /// On every lock, whatever was showing: the print job is revoked, a dialog
    /// is hidden, every text of the screen is emptied (start screens too, such
    /// as a typed recovery key or setup code), and the start screen is rebuilt.
    /// </summary>
    private void Reset()
    {
        ActivePrinter?.Revoke();
        ActivePrinter = null;
        ActiveDialog?.Hide();
        ActiveDialog = null;
        Scrub(host.Content as DependencyObject);
        host.Content = null;
        ShowStart();
    }

    /// <summary>
    /// Empties every text in a screen that is going away, so a revealed
    /// password, the kit or a setup code does not stay in a live control.
    /// </summary>
    private static void Scrub(DependencyObject? element)
    {
        switch (element)
        {
            case null:
                return;
            case TextBlock text:
                text.Text = "";
                break;
            case TextBox box:
                box.Text = "";
                break;
            case PasswordBox password:
                password.Password = "";
                break;
        }
        var count = VisualTreeHelper.GetChildrenCount(element);
        for (var i = 0; i < count; i++)
        {
            Scrub(VisualTreeHelper.GetChild(element, i));
        }
    }

    private void OnStatusChanged()
    {
        var status = app.Status;
        if (status is null || app.State != VaultState.Unlocked)
        {
            statusPanel.Visibility = app.State == VaultState.Locked ? Visibility.Visible : Visibility.Collapsed;
            statusText.Text = "Locked";
            statusDot.Fill = Ui.Brush("ControlStrongFillColorDefaultBrush");
            AutomationProperties.SetName(statusPanel, "Locked");
            return;
        }
        statusPanel.Visibility = Visibility.Visible;
        statusText.Text = Labels.Sync(status, app.SyncPaused, app.Conflicts);
        AutomationProperties.SetName(statusPanel, statusText.Text);
        statusDot.Fill = Labels.SyncTone(status, app.SyncPaused) switch
        {
            "good" => Ui.Brush("SystemFillColorSuccessBrush"),
            "busy" => Ui.Brush("SystemFillColorAttentionBrush"),
            "bad" => Ui.Brush("SystemFillColorCriticalBrush"),
            _ => Ui.Brush("ControlStrongFillColorDefaultBrush"),
        };
        shell?.StatusChanged();
    }
}

/// <summary>The unlocked app: a NavigationView rail with Logins, Devices and Settings.</summary>
internal sealed class Shell
{
    private readonly MainWindow window;
    private readonly AppController app;
    private readonly NavigationView nav;
    /// <summary>Above every page: the notice of logins Chrome added.</summary>
    private readonly InfoBar chromeNotice = Ui.Message("ChromeNotice");
    private readonly ContentControl body = new()
    {
        HorizontalContentAlignment = HorizontalAlignment.Stretch,
        VerticalContentAlignment = VerticalAlignment.Stretch,
    };
    private LoginsPage? logins;
    private DevicesPage? devices;
    private SettingsPage? settings;

    public Shell(MainWindow window, AppController app, ShellPage page, string? notice)
    {
        this.window = window;
        this.app = app;
        nav = new NavigationView
        {
            PaneDisplayMode = NavigationViewPaneDisplayMode.LeftCompact,
            IsBackButtonVisible = NavigationViewBackButtonVisible.Collapsed,
            IsSettingsVisible = true,
            IsPaneToggleButtonVisible = true,
            OpenPaneLength = 220,
            Tag = this,
        };
        AutomationProperties.SetAutomationId(nav, "Navigation");
        nav.MenuItems.Add(Item("Logins", "", "NavLogins"));
        nav.MenuItems.Add(Item("Devices", "", "NavDevices"));
        var lockItem = Item("Lock", "", "NavLock");
        lockItem.SelectsOnInvoked = false;
        nav.FooterMenuItems.Add(lockItem);
        nav.ItemInvoked += (_, args) =>
        {
            if (args.InvokedItemContainer == lockItem)
            {
                app.Lock();
            }
        };
        nav.SelectionChanged += (_, args) =>
        {
            if (args.IsSettingsSelected)
            {
                Navigate(ShellPage.Settings, null);
            }
            else if (args.SelectedItemContainer?.Tag is ShellPage target)
            {
                Navigate(target, null);
            }
        };
        chromeNotice.IsClosable = true;
        chromeNotice.Margin = new Thickness(16, 12, 16, 0);
        var frame = new Grid();
        frame.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        frame.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
        frame.Children.Add(chromeNotice);
        Grid.SetRow(body, 1);
        frame.Children.Add(body);
        nav.Content = frame;
        Root = nav;
        Select(page);
        Navigate(page, notice);
    }

    public void ChromeAdded(string notice) => chromeNotice.Show(notice, InfoBarSeverity.Informational);

    public FrameworkElement Root { get; }

    private static NavigationViewItem Item(string text, string glyph, string id)
    {
        var item = new NavigationViewItem
        {
            Content = text,
            Icon = new FontIcon { Glyph = glyph },
            Tag = id switch
            {
                "NavLogins" => ShellPage.Logins,
                "NavDevices" => ShellPage.Devices,
                _ => null,
            },
        };
        AutomationProperties.SetAutomationId(item, id);
        AutomationProperties.SetName(item, text);
        return item;
    }

    private void Select(ShellPage page)
    {
        nav.SelectedItem = page switch
        {
            ShellPage.Settings => nav.SettingsItem,
            ShellPage.Devices => nav.MenuItems[1],
            _ => nav.MenuItems[0],
        };
    }

    private void Navigate(ShellPage page, string? notice)
    {
        app.Touch();
        settings?.Detach();
        logins = null;
        devices = null;
        settings = null;
        switch (page)
        {
            case ShellPage.Devices:
                devices = new DevicesPage(app);
                body.Content = devices.Root;
                break;
            case ShellPage.Settings:
                settings = new SettingsPage(window, app, notice);
                body.Content = settings.Root;
                break;
            default:
                logins = new LoginsPage(window, app, notice);
                body.Content = logins.Root;
                break;
        }
    }

    public void LoginsChanged()
    {
        logins?.Refresh();
        settings?.Update();
    }

    public void StatusChanged() => devices?.Update();

    public void Detach() => settings?.Detach();
}
