using System.Diagnostics;

namespace Keyshoal.UiTests;

internal static class Program
{
    /// <summary>
    /// Keyshoal.UiTests -app dist\keyshoal-winui-x64\Keyshoal.exe -evidence build\winui-evidence [scenario ...]
    /// Runs every scenario when none is named. Exit code 0 only when all pass.
    /// </summary>
    [STAThread]
    private static int Main(string[] args)
    {
        if (args.Length > 0 && args[0] == "drive")
        {
            return Drive.Run(args);
        }
        string? appExe = null;
        string? evidence = null;
        var names = new List<string>();
        for (var i = 0; i < args.Length; i++)
        {
            switch (args[i])
            {
                case "-app":
                    appExe = Path.GetFullPath(args[++i]);
                    break;
                case "-evidence":
                    evidence = Path.GetFullPath(args[++i]);
                    break;
                default:
                    names.Add(args[i]);
                    break;
            }
        }
        if (appExe is null || evidence is null || !File.Exists(appExe))
        {
            Console.Error.WriteLine("Usage: Keyshoal.UiTests -app <Keyshoal.exe> -evidence <dir> [scenario ...]");
            return 2;
        }
        Directory.CreateDirectory(Path.Combine(evidence, "logs"));
        var work = Path.Combine(Path.GetTempPath(), "ks-ui-" + Guid.NewGuid().ToString("N")[..8]);
        Directory.CreateDirectory(work);
        var context = new TestContext(appExe, evidence, work);
        if (names.Count == 0)
        {
            names.AddRange(Scenarios.All.Keys);
        }
        var failed = new List<string>();
        var skipped = new List<string>();
        foreach (var name in names)
        {
            if (!Scenarios.All.TryGetValue(name, out var scenario))
            {
                Console.Error.WriteLine("Unknown scenario " + name);
                return 2;
            }
            Console.WriteLine($"=== {name}");
            var clock = Stopwatch.StartNew();
            try
            {
                scenario(context);
                Console.WriteLine($"=== {name} passed in {clock.Elapsed.TotalSeconds:F0} s");
            }
            catch (Skipped skip)
            {
                skipped.Add(name);
                Console.WriteLine($"=== {name} SKIPPED: {skip.Message}");
            }
            catch (Exception error)
            {
                failed.Add(name);
                Console.WriteLine($"=== {name} FAILED after {clock.Elapsed.TotalSeconds:F0} s: {error.Message}");
                Console.WriteLine(error.StackTrace);
                foreach (var session in AppSession.Started)
                {
                    session.Report();
                }
                try
                {
                    SafeCapture.Screen(Path.Combine(evidence, $"failed-{name}.png"));
                }
                catch (Exception)
                {
                }
            }
            AppSession.Started.Clear();
            KillLeftovers();
        }
        if (skipped.Count > 0)
        {
            Console.WriteLine("Skipped on this runner: " + string.Join(", ", skipped));
        }
        Console.WriteLine(failed.Count == 0 ? "No UI scenario failed." : "Failed: " + string.Join(", ", failed));
        return failed.Count == 0 ? 0 : 1;
    }

    private static void KillLeftovers()
    {
        foreach (var process in Process.GetProcessesByName("Keyshoal"))
        {
            try
            {
                process.Kill();
                process.WaitForExit(5000);
            }
            catch (Exception)
            {
            }
        }
    }
}
