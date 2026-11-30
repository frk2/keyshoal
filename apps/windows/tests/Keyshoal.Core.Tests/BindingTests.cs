using Keyshoal.Ffi;
using Xunit;
using Vault = Keyshoal.Ffi.Keyshoal;

namespace Keyshoal.Core.Tests;

/// <summary>
/// The binding spike: the uniffi-bindgen-cs bindings load keyshoal_ffi and
/// round-trip every kind of value the app uses. Fixed test secrets only.
/// </summary>
public sealed class BindingTests : IDisposable
{
    internal const string Pass = "Synthetic automation fixture only";
    internal const string NewPass = "Synthetic replacement fixture";
    private readonly List<string> dirs = [];

    internal string TempDir()
    {
        var dir = Path.Combine(Path.GetTempPath(), "ks-cs-" + Guid.NewGuid().ToString("N")[..12]);
        dirs.Add(dir);
        return dir;
    }

    public void Dispose()
    {
        foreach (var dir in dirs)
        {
            try { Directory.Delete(dir, true); } catch (IOException) { } catch (UnauthorizedAccessException) { }
        }
    }

    [Fact]
    public void CreateLockUnlockRoundTrip()
    {
        using var vault = new Vault(TempDir());
        Assert.Equal(VaultState.NoVault, vault.State());
        var kit = vault.Create(Pass, "Personal vault");
        Assert.Equal(VaultState.Unlocked, vault.State());
        Assert.Equal("Personal vault", kit.VaultName);
        Assert.Equal(14, kit.Groups.Length);
        Assert.All(kit.Groups, g => Assert.Matches("^[0-9A-HJKMNP-TV-Z]{4}$", g));
        Assert.Equal(string.Join("-", kit.Groups), kit.RecoveryKey);
        Assert.StartsWith("keyshoal-recovery:", kit.QrPayload);

        var positions = vault.KitCheckPositions();
        Assert.Equal(2, positions.Length);
        Assert.NotEqual(positions[0], positions[1]);
        Assert.True(vault.CheckKitGroups(positions, positions.Select(p => kit.Groups[p]).ToArray()));
        Assert.False(vault.CheckKitGroups(positions, ["0000", "0000"]));

        var id = vault.Save(new LoginInput("GitHub", "https://github.com/login", "demo-login", "fixture-password-1"), null);
        vault.Lock();
        Assert.Equal(VaultState.Locked, vault.State());
        Assert.Throws<KeyshoalException.Locked>(() => vault.List());
        var wrong = Assert.Throws<KeyshoalException.WrongPassphrase>(() => vault.Unlock("Not the fixture passphrase"));
        Assert.Equal("Wrong passphrase.", wrong.Message);
        vault.Unlock(Pass);

        var list = vault.List();
        var entry = Assert.Single(list);
        Assert.Equal(id, entry.Id);
        Assert.Equal("https://github.com", entry.Origin);
        Assert.False(entry.Conflict);
        Assert.Equal("fixture-password-1", vault.Reveal(id, null));
        Assert.Single(vault.Search("git"));
        Assert.Empty(vault.Search("nothing"));
    }

    [Fact]
    public void IdentityRoundTripsAndReachesChromeOnlyByItsAction()
    {
        using var vault = new Vault(TempDir());
        vault.Create(Pass, "Personal vault");
        Assert.Equal(new Identity("", "", ""), vault.Identity());
        var bad = Assert.Throws<KeyshoalException.Input>(() => vault.SetIdentity(new Identity("", "", "not an email")));
        Assert.Equal("Enter an email address like name@example.com, or leave it empty.", bad.Message);
        vault.SetIdentity(new Identity(" Sam ", "Rivera", "sam@example.test"));
        Assert.Equal(new Identity("Sam", "Rivera", "sam@example.test"), vault.Identity());
        Assert.Equal("{\"email\":\"sam@example.test\",\"family\":\"Rivera\",\"given\":\"Sam\"}",
            vault.FillAnswer("{\"action\":\"identity\",\"origin\":\"https://example.test\"}"));
        Assert.Contains("\"hasIdentity\":true", vault.FillAnswer("{\"action\":\"list\",\"origin\":\"https://example.test\"}"));
    }

    [Fact]
    public void ReopenRecoverChangeAndDelete()
    {
        var dir = TempDir();
        string recovery;
        using (var vault = new Vault(dir))
        {
            recovery = vault.Create(Pass, "Personal vault").RecoveryKey;
        }
        using (var vault = new Vault(dir))
        {
            Assert.Equal(VaultState.Locked, vault.State());
            KeyshoalFfiMethods.CheckRecoveryKey(recovery);
            Assert.Throws<KeyshoalException.Input>(() => KeyshoalFfiMethods.CheckRecoveryKey("0000-0000"));
            vault.Recover(recovery, NewPass);
            Assert.Equal(VaultState.Unlocked, vault.State());
            vault.Lock();
            Assert.Throws<KeyshoalException.WrongPassphrase>(() => vault.Unlock(Pass));
            vault.Unlock(NewPass);
            vault.ChangePassphrase(NewPass, Pass);
            Assert.False(vault.PassphraseStatus().UpdatedFromSync);
            var rotated = vault.RotateRecoveryKey(Pass);
            Assert.NotEqual(recovery, rotated.Kit.RecoveryKey);
            vault.DeleteVault();
            Assert.Equal(VaultState.NoVault, vault.State());
        }
    }

    [Fact]
    public void FreeFunctions()
    {
        var password = KeyshoalFfiMethods.GeneratePassword(24);
        Assert.Equal(24, password.Length);
        Assert.Equal("https://example.com", KeyshoalFfiMethods.NormalizeOrigin("https://example.com/a?b"));
        Assert.Throws<KeyshoalException.Input>(() => KeyshoalFfiMethods.NormalizeOrigin("ftp://example.com"));
        Assert.False(string.IsNullOrEmpty(KeyshoalFfiMethods.CoreVersion()));
    }

    [Fact]
    public void FillAnswerWhileLocked()
    {
        using var vault = new Vault(TempDir());
        var reply = vault.FillAnswer("{\"type\":\"list\",\"origin\":\"https://example.com\"}");
        Assert.Contains("error", reply);
    }

    [Fact]
    public void ChromeAddsALoginTheAppIsToldAbout()
    {
        using var vault = new Vault(TempDir());
        vault.Create(Pass, "Personal vault");
        Assert.True(vault.ChromeWritesAllowed());
        var reply = vault.FillAnswer("{\"action\":\"create\",\"origin\":\"https://example.com\",\"title\":\"Example\",\"username\":\"me\"}");
        Assert.Contains("\"password\":", reply);
        var login = Assert.Single(vault.List());
        Assert.Equal(("Example", "https://example.com", "me"), (login.Title, login.Origin, login.Username));
        Assert.Equal(28, vault.Reveal(login.Id, null).Length);
        Assert.Equal(["Chrome added “Example”."], vault.TakeChromeNotices());
        var first = vault.Reveal(login.Id, null);
        var changed = vault.FillAnswer("{\"action\":\"update\",\"origin\":\"https://example.com\",\"id\":\"" + login.Id + "\"}");
        Assert.Contains(first, changed);
        var history = Assert.Single(vault.PasswordHistory(login.Id, null));
        Assert.Equal(first, history.Password);
        Assert.DoesNotContain(first, history.ToString());
        Assert.Equal(["Chrome changed the password of “Example”."], vault.TakeChromeNotices());
        Assert.Empty(vault.TakeChromeNotices());
        vault.SetChromeWritesAllowed(false);
        Assert.False(vault.ChromeWritesAllowed());
        Assert.Contains("turned off", vault.FillAnswer("{\"action\":\"create\",\"origin\":\"https://example.com\",\"title\":\"x\",\"username\":\"other\"}"));
        Assert.Single(vault.List());
    }

    [Fact]
    public void SyncSessionsMoveLoginsAndMakeConflicts()
    {
        using var a = new Vault(TempDir());
        using var b = new Vault(TempDir());
        a.Create(Pass, "Personal vault");
        var id = a.Save(new LoginInput("Bank", "https://bank.example", "me", "fixture-password-a"), null);
        b.Join(a.SetupCode(), Pass);
        Exchange(a, b);
        Assert.Equal("fixture-password-a", b.Reveal(id, null));
        Assert.Equal(SyncMode.Synced, a.SyncStatus().Mode);

        a.Save(new LoginInput("Bank", "https://bank.example", "me", "fixture-password-a2"), id);
        b.Save(new LoginInput("Bank (peer)", "https://bank.example", "me", "fixture-password-b2"), id);
        Exchange(a, b);
        var summary = Assert.Single(a.List());
        Assert.True(summary.Conflict);
        var versions = a.Versions(id);
        Assert.Equal(2, versions.Length);
        var peer = versions.Single(v => v.Title == "Bank (peer)");
        Assert.Equal("fixture-password-b2", a.Reveal(id, peer.Version));
        a.ResolveConflict(id, peer.Version, summary.Stamp);
        Assert.False(Assert.Single(a.List()).Conflict);
    }

    [Fact]
    public void LanRunsOnlyWhileUnlocked()
    {
        using var vault = new Vault(TempDir());
        vault.Create(Pass, "Personal vault");
        vault.LanStart();
        try
        {
            Assert.True(vault.SyncStatus().LanRunning);
            vault.Lock();
            Assert.False(vault.SyncStatus().LanRunning);
            Assert.Equal(SyncMode.Paused, vault.SyncStatus().Mode);
            vault.Unlock(Pass);
            Assert.True(vault.SyncStatus().LanRunning);
            Assert.Equal(0u, vault.PassphraseStatus().InvalidChanges);
        }
        finally
        {
            vault.LanStop();
        }
        Assert.False(vault.SyncStatus().LanRunning);
    }

    [Fact]
    public async Task ALockDuringUnlockCancelsItWithLocked()
    {
        using var vault = new Vault(TempDir());
        vault.Create(Pass, "Personal vault");
        vault.Lock();
        var cancelled = false;
        for (var attempt = 0; attempt < 5 && !cancelled; attempt++)
        {
            var unlock = Task.Run(() => vault.Unlock(Pass));
            Thread.Sleep(20);
            vault.Lock();
            try
            {
                await unlock;
                vault.Lock(); // The unlock finished first; try again.
            }
            catch (KeyshoalException.Locked)
            {
                cancelled = true;
            }
            Assert.Equal(VaultState.Locked, vault.State());
        }
        Assert.True(cancelled, "A lock during the unlock KDF never cancelled it.");
        vault.Unlock(Pass);
        Assert.Equal(VaultState.Unlocked, vault.State());
    }

    /// <summary>Runs one exchange in memory, as the LAN transport would over TCP.</summary>
    internal static void Exchange(Vault initiator, Vault responder)
    {
        using var left = initiator.SyncInitiate("peer-b");
        using var right = responder.SyncRespond();
        for (var round = 0; round < 64 && !(left.IsFinished() && right.IsFinished()); round++)
        {
            while (left.NextPacket() is { } packet)
            {
                Assert.True((ulong)packet.Length <= right.MaxIncoming());
                right.Receive(packet);
            }
            while (right.NextPacket() is { } packet)
            {
                Assert.True((ulong)packet.Length <= left.MaxIncoming());
                left.Receive(packet);
            }
        }
        Assert.True(left.IsFinished() && right.IsFinished());
    }
}
