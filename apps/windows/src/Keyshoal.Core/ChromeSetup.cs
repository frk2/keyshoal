using System.Runtime.Versioning;
using Microsoft.Win32;

namespace Keyshoal.Core;

/// <summary>
/// Registers the relay with Chrome for this user, each time the app starts.
/// The ZIP's <c>chrome</c> folder holds the host manifest
/// <c>com.keyshoal.desktop.json</c> (written by <c>apps/windows/scripts/build.ps1</c>)
/// for the extension's fixed ID, with the relay's path relative to that folder.
/// Chrome finds it through the default value of
/// <c>HKCU\Software\Google\Chrome\NativeMessagingHosts\com.keyshoal.desktop</c>,
/// which this sets to the manifest's full path. Rewriting it at each start keeps
/// it right after the folder moves. No elevation is needed.
/// </summary>
public static class ChromeSetup
{
    public const string HostName = "com.keyshoal.desktop";
    public const string RegistryKey = @"Software\Google\Chrome\NativeMessagingHosts\" + HostName;

    /// <summary>The host manifest in the app's <c>chrome</c> folder.</summary>
    public static string ManifestPath(string chromeDir) => Path.Combine(chromeDir, HostName + ".json");

    /// <summary>The unpacked extension, for Load unpacked.</summary>
    public static string ExtensionPath(string chromeDir) => Path.Combine(chromeDir, "extension");

    /// <summary>
    /// Points Chrome at this copy's host manifest. Returns null when Chrome is
    /// registered, or why it is not.
    /// </summary>
    [SupportedOSPlatform("windows")]
    public static string? Register(string chromeDir)
    {
        var manifest = ManifestPath(chromeDir);
        if (!File.Exists(manifest) || !File.Exists(Path.Combine(chromeDir, "keyshoal-chrome-host.exe")))
        {
            return "The Chrome helper is missing from this copy of Keyshoal.";
        }
        try
        {
            using var key = Registry.CurrentUser.CreateSubKey(RegistryKey, writable: true);
            if (!string.Equals(key.GetValue(null) as string, manifest, StringComparison.Ordinal))
            {
                key.SetValue(null, manifest, RegistryValueKind.String);
            }
            return null;
        }
        catch (Exception error) when (error is UnauthorizedAccessException or IOException or System.Security.SecurityException)
        {
            return "Keyshoal could not register with Chrome: " + error.Message;
        }
    }

    /// <summary>The line under "Extension" in Settings.</summary>
    public static string ConnectionText(DateTime? lastRequest) => lastRequest is { } at
        ? "Connected · last request at " + at.ToLocalTime().ToString("HH:mm:ss", System.Globalization.CultureInfo.InvariantCulture)
        : "Chrome hasn't connected since Keyshoal started.";
}
