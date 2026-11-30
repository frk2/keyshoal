using Keyshoal.Core;
using Xunit;

namespace Keyshoal.Core.Tests;

public sealed class LockOptionsTests
{
    [Fact]
    public void OnlyScreenLockIsOnByDefault()
    {
        var settings = new LockOptions();
        Assert.True(settings.ScreenLock);
        Assert.False(settings.Sleep);
        Assert.False(settings.IdleExpired(TimeSpan.FromHours(2)));
        settings = settings with { Inactivity = true };
        Assert.False(settings.IdleExpired(TimeSpan.FromMinutes(59)));
        Assert.True(settings.IdleExpired(TimeSpan.FromHours(1)));
    }

    [Fact]
    public void OptionsPersistAndInvalidFileFallsBackToDefaults()
    {
        var directory = Path.Combine(Path.GetTempPath(), "keyshoal-options-" + Guid.NewGuid());
        Directory.CreateDirectory(directory);
        try
        {
            Assert.Equal(new LockOptions(), LockOptions.Load(directory));
            var selected = new LockOptions { ScreenLock = false, Sleep = true, Inactivity = true };
            selected.Save(directory);
            Assert.Equal(selected, LockOptions.Load(directory));
            File.WriteAllText(Path.Combine(directory, "vault-lock.json"), "invalid");
            Assert.Equal(new LockOptions(), LockOptions.Load(directory));
        }
        finally
        {
            Directory.Delete(directory, recursive: true);
        }
    }
}
