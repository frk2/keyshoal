using System.Text;

// The generated records are partial (see apps/windows/scripts/build.ps1). Their
// compiler-made ToString would print every field; these keep secrets out of
// logs, exception messages and debugger output.
namespace Keyshoal.Ffi;

public partial record EmergencyKit
{
    protected virtual bool PrintMembers(StringBuilder builder)
    {
        builder.Append("VaultName = ").Append(VaultName).Append(", CreatedAtMs = ").Append(CreatedAtMs)
            .Append(", RecoveryKey = <hidden>");
        return true;
    }
}

public partial record LoginInput
{
    protected virtual bool PrintMembers(StringBuilder builder)
    {
        builder.Append("Title = ").Append(Title).Append(", Origin = ").Append(Origin)
            .Append(", Username = ").Append(Username).Append(", Password = <hidden>");
        return true;
    }
}

public partial record RotationResult
{
    protected virtual bool PrintMembers(StringBuilder builder)
    {
        builder.Append("Moved = ").Append(Moved).Append(", Kit = ").Append(Kit);
        return true;
    }
}

public partial record PastPassword
{
    protected virtual bool PrintMembers(StringBuilder builder)
    {
        builder.Append("Password = <hidden>, ReplacedAtMs = ").Append(ReplacedAtMs);
        return true;
    }
}
