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
    private readonly EmergencyKit kit;
    private PrintDocument? document;
    private IPrintDocumentSource? source;
    private FrameworkElement? page;

    public KitPrinter(nint hwnd, EmergencyKit kit)
    {
        this.hwnd = hwnd;
        this.kit = kit;
    }

    /// <summary>Opens the print dialog. Returns false if Windows has no print support here.</summary>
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

        var manager = PrintManagerInterop.GetForWindow(hwnd);
        manager.PrintTaskRequested += OnTaskRequested;
        try
        {
            return await PrintManagerInterop.ShowPrintUIForWindowAsync(hwnd);
        }
        finally
        {
            manager.PrintTaskRequested -= OnTaskRequested;
        }
    }

    private void OnTaskRequested(PrintManager sender, PrintTaskRequestedEventArgs args)
    {
        App.Log("print: task requested");
        var task = args.Request.CreatePrintTask("Keyshoal Emergency Kit", request => request.SetSource(source));
        task.Options.MediaSize = PrintMediaSize.Default;
        task.Options.Orientation = PrintOrientation.Portrait;
    }

    private FrameworkElement Page(PrintPageDescription description)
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
        page ??= Page(e.PrintTaskOptions.GetPageDescription(0));
        document!.AddPage(page);
        document.AddPagesComplete();
    }
}
