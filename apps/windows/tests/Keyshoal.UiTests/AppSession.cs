using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using FlaUI.Core;
using FlaUI.Core.AutomationElements;
using FlaUI.Core.Capturing;
using FlaUI.Core.Definitions;
using FlaUI.Core.Input;
using FlaUI.Core.WindowsAPI;
using FlaUI.UIA3;
using Application = FlaUI.Core.Application;

namespace Keyshoal.UiTests;

/// <summary>Test failure with a message for the log.</summary>
internal sealed class CheckFailed(string message) : Exception(message);

/// <summary>The runner cannot run this check; reported as SKIPPED, never as passed.</summary>
internal sealed class Skipped(string message) : Exception(message);

/// <summary>Where the packaged app is and where evidence goes.</summary>
internal sealed record TestContext(string AppExe, string Evidence, string Work)
{
    public string AppDir => Path.GetDirectoryName(AppExe)!;
    public string ChromeHost => Path.Combine(AppDir, "chrome", "keyshoal-chrome-host.exe");
}

/// <summary>
/// One running Keyshoal window with its own vault folder, driven through
/// UI Automation the way a person or a screen reader would.
/// </summary>
internal sealed class AppSession : IDisposable
{
    public const string Pass = "Synthetic automation fixture only";
    public const string NewPass = "Synthetic replacement fixture";
    public static readonly TimeSpan Wait = TimeSpan.FromSeconds(20);

    private static readonly UIA3Automation Automation = new();

    /// <summary>Sessions of the running scenario, for the failure report.</summary>
    public static readonly List<AppSession> Started = [];
    private readonly TestContext context;
    private Application? app;

    public AppSession(TestContext context, string name, string? dataDir = null, IDictionary<string, string>? env = null)
    {
        this.context = context;
        Name = name;
        DataDir = dataDir ?? Path.Combine(context.Work, name, "Keyshoal");
        Directory.CreateDirectory(Path.GetDirectoryName(DataDir)!);
        LogFile = Path.Combine(context.Evidence, "logs", name + ".log");
        Directory.CreateDirectory(Path.GetDirectoryName(LogFile)!);
        Env = env is null ? new Dictionary<string, string>() : new Dictionary<string, string>(env);
        Started.Add(this);
        Start();
    }

    private AppSession(TestContext context, string name, int pid)
    {
        this.context = context;
        Name = name;
        DataDir = "";
        LogFile = Path.Combine(context.Evidence, "logs", name + ".log");
        Env = [];
        app = Application.Attach(pid);
        Window = app.GetMainWindow(Automation, TimeSpan.FromSeconds(40))
            ?? throw new CheckFailed($"{Name}: the Keyshoal window did not appear.");
    }

    /// <summary>Drives a Keyshoal window another process started (tests/chrome-smoke-winui.mjs).</summary>
    public static AppSession Attach(TestContext context, string name, int pid) => new(context, name, pid);

    /// <summary>Leaves an attached app running.</summary>
    public void Detach()
    {
        app?.Dispose();
        app = null;
    }

    public string Name { get; }
    public string DataDir { get; }
    public string LogFile { get; }
    public Dictionary<string, string> Env { get; }
    public Window Window { get; private set; } = null!;
    public int ProcessId => app!.ProcessId;
    public nint Handle => Window.Properties.NativeWindowHandle.Value;

    public void Start()
    {
        var info = new ProcessStartInfo(context.AppExe) { UseShellExecute = false, WorkingDirectory = context.AppDir };
        info.Environment["KEYSHOAL_DATA_DIR"] = DataDir;
        foreach (var (key, value) in Env)
        {
            info.Environment[key] = value;
        }
        app = Application.Launch(info);
        // On a cold runner, UI Automation can time out (0x800705B4) while the
        // first window starts; keep asking until the deadline.
        var deadline = DateTime.UtcNow + TimeSpan.FromSeconds(40);
        Window? window = null;
        while (window is null && DateTime.UtcNow < deadline)
        {
            try
            {
                window = app.GetMainWindow(Automation, TimeSpan.FromSeconds(Math.Max(1, (deadline - DateTime.UtcNow).TotalSeconds)));
            }
            catch (Exception error) when (error is TimeoutException or System.Runtime.InteropServices.COMException)
            {
                Log("UI Automation timed out reaching the window; retrying");
                Thread.Sleep(500);
            }
        }
        Window = window ?? throw new CheckFailed($"{Name}: the Keyshoal window did not appear.");
        Log($"started pid {app.ProcessId}");
    }

    public void Log(string message) => Console.WriteLine($"[{DateTime.Now:HH:mm:ss}] {Name}: {message}");

    // --- Finding -----------------------------------------------------------

    public AutomationElement? TryFind(string automationId) =>
        Window.FindFirstDescendant(cf => cf.ByAutomationId(automationId));

    public AutomationElement Find(string automationId, TimeSpan? timeout = null)
    {
        return Until(() => TryFind(automationId), timeout, $"element '{automationId}'");
    }

    public AutomationElement FindByName(string name, ControlType? type = null, TimeSpan? timeout = null)
    {
        return Until(() => Window.FindFirstDescendant(cf =>
            type is { } t ? cf.ByName(name).And(cf.ByControlType(t)) : cf.ByName(name)), timeout, $"element named '{name}'");
    }

    public T Until<T>(Func<T?> probe, TimeSpan? timeout, string what) where T : class
    {
        var deadline = DateTime.UtcNow + (timeout ?? Wait);
        Exception? last = null;
        while (DateTime.UtcNow < deadline)
        {
            try
            {
                if (probe() is { } found)
                {
                    return found;
                }
            }
            catch (Exception error) when (error is not CheckFailed)
            {
                last = error;
            }
            Thread.Sleep(150);
        }
        try
        {
            SafeCapture.Screen(Path.Combine(context.Evidence, $"failed-{Name}-{DateTime.Now:HHmmss}.png"));
        }
        catch (Exception)
        {
        }
        CheckCrash();
        throw new CheckFailed($"{Name}: timed out waiting for {what}{(last is null ? "" : " (" + last.Message + ")")}");
    }

    public void WaitUntil(Func<bool> condition, string what, TimeSpan? timeout = null) =>
        Until(() => condition() ? (object)true : null, timeout, what);

    public void Gone(string automationId, TimeSpan? timeout = null) =>
        WaitUntil(() => TryFind(automationId) is null, $"'{automationId}' to go away", timeout);

    /// <summary>Throws if the app logged an unhandled exception or exited.</summary>
    public void CheckCrash()
    {
        if (File.Exists(LogFile) && File.ReadAllText(LogFile).Contains("Unhandled", StringComparison.Ordinal))
        {
            throw new CheckFailed($"{Name}: the app logged an unhandled exception; see {LogFile}.");
        }
        if (app is { HasExited: true })
        {
            throw new CheckFailed($"{Name}: the app exited with code {app.ExitCode}.");
        }
    }

    // --- Acting ------------------------------------------------------------

    public void Front()
    {
        try
        {
            Window.SetForeground();
        }
        catch (Exception)
        {
            Window.Focus();
        }
        Thread.Sleep(150);
    }

    public void Click(string automationId)
    {
        Log("click " + automationId);
        var element = Find(automationId);
        WaitUntil(() => element.IsEnabled, $"'{automationId}' to be enabled");
        Invoke(element);
    }

    public void ClickName(string name, ControlType? type = null) => Invoke(FindByName(name, type));

    public static void Invoke(AutomationElement element)
    {
        if (element.Patterns.Invoke.PatternOrDefault is { } invoke)
        {
            invoke.Invoke();
        }
        else if (element.Patterns.SelectionItem.PatternOrDefault is { } item)
        {
            item.Select();
        }
        else if (element.Patterns.Toggle.PatternOrDefault is { } toggle)
        {
            toggle.Toggle();
        }
        else
        {
            element.Click();
        }
        Thread.Sleep(120);
    }

    public void SetText(string automationId, string text)
    {
        Log("set " + automationId);
        var element = Find(automationId);
        if (element.Patterns.Value.PatternOrDefault is { } value && !value.IsReadOnly.Value)
        {
            value.SetValue(text);
        }
        else
        {
            TypeInto(element, text);
        }
        Thread.Sleep(80);
    }

    /// <summary>Password boxes take keystrokes only.</summary>
    public void TypeSecret(string automationId, string text)
    {
        Log("type into " + automationId);
        TypeInto(Find(automationId), text);
    }

    private void TypeInto(AutomationElement element, string text)
    {
        Front();
        element.Focus();
        element.Click();
        Keyboard.TypeSimultaneously(VirtualKeyShort.CONTROL, VirtualKeyShort.KEY_A);
        Keyboard.Press(VirtualKeyShort.DELETE);
        Keyboard.Type(text);
        Thread.Sleep(100);
    }

    public string Text(string automationId) => Read(Find(automationId));

    public static string Read(AutomationElement element)
    {
        if (element.Patterns.Value.PatternOrDefault is { } value)
        {
            return value.Value.Value ?? "";
        }
        return element.Name ?? "";
    }

    public void WaitText(string automationId, string contains, TimeSpan? timeout = null) =>
        WaitUntil(() => TryFind(automationId) is { } e && Read(e).Contains(contains, StringComparison.Ordinal),
            $"'{automationId}' to show '{contains}'", timeout);

    // --- Screens -------------------------------------------------------------

    public string SyncStatus() => TryFind("SyncStatusText")?.Name ?? "";

    public void WaitStatus(string contains, TimeSpan? timeout = null) =>
        WaitUntil(() => SyncStatus().Contains(contains, StringComparison.Ordinal), $"sync status '{contains}' (now '{SyncStatus()}')", timeout);

    public void Nav(string page)
    {
        var id = page switch { "Logins" => "NavLogins", "Devices" => "NavDevices", "Lock" => "NavLock", _ => null };
        var element = id is null
            ? Until(() => Window.FindFirstDescendant(cf => cf.ByName(page).And(cf.ByControlType(ControlType.ListItem))), null, page)
            : Find(id);
        Invoke(element);
    }

    public IReadOnlyList<string> Logins()
    {
        var list = Find("LoginList");
        return list.FindAllChildren(cf => cf.ByControlType(ControlType.ListItem)).Select(i => i.Name).ToList();
    }

    public void SelectLogin(string name)
    {
        var item = Until(() => Find("LoginList").FindFirstChild(cf => cf.ByName(name)), null, $"login '{name}' in the list");
        item.Patterns.SelectionItem.Pattern.Select();
        Thread.Sleep(150);
    }

    // --- Evidence ------------------------------------------------------------

    /// <summary>
    /// A PNG of the window. Elements in <paramref name="redact"/> hold random
    /// secrets (recovery key, setup code) and are painted over before saving.
    /// </summary>
    public void Shot(string file)
    {
        Front();
        Thread.Sleep(350);
        var window = VisibleFrame(Handle) ?? Window.BoundingRectangle;
        if (!SafeCapture.Window(Handle, window, Path.Combine(context.Evidence, file)))
        {
            throw new CheckFailed($"{Name}: could not take {file} safely.");
        }
        Log("screenshot " + file);
    }

    [System.Runtime.InteropServices.DllImport("dwmapi.dll")]
    private static extern int DwmGetWindowAttribute(nint hwnd, int attribute, out Rect value, int size);

    private struct Rect
    {
        public int Left, Top, Right, Bottom;
    }

    /// <summary>The window without its invisible resize borders.</summary>
    private static Rectangle? VisibleFrame(nint hwnd)
    {
        if (DwmGetWindowAttribute(hwnd, 9 /* DWMWA_EXTENDED_FRAME_BOUNDS */, out var r, System.Runtime.InteropServices.Marshal.SizeOf<Rect>()) != 0)
        {
            return null;
        }
        return Rectangle.FromLTRB(r.Left, r.Top, r.Right, r.Bottom);
    }

    public void Close()
    {
        if (app is null)
        {
            return;
        }
        var pid = app.ProcessId;
        try
        {
            using var process = Process.GetProcessById(pid);
            if (!process.HasExited)
            {
                process.CloseMainWindow();
                if (!process.WaitForExit(8000))
                {
                    process.Kill();
                    process.WaitForExit(5000);
                }
            }
            else
            {
                Log($"had already exited with code {process.ExitCode}");
            }
        }
        catch (Exception error) when (error is ArgumentException or InvalidOperationException or System.ComponentModel.Win32Exception)
        {
            Log("had already exited");
        }
        app.Dispose();
        app = null;
    }

    /// <summary>For a failed scenario: is the app still running, and what did it log?</summary>
    public void Report()
    {
        try
        {
            Log(app is null ? "closed" : app.HasExited ? $"EXITED with code {app.ExitCode}" : "still running");
        }
        catch (Exception error)
        {
            Log("state unknown: " + error.Message);
        }
        if (File.Exists(LogFile))
        {
            Console.WriteLine(File.ReadAllText(LogFile));
        }
    }

    public void Dispose() => Close();
}
