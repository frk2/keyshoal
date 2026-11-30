using Keyshoal.Ffi;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Printing;
using Windows.Graphics.Printing;

namespace Keyshoal.App;

/// <summary>
/// Prints the Emergency Kit through Windows printing. The dialog lists every
/// printer, including Microsoft Print to PDF for a PDF file.
/// </summary>
internal sealed class KitPrinter
{
    private readonly nint hwnd;
    private readonly Microsoft.UI.Dispatching.DispatcherQueue ui;
    private readonly TaskCompletionSource<bool> requested = new();
    private EmergencyKit? kit;
    private PrintDocument? document;
    private IPrintDocumentSource? source;
    private PrintManager? manager;
    private Grid? page;
    private bool revoked;

    /// <summary>Print dialog processes started after this moment are this job's.</summary>
    private readonly DateTime created = DateTime.Now;
    private readonly int sessionId;

    /// <summary>Repeats the dialog's close after a lock; kept here so it lives while it runs.</summary>
    private Microsoft.UI.Dispatching.DispatcherQueueTimer? closer;

    /// <summary>The newest print job; an older job's close loop stops once a new one starts.</summary>
    private static KitPrinter? latest;

    public KitPrinter(nint hwnd, EmergencyKit kit)
    {
        this.hwnd = hwnd;
        this.kit = kit;
        latest = this;
        ui = Microsoft.UI.Dispatching.DispatcherQueue.GetForCurrentThread();
        using var process = System.Diagnostics.Process.GetCurrentProcess();
        sessionId = process.SessionId;
    }

    /// <summary>
    /// Opens the print dialog. Returns false if Windows has no print support
    /// here or never asked for the document.
    /// </summary>
    public async Task<bool> ShowAsync()
    {
        if (!PrintManager.IsSupported())
        {
            App.Log("print: PrintManager is not supported here");
            return false;
        }
        document = new PrintDocument();
        source = document.DocumentSource;
        document.Paginate += OnPaginate;
        document.GetPreviewPage += OnPreviewPage;
        document.AddPages += OnAddPages;
        manager = PrintManagerInterop.GetForWindow(hwnd);
        manager.PrintTaskRequested += OnTaskRequested;
        try
        {
            return await PrintManagerInterop.ShowPrintUIForWindowAsync(hwnd);
        }
        catch (System.Runtime.InteropServices.COMException error) when (requested.Task.IsCompleted)
        {
            // On Windows Server 2025 the dialog's result can fail with
            // 0x80010115 while the dialog is open; Windows already asked for
            // the document, so the dialog is showing.
            App.Log("print: dialog result failed after the request: " + error.HResult);
            return true;
        }
        finally
        {
            Unhook();
        }
    }

    private void Unhook()
    {
        if (manager is not null)
        {
            manager.PrintTaskRequested -= OnTaskRequested;
            manager = null;
        }
    }

    /// <summary>
    /// The vault locked: the document becomes a blank "locked" page, the
    /// preview is redrawn, nothing more is printed, and the dialog is closed.
    /// </summary>
    public void Revoke()
    {
        revoked = true;
        kit = null;
        if (page is not null)
        {
            page.Children.Clear();
            page.Children.Add(LockedText());
        }
        try
        {
            document?.InvalidatePreview();
        }
        catch (Exception error) when (error is InvalidOperationException or System.Runtime.InteropServices.COMException)
        {
        }
        Unhook();
        CloseDialog();
    }

    /// <summary>
    /// Closes the print dialog. While it is still loading ("Connecting") it
    /// can ignore a close, so the close is repeated every quarter second; if
    /// the dialog is still there after 3 seconds, the PrintDialog.exe that
    /// opened for this job is ended. Stops when both windows and host are gone, or after
    /// 10 seconds.
    /// </summary>
    private void CloseDialog()
    {
        var clock = System.Diagnostics.Stopwatch.StartNew();
        var sawDialogWindow = false;
        var timer = closer = ui.CreateTimer();
        timer.Interval = TimeSpan.FromMilliseconds(250);
        timer.Tick += (_, _) =>
        {
            if (!CloseDialogOnce(clock.Elapsed, ref sawDialogWindow))
            {
                timer.Stop();
            }
        };
        if (CloseDialogOnce(clock.Elapsed, ref sawDialogWindow))
        {
            timer.Start();
        }
    }

    /// <summary>One close attempt; returns whether there is still a window or a host to close.</summary>
    private bool CloseDialogOnce(TimeSpan elapsed, ref bool sawDialogWindow)
    {
        if (latest != this)
        {
            return false;
        }
        var processes = DialogProcesses();
        try
        {
            var windows = Native.PrintDialogWindows(hwnd, processes.Select(p => (uint)p.Id).ToHashSet());
            sawDialogWindow |= windows.Count != 0;
            // Server 2025 may expose only an owned ProxyModalWindow. It
            // disappears on the first close, but the visible Windows Print
            // UI can remain stuck on Connecting in a separate host.
            if (elapsed > TimeSpan.FromSeconds(10) ||
                windows.Count == 0 && (!sawDialogWindow || processes.Count == 0))
            {
                App.Log($"print: {windows.Count} dialog windows left after {elapsed.TotalSeconds:F1} s");
                return false;
            }
            foreach (var window in windows)
            {
                Native.Close(window);
            }
            if (sawDialogWindow && processes.Count == 1 && elapsed > TimeSpan.FromSeconds(3))
            {
                var process = processes[0];
                try
                {
                    App.Log("print: ending the print dialog process " + process.Id);
                    process.Kill();
                }
                catch (Exception error) when (error is InvalidOperationException or System.ComponentModel.Win32Exception or NotSupportedException)
                {
                }
            }
            return true;
        }
        finally
        {
            foreach (var process in processes)
            {
                process.Dispose();
            }
        }
    }

    /// <summary>The PrintDialog.exe processes started since this print job began.</summary>
    private List<System.Diagnostics.Process> DialogProcesses()
    {
        var mine = new List<System.Diagnostics.Process>();
        foreach (var process in System.Diagnostics.Process.GetProcessesByName("PrintDialog"))
        {
            bool ours;
            try
            {
                ours = process.SessionId == sessionId && process.StartTime >= created;
            }
            catch (Exception error) when (error is InvalidOperationException or System.ComponentModel.Win32Exception or NotSupportedException)
            {
                ours = false;
            }
            if (ours)
            {
                mine.Add(process);
            }
            else
            {
                process.Dispose();
            }
        }
        return mine;
    }

    private static TextBlock LockedText() => new()
    {
        Text = "Keyshoal is locked. Unlock it and choose Show Emergency Kit to print the kit.",
        Margin = new Thickness(72),
        Foreground = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.Black),
        TextWrapping = TextWrapping.Wrap,
    };

    private void OnTaskRequested(PrintManager sender, PrintTaskRequestedEventArgs args)
    {
        App.Log("print: task requested");
        var task = args.Request.CreatePrintTask("Keyshoal Emergency Kit", request => request.SetSource(source));
        task.Options.MediaSize = PrintMediaSize.Default;
        task.Options.Orientation = PrintOrientation.Portrait;
        requested.TrySetResult(true);
    }

    private Grid Page(PrintPageDescription description)
    {
        // 96 device-independent pixels per inch; the printable area comes from the printer.
        var width = description.PageSize.Width;
        var height = description.PageSize.Height;
        var margin = Math.Max(48, Math.Max(description.ImageableRect.X, description.ImageableRect.Y));
        var root = new Grid
        {
            Width = width,
            Height = height,
            Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Microsoft.UI.Colors.White),
            RequestedTheme = ElementTheme.Light,
        };
        if (kit is null)
        {
            root.Children.Add(LockedText());
            return root;
        }
        var card = KitCard.Create(kit, forPrint: true);
        card.Margin = new Thickness(margin);
        card.VerticalAlignment = VerticalAlignment.Top;
        root.Children.Add(card);
        return root;
    }

    private void OnPaginate(object sender, PaginateEventArgs e)
    {
        var options = e.PrintTaskOptions;
        page = Page(options.GetPageDescription(0));
        document!.SetPreviewPageCount(1, PreviewPageCountType.Final);
    }

    private void OnPreviewPage(object sender, GetPreviewPageEventArgs e) =>
        document!.SetPreviewPage(e.PageNumber, page);

    private void OnAddPages(object sender, AddPagesEventArgs e)
    {
        if (!revoked)
        {
            page ??= Page(e.PrintTaskOptions.GetPageDescription(0));
            document!.AddPage(page);
        }
        document!.AddPagesComplete();
    }
}
