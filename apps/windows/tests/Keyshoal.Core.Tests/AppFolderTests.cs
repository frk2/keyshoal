using System.Runtime.Versioning;
using System.Security.AccessControl;
using Xunit;

namespace Keyshoal.Core.Tests;

public sealed class AppFolderTests
{
    [WindowsFact]
    [SupportedOSPlatform("windows")]
    public void OnlyTheUserAdministratorsSystemAndTrustedInstallerMayWrite()
    {
        var user = VaultDirectory.CurrentUser();
        bool Unsafe(string sddl) => AppFolder.WritableByOthers(new RawSecurityDescriptor(sddl), user);
        // A folder in the user's profile.
        Assert.False(Unsafe($"O:{user.Value}D:(A;OICI;FA;;;{user.Value})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"));
        // Program Files: Users may read and run.
        Assert.False(Unsafe("O:S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464D:(A;;FA;;;S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464)(A;;0x1200a9;;;BU)(A;;FA;;;SY)"));
        // C:\something: Authenticated Users may modify.
        Assert.True(Unsafe($"O:{user.Value}D:(A;OICI;FA;;;{user.Value})(A;OICI;0x1301bf;;;AU)"));
        Assert.True(Unsafe($"O:{user.Value}D:(A;;FA;;;{user.Value})(A;;GW;;;BU)"));
        // Owned by another account, which may change the ACL.
        Assert.True(Unsafe($"O:BUD:(A;;FA;;;{user.Value})"));
        // Inherit-only grants apply to new children, not to these files.
        Assert.False(Unsafe($"O:{user.Value}D:(A;;FA;;;{user.Value})(A;OICIIO;FA;;;CO)"));
    }

    [WindowsFact]
    [SupportedOSPlatform("windows")]
    public void AFolderUsersCanWriteIsFound()
    {
        var dir = Path.Combine(Path.GetTempPath(), "ks-app-" + Guid.NewGuid().ToString("N")[..8]);
        Directory.CreateDirectory(dir);
        try
        {
            File.WriteAllText(Path.Combine(dir, "Keyshoal.exe"), "");
            Assert.False(AppFolder.WritableByOthers(dir));
            var info = new DirectoryInfo(dir);
            var security = info.GetAccessControl();
            security.AddAccessRule(new FileSystemAccessRule(
                new System.Security.Principal.SecurityIdentifier(System.Security.Principal.WellKnownSidType.BuiltinUsersSid, null),
                FileSystemRights.Modify, AccessControlType.Allow));
            info.SetAccessControl(security);
            Assert.True(AppFolder.WritableByOthers(dir));
        }
        finally
        {
            Directory.Delete(dir, true);
        }
    }
}
