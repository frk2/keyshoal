using System.Security.Cryptography;
using System.Text;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Markup;
using Microsoft.UI.Xaml.XamlTypeInfo;
using Microsoft.Windows.AppLifecycle;

namespace Keyshoal.App;

/// <summary>
/// The WinUI application, without App.xaml: it merges the Fluent control
/// resources itself and resolves XAML types through the controls' metadata
/// provider, as the XAML compiler's generated code would.
/// </summary>
internal sealed partial class App : Application, IXamlMetadataProvider
{
    private readonly XamlControlsXamlMetaDataProvider provider = new();
    private readonly AppInstance instance;
    private MainWindow? window;

    public App(AppInstance instance)
    {
        this.instance = instance;
        UnhandledException += (_, e) => Log("Unhandled (XAML): " + e.Exception);
        AppDomain.CurrentDomain.UnhandledException += (_, e) => Log("Unhandled (domain): " + e.ExceptionObject);
        TaskScheduler.UnobservedTaskException += (_, e) => Log("Unhandled (task): " + e.Exception);
    }

    public IXamlType GetXamlType(Type type) => provider.GetXamlType(type);

    public IXamlType GetXamlType(string fullName) => provider.GetXamlType(fullName);

    public XmlnsDefinition[] GetXmlnsDefinitions() => provider.GetXmlnsDefinitions();

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        Log("launched");
        Resources.MergedDictionaries.Add(new XamlControlsResources());
        var controller = new AppController(DispatcherQueue.GetForCurrentThread());
        controller.Open(Path.Combine(AppContext.BaseDirectory, "chrome", "keyshoal-chrome-host.exe"));
        window = new MainWindow(controller);
        instance.Activated += (_, _) => window.DispatcherQueue.TryEnqueue(window.BringToFront);
        window.Activate();
    }

    /// <summary>
    /// Debug builds only: breadcrumbs to the file KEYSHOAL_LOG names. Release
    /// builds have no test hooks; .NET writes their crashes to the Windows
    /// Application event log. Messages never hold secrets.
    /// </summary>
    [System.Diagnostics.Conditional("DEBUG")]
    internal static void Log(string message)
    {
        var path = Environment.GetEnvironmentVariable("KEYSHOAL_LOG");
        if (string.IsNullOrEmpty(path))
        {
            return;
        }
        try
        {
            File.AppendAllText(path, $"{DateTime.UtcNow:O} {message}{Environment.NewLine}");
        }
        catch (IOException)
        {
        }
    }
}

internal static class Program
{
    /// <summary>
    /// One window per vault folder: a second launch for the same folder
    /// brings the first window forward and exits.
    /// </summary>
    [STAThread]
    private static int Main()
    {
        try
        {
            return Run();
        }
        catch (Exception error)
        {
            App.Log("Unhandled (main): " + error);
            throw;
        }
    }

    private static int Run()
    {
        WinRT.ComWrappersSupport.InitializeComWrappers();
        // The same resolved path the vault opens, so two spellings of one
        // folder cannot open two windows on one vault.
        string folder;
        try
        {
            folder = Keyshoal.Core.VaultDirectory.Resolve(
                Environment.GetEnvironmentVariable("KEYSHOAL_DATA_DIR"),
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData));
        }
        catch (Keyshoal.Core.VaultAccessException)
        {
            folder = "invalid";
        }
        var key = "Keyshoal-" + Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(folder.ToUpperInvariant())))[..24];
        var instance = AppInstance.FindOrRegisterForKey(key);
        if (!instance.IsCurrent)
        {
            var activation = AppInstance.GetCurrent().GetActivatedEventArgs();
            var redirect = new Thread(() => instance.RedirectActivationToAsync(activation).AsTask().Wait(TimeSpan.FromSeconds(5)));
            redirect.Start();
            redirect.Join();
            return 0;
        }
        Application.Start(_ =>
        {
            SynchronizationContext.SetSynchronizationContext(
                new DispatcherQueueSynchronizationContext(DispatcherQueue.GetForCurrentThread()));
            GC.KeepAlive(new App(instance));
        });
        return 0;
    }
}
