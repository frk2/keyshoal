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

    public KitPrinter(nint hwnd, EmergencyKit kit)
    {
        this.hwnd = hwnd;
        this.kit = kit;
        ui = Microsoft.UI.Dispatching.DispatcherQueue.GetForCurrentThread();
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
            // The dialog's own result is not awaited: on Windows Server 2025 its
            // GetResults fails with 0x80010115 while the dialog is open. The
            // dialog counts as shown once Windows asks for the print task.
            var operation = PrintManagerInterop.ShowPrintUIForWindowAsync(hwnd);
            operation.Completed = (_, status) => ui.TryEnqueue(() =>
            {
                App.Log("print: dialog operation " + status);
                Unhook();
            });
        }
        catch (Exception)
        {
            Unhook();
            throw;
        }
        return await Task.WhenAny(requested.Task, Task.Delay(TimeSpan.FromSeconds(15))) == requested.Task;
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
        Native.CloseOwnedPrintDialogs(hwnd);
        Unhook();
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
