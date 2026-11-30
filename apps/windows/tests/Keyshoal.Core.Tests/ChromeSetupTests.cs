using Microsoft.Win32;
using Xunit;

namespace Keyshoal.Core.Tests;

public sealed class ChromeSetupTests
{
    [Fact]
    public void ConnectionTexts()
    {
        Assert.Equal("Chrome hasn't connected since Keyshoal started.", ChromeSetup.ConnectionText(null));
        var at = new DateTime(2026, 11, 29, 14, 2, 9, DateTimeKind.Local).ToUniversalTime();
        Assert.Equal("Connected · last request at 14:02:09", ChromeSetup.ConnectionText(at));
    }

    [Fact]
    public void ManifestAndExtensionSitInTheChromeFolder()
    {
        var dir = Path.Combine("C:", "Keyshoal", "chrome");
        Assert.Equal(Path.Combine(dir, "com.keyshoal.desktop.json"), ChromeSetup.ManifestPath(dir));
        Assert.Equal(Path.Combine(dir, "extension"), ChromeSetup.ExtensionPath(dir));
    }

    /// <summary>Writes the real HKCU key, then puts back what was there.</summary>
    [Fact]
    public void RegistersThisCopysManifestForTheUser()
    {
        if (!OperatingSystem.IsWindows())
        {
            return;
        }
        var dir = Directory.CreateTempSubdirectory("ks-chrome-").FullName;
        string? before;
        using (var key = Registry.CurrentUser.OpenSubKey(ChromeSetup.RegistryKey))
        {
            before = key?.GetValue(null) as string;
        }
        try
        {
            Assert.Equal("The Chrome helper is missing from this copy of Keyshoal.", ChromeSetup.Register(dir));
            File.WriteAllText(ChromeSetup.ManifestPath(dir), "{}");
            File.WriteAllBytes(Path.Combine(dir, "keyshoal-chrome-host.exe"), []);
            Assert.Null(ChromeSetup.Register(dir));
            using var key = Registry.CurrentUser.OpenSubKey(ChromeSetup.RegistryKey);
            Assert.Equal(ChromeSetup.ManifestPath(dir), key?.GetValue(null) as string);
            // Again, as at the next start: still registered.
            Assert.Null(ChromeSetup.Register(dir));
        }
        finally
        {
            if (before is null)
            {
                Registry.CurrentUser.DeleteSubKeyTree(ChromeSetup.RegistryKey, throwOnMissingSubKey: false);
            }
            else
            {
                using var key = Registry.CurrentUser.CreateSubKey(ChromeSetup.RegistryKey);
                key.SetValue(null, before);
            }
            Directory.Delete(dir, recursive: true);
        }
    }
}
