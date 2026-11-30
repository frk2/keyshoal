using Keyshoal.Ffi;
using Xunit;

namespace Keyshoal.Core.Tests;

public sealed class LabelTests
{
    private static SyncStatus Status(SyncMode mode, uint peers = 0, uint matched = 0) =>
        new(mode, peers, matched, null, 1, true, peers);

    [Fact]
    public void SyncTexts()
    {
        Assert.Equal("Synced · 2 devices", Labels.Sync(Status(SyncMode.Synced, 2, 2), false, 0));
        Assert.Equal("Synced · 1 device · 1 conflict", Labels.Sync(Status(SyncMode.Synced, 1, 1), false, 1));
        Assert.Equal("Syncing · 1 of 2 devices up to date", Labels.Sync(Status(SyncMode.Pending, 2, 1), false, 0));
        Assert.Equal("Offline", Labels.Sync(Status(SyncMode.Offline), false, 0));
        Assert.Equal("Sync paused · 2 conflicts", Labels.Sync(Status(SyncMode.Offline), true, 2));
        Assert.Equal("Locked", Labels.Sync(Status(SyncMode.Paused), true, 3));
        Assert.Equal("Sync unavailable", Labels.Sync(Status(SyncMode.Unavailable), false, 0));
    }

    [Fact]
    public void ChromeTexts()
    {
        Assert.Equal("Chrome added “New account”.", Labels.ChromeAdded(["New account"]));
        Assert.Equal("Chrome added 2 logins: “A”, “B”.", Labels.ChromeAdded(["A", "B"]));
        Assert.Equal("Chrome can add logins and remember sign-in forms.", Labels.ChromeWrites(true));
        Assert.Equal("Chrome can no longer add logins or remember sign-in forms.", Labels.ChromeWrites(false));
    }

    [Fact]
    public void KitCheckCountsFromOne() =>
        Assert.Equal("Type groups 4 and 11 from your kit.", Labels.KitCheck([3, 10]));

    [Fact]
    public void QrHasAQuietZone()
    {
        var qr = QrMatrix.Encode("keyshoal-recovery:0123456789ABCDEFGHJKMNPQRSTVWXYZ0123456789ABCDEFGHJKMNPQRS");
        Assert.True(qr.Size >= 29);
        for (var i = 0; i < qr.Size; i++)
        {
            Assert.False(qr[0, i]);
            Assert.False(qr[i, 0]);
        }
        Assert.True(qr[4, 4]);
    }
}
