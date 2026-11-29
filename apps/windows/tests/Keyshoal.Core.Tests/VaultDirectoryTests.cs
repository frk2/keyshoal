using System.Runtime.Versioning;
using System.Security.AccessControl;
using System.Security.Principal;
using Xunit;

namespace Keyshoal.Core.Tests;

public sealed class WindowsFactAttribute : FactAttribute
{
    public WindowsFactAttribute()
    {
        if (!OperatingSystem.IsWindows())
        {
            Skip = "Windows ACLs";
        }
    }
}

public sealed class VaultDirectoryTests : IDisposable
{
    private readonly string parent = Path.Combine(Path.GetTempPath(), "ks-acl-" + Guid.NewGuid().ToString("N")[..12]);

    public VaultDirectoryTests() => Directory.CreateDirectory(parent);

    public void Dispose()
    {
        try { Directory.Delete(parent, true); } catch (IOException) { } catch (UnauthorizedAccessException) { }
    }

    [Fact]
    public void ResolveNeedsALocalDrivePath()
    {
        Assert.Throws<VaultAccessException>(() => VaultDirectory.Resolve(@"\\server\share\Keyshoal", null));
        Assert.Throws<VaultAccessException>(() => VaultDirectory.Resolve("relative", null));
        Assert.Throws<VaultAccessException>(() => VaultDirectory.Resolve(null, null));
        if (OperatingSystem.IsWindows())
        {
            Assert.Equal(@"C:\Users\me\AppData\Local\Keyshoal", VaultDirectory.Resolve(null, @"C:\Users\me\AppData\Local"));
            Assert.Equal(@"D:\Vaults\Test", VaultDirectory.Resolve(@"D:\Vaults\Test\", null));
            Assert.Throws<VaultAccessException>(() => VaultDirectory.Resolve(@"C:\", null));
        }
    }

    [WindowsFact]
    [SupportedOSPlatform("windows")]
    public void CreatesAProtectedDirectoryAndPrivateFiles()
    {
        var dir = Path.Combine(parent, "Keyshoal");
        VaultDirectory.PreparePrivate(dir);
        var user = VaultDirectory.CurrentUser();
        var security = new DirectoryInfo(dir).GetAccessControl();
        Assert.True(security.AreAccessRulesProtected);
        Assert.Equal(user, security.GetOwner(typeof(SecurityIdentifier)));
        VaultDirectory.PreparePrivate(dir);

        // A file the core writes inherits the directory's two grants.
        using (var vault = new Ffi.Keyshoal(dir))
        {
            vault.Create(BindingTests.Pass, "Personal vault");
        }
        VaultDirectory.CheckVaultFiles(dir);
        Assert.True(File.Exists(Path.Combine(dir, "keyshoal-v3.vault")));
    }

    [WindowsFact]
    [SupportedOSPlatform("windows")]
    public void RefusesAVaultFileSharedWithOthers()
    {
        var dir = Path.Combine(parent, "Keyshoal");
        VaultDirectory.PreparePrivate(dir);
        using (var vault = new Ffi.Keyshoal(dir))
        {
            vault.Create(BindingTests.Pass, "Personal vault");
        }
        var file = new FileInfo(Path.Combine(dir, "keyshoal-v3.keys"));
        var security = file.GetAccessControl();
        security.AddAccessRule(new FileSystemAccessRule(
            new SecurityIdentifier(WellKnownSidType.BuiltinUsersSid, null), FileSystemRights.Read, AccessControlType.Allow));
        file.SetAccessControl(security);
        var error = Assert.Throws<VaultAccessException>(() => VaultDirectory.CheckVaultFiles(dir));
        Assert.Contains("keyshoal-v3.keys", error.Message);
    }

    [WindowsFact]
    [SupportedOSPlatform("windows")]
    public void RefusesAnInheritingDirectory()
    {
        var dir = Path.Combine(parent, "Shared");
        Directory.CreateDirectory(dir);
        Assert.Throws<VaultAccessException>(() => VaultDirectory.PreparePrivate(dir));
    }

    [WindowsFact]
    [SupportedOSPlatform("windows")]
    public void RefusesADenyEntryOrAnotherPrincipal()
    {
        var user = VaultDirectory.CurrentUser();
        bool Check(string sddl) => VaultDirectory.IsPrivate(new RawSecurityDescriptor(sddl), user, directory: true);
        Assert.True(Check($"O:{user.Value}D:P(A;OICI;FA;;;{user.Value})(A;OICI;FA;;;SY)"));
        Assert.False(Check($"O:{user.Value}D:(A;OICI;FA;;;{user.Value})"));
        Assert.False(Check($"O:BAD:P(A;OICI;FA;;;{user.Value})"));
        Assert.False(Check($"O:{user.Value}D:P(A;OICI;FA;;;{user.Value})(A;OICI;FR;;;BU)"));
        Assert.False(Check($"O:{user.Value}D:P(A;OICI;FA;;;{user.Value})(D;OICI;FA;;;WD)"));
        Assert.False(Check($"O:{user.Value}D:P(A;;FA;;;{user.Value})"));
        Assert.False(Check($"O:{user.Value}D:P(A;OICI;FR;;;{user.Value})"));
        Assert.True(VaultDirectory.IsPrivate(new RawSecurityDescriptor($"O:BAD:(A;ID;FA;;;{user.Value})(A;ID;FA;;;SY)"), user, directory: false));
        Assert.False(VaultDirectory.IsPrivate(new RawSecurityDescriptor($"O:BUD:(A;ID;FA;;;{user.Value})"), user, directory: false));
    }
}
