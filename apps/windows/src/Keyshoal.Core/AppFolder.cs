using System.Runtime.Versioning;
using System.Security.AccessControl;
using System.Security.Principal;

namespace Keyshoal.Core;

/// <summary>
/// The portable app is unsigned. If another account could replace its
/// program files, it could replace Keyshoal. This finds such folders.
/// </summary>
[SupportedOSPlatform("windows")]
public static class AppFolder
{
    // FILE_WRITE_DATA | FILE_APPEND_DATA | FILE_WRITE_EA | FILE_DELETE_CHILD |
    // DELETE | WRITE_DAC | WRITE_OWNER | GENERIC_WRITE | GENERIC_ALL.
    private const int WriteRights = 0x2 | 0x4 | 0x10 | 0x40 | 0x10000 | 0x40000 | 0x80000 | 0x40000000 | 0x10000000;

    /// <summary>The program files to check, relative to the app folder.</summary>
    public static readonly string[] Files = [".", "Keyshoal.exe", "Keyshoal.dll", "keyshoal_ffi.dll", Path.Combine("chrome", "keyshoal-chrome-host.exe")];

    /// <summary>True when an account other than the user, Administrators, SYSTEM or TrustedInstaller can change the app's files.</summary>
    public static bool WritableByOthers(string appDir)
    {
        var user = VaultDirectory.CurrentUser();
        foreach (var name in Files)
        {
            var path = Path.GetFullPath(Path.Combine(appDir, name));
            FileSystemSecurity? security = Directory.Exists(path)
                ? new DirectoryInfo(path).GetAccessControl(AccessControlSections.Owner | AccessControlSections.Access)
                : File.Exists(path)
                    ? new FileInfo(path).GetAccessControl(AccessControlSections.Owner | AccessControlSections.Access)
                    : null;
            if (security is not null && WritableByOthers(new RawSecurityDescriptor(security.GetSecurityDescriptorBinaryForm(), 0), user))
            {
                return true;
            }
        }
        return false;
    }

    public static bool WritableByOthers(RawSecurityDescriptor descriptor, SecurityIdentifier user)
    {
        static bool Trusted(SecurityIdentifier sid, SecurityIdentifier user) =>
            sid == user ||
            sid.IsWellKnown(WellKnownSidType.BuiltinAdministratorsSid) ||
            sid.IsWellKnown(WellKnownSidType.LocalSystemSid) ||
            sid.Value == "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464"; // NT SERVICE\TrustedInstaller
        if (descriptor.Owner is { } owner && !Trusted(owner, user))
        {
            return true;
        }
        if (descriptor.DiscretionaryAcl is not { } acl)
        {
            return true; // A null DACL grants everyone everything.
        }
        foreach (GenericAce ace in acl)
        {
            if (ace.AceType != AceType.AccessAllowed || ace is not KnownAce known || ace.AceFlags.HasFlag(AceFlags.InheritOnly))
            {
                continue;
            }
            if ((known.AccessMask & WriteRights) != 0 && !Trusted(known.SecurityIdentifier, user))
            {
                return true;
            }
        }
        return false;
    }
}
