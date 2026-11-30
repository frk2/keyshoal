using System.Text.Json;

namespace Keyshoal.Core;

/// <summary>Device-local preferences, separate from the vault and its sync data.</summary>
public sealed record LockOptions
{
    public bool ScreenLock { get; init; } = true;
    public bool Sleep { get; init; }
    public bool Inactivity { get; init; }

    public bool IdleExpired(TimeSpan idle) => Inactivity && idle >= TimeSpan.FromHours(1);

    private static string FileName(string directory) => Path.Combine(directory, "vault-lock.json");

    public static LockOptions Load(string directory)
    {
        try
        {
            return JsonSerializer.Deserialize<LockOptions>(File.ReadAllText(FileName(directory))) ?? new();
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or JsonException)
        {
            return new();
        }
    }

    public void Save(string directory)
    {
        var destination = FileName(directory);
        var temporary = destination + "." + Guid.NewGuid().ToString("N") + ".tmp";
        try
        {
            File.WriteAllText(temporary, JsonSerializer.Serialize(this));
            File.Move(temporary, destination, overwrite: true);
        }
        finally
        {
            File.Delete(temporary);
        }
    }
}
