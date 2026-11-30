using System.Globalization;
using Keyshoal.Ffi;

namespace Keyshoal.Core;

/// <summary>Texts the window shows for the core's state. Kept here so they are tested.</summary>
public static class Labels
{
    public static string Devices(uint count) => count == 1 ? "1 device" : $"{count} devices";

    /// <summary>The notice for logins Chrome added, as the GTK app words it.</summary>
    public static string ChromeAdded(IReadOnlyList<string> titles) => titles.Count == 1
        ? $"Chrome added “{titles[0]}”."
        : $"Chrome added {titles.Count} logins: {string.Join(", ", titles.Select(t => $"“{t}”"))}.";

    public static string ChromeWrites(bool allowed) => allowed
        ? "Chrome can add logins and remember sign-in forms."
        : "Chrome can no longer add logins or remember sign-in forms.";

    /// <summary>The title bar's sync status, such as "Synced · 2 devices".</summary>
    public static string Sync(SyncStatus status, bool pausedByUser, int conflicts)
    {
        var text = status.Mode switch
        {
            SyncMode.Paused => "Locked",
            _ when pausedByUser => "Sync paused",
            SyncMode.Unavailable => "Sync unavailable",
            SyncMode.Offline => "Offline",
            SyncMode.Synced => "Synced · " + Devices(status.Peers),
            SyncMode.Pending => $"Syncing · {status.Matched} of {Devices(status.Peers)} up to date",
            _ => "Offline",
        };
        if (conflicts > 0 && status.Mode != SyncMode.Paused)
        {
            text += conflicts == 1 ? " · 1 conflict" : $" · {conflicts} conflicts";
        }
        return text;
    }

    /// <summary>The colour role of the status dot.</summary>
    public static string SyncTone(SyncStatus status, bool pausedByUser) => status.Mode switch
    {
        SyncMode.Synced when !pausedByUser => "good",
        SyncMode.Pending when !pausedByUser => "busy",
        SyncMode.Unavailable when !pausedByUser => "bad",
        _ => "idle",
    };

    public static string LastSync(ulong? ms, DateTimeOffset now)
    {
        if (ms is not { } value)
        {
            return "Not synced yet";
        }
        var at = DateTimeOffset.FromUnixTimeMilliseconds((long)value);
        var ago = now - at;
        if (ago < TimeSpan.FromSeconds(10))
        {
            return "Last synced just now";
        }
        if (ago < TimeSpan.FromMinutes(1))
        {
            return $"Last synced {(int)ago.TotalSeconds} s ago";
        }
        return "Last synced " + at.ToLocalTime().ToString("g", CultureInfo.CurrentCulture);
    }

    public static string Date(ulong ms) =>
        DateTimeOffset.FromUnixTimeMilliseconds((long)ms).ToLocalTime().ToString("d MMMM yyyy", CultureInfo.CurrentCulture);

    /// <summary>"Type groups 4 and 11 from your kit." Positions are 0-based; people count from 1.</summary>
    public static string KitCheck(IReadOnlyList<uint> positions) =>
        $"Type groups {positions[0] + 1} and {positions[1] + 1} from your kit.";

    public static string Versions(int count) => count == 1 ? "1 version" : $"{count} versions";
}
