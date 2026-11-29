using System.Runtime.Versioning;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text.RegularExpressions;

namespace Keyshoal.Core;

/// <summary>A vault directory or file that Keyshoal refuses to use.</summary>
public sealed class VaultAccessException(string message) : Exception(message);

/// <summary>
/// The vault directory on Windows: <c>%LOCALAPPDATA%\Keyshoal</c>, owned by the
/// current user, with a protected DACL that grants only the user and SYSTEM.
/// These are the rules of <c>desktop/chrome-host-win.c --private-directory</c>
/// and <c>--check-vault</c>, which the Electron app uses, and of
/// <c>tests/check-windows-vault-acl.ps1</c>.
/// </summary>
[SupportedOSPlatform("windows")]
public static partial class VaultDirectory
{
    /// <summary>The files keyshoal-ffi keeps in the directory (crates/keyshoal-ffi/src/files.rs).</summary>
    public static readonly string[] VaultFiles = ["keyshoal-v3.vault", "keyshoal-v3.keys", "keyshoal-v3.keys.pending"];

    private const int FileAllAccess = 0x1F01FF;
    private const int GenericAll = 0x10000000;

    /// <summary>
    /// <c>KEYSHOAL_DATA_DIR</c> (for tests and portable setups) or
    /// <c>%LOCALAPPDATA%\Keyshoal</c>. It must be an absolute path on a drive
    /// letter, and not a drive root, as in <c>desktop/windows.js</c>.
    /// </summary>
    public static string Resolve(string? configured, string? localAppData)
    {
        var dir = !string.IsNullOrEmpty(configured)
            ? configured
            : Path.Combine(localAppData ?? "", "Keyshoal");
        if (!DriveLetterPath().IsMatch(dir))
        {
            throw new VaultAccessException("Keyshoal requires a local Windows data directory.");
        }
        var full = Path.GetFullPath(dir).TrimEnd('\\', '/');
        if (full.Length <= 2 || string.Equals(full + "\\", Path.GetPathRoot(full), StringComparison.OrdinalIgnoreCase))
        {
            throw new VaultAccessException("Keyshoal requires a local Windows data directory.");
        }
        return full;
    }

    [GeneratedRegex(@"^[a-zA-Z]:[\\/]")]
    private static partial Regex DriveLetterPath();

    public static SecurityIdentifier CurrentUser() =>
        WindowsIdentity.GetCurrent().User ?? throw new VaultAccessException("Keyshoal could not identify your Windows account.");

    /// <summary>
    /// Creates the directory with <c>O:user D:P(A;OICI;FA;;;user)(A;OICI;FA;;;SY)</c>
    /// if it is missing, then checks it. An existing directory is never
    /// changed: one with a wrong owner or ACL is refused.
    /// </summary>
    public static void PreparePrivate(string dir)
    {
        var user = CurrentUser();
        var info = new DirectoryInfo(dir);
        if (!info.Exists && !File.Exists(dir))
        {
            var parent = info.Parent ?? throw new VaultAccessException("Keyshoal requires a local Windows data directory.");
            if (!parent.Exists)
            {
                throw new VaultAccessException($"The folder {parent.FullName} does not exist.");
            }
            var security = new DirectorySecurity();
            security.SetSecurityDescriptorSddlForm(
                $"O:{user.Value}D:P(A;OICI;FA;;;{user.Value})(A;OICI;FA;;;SY)");
            try
            {
                info.Create(security);
            }
            catch (IOException) when (Directory.Exists(dir))
            {
                // Created meanwhile: check it like any existing directory.
            }
            info.Refresh();
        }
        if (!IsPrivate(info, user, directory: true))
        {
            throw new VaultAccessException(
                $"Keyshoal will not use {dir}: the folder must belong to you, must not inherit permissions, " +
                "and must grant access only to you and SYSTEM.");
        }
    }

    /// <summary>Refuses to open a vault whose files grant anyone but the user and SYSTEM.</summary>
    public static void CheckVaultFiles(string dir)
    {
        var user = CurrentUser();
        foreach (var name in VaultFiles)
        {
            var file = new FileInfo(Path.Combine(dir, name));
            if (!file.Exists && !Directory.Exists(file.FullName))
            {
                continue;
            }
            if (!IsPrivate(file, user, directory: false))
            {
                throw new VaultAccessException(
                    $"Keyshoal will not open this vault: {name} is not restricted to your account. " +
                    "Its permissions must grant access only to you and SYSTEM.");
            }
        }
    }

    /// <summary>The check of <c>check_acl</c> and <c>private_path</c> in chrome-host-win.c.</summary>
    public static bool IsPrivate(FileSystemInfo item, SecurityIdentifier user, bool directory)
    {
        item.Refresh();
        if (!item.Exists)
        {
            return false;
        }
        var attributes = item.Attributes;
        if (attributes.HasFlag(FileAttributes.ReparsePoint) ||
            attributes.HasFlag(FileAttributes.Directory) != directory)
        {
            return false;
        }
        FileSystemSecurity security = item switch
        {
            DirectoryInfo d => d.GetAccessControl(AccessControlSections.Owner | AccessControlSections.Access),
            FileInfo f => f.GetAccessControl(AccessControlSections.Owner | AccessControlSections.Access),
            _ => throw new ArgumentException("Unexpected file system item.", nameof(item)),
        };
        var raw = new RawSecurityDescriptor(security.GetSecurityDescriptorBinaryForm(), 0);
        return IsPrivate(raw, user, directory);
    }

    public static bool IsPrivate(RawSecurityDescriptor descriptor, SecurityIdentifier user, bool directory)
    {
        var owner = descriptor.Owner;
        var acl = descriptor.DiscretionaryAcl;
        if (owner is null || acl is null)
        {
            return false;
        }
        var system = new SecurityIdentifier(WellKnownSidType.LocalSystemSid, null);
        var admins = new SecurityIdentifier(WellKnownSidType.BuiltinAdministratorsSid, null);
        if (owner != user && (directory || (owner != admins && owner != system)))
        {
            return false;
        }
        if (directory && !descriptor.ControlFlags.HasFlag(ControlFlags.DiscretionaryAclProtected))
        {
            return false;
        }
        var hasUser = false;
        foreach (GenericAce ace in acl)
        {
            if (ace.AceType != AceType.AccessAllowed || ace is not KnownAce known)
            {
                return false;
            }
            if (known.SecurityIdentifier == user)
            {
                var flags = ace.AceFlags;
                var children = flags.HasFlag(AceFlags.ObjectInherit) && flags.HasFlag(AceFlags.ContainerInherit);
                var full = (known.AccessMask & FileAllAccess) == FileAllAccess || (known.AccessMask & GenericAll) != 0;
                if (!flags.HasFlag(AceFlags.InheritOnly) && (!directory || children) && full)
                {
                    hasUser = true;
                }
            }
            else if (known.SecurityIdentifier != system)
            {
                return false;
            }
        }
        return hasUser;
    }
}
