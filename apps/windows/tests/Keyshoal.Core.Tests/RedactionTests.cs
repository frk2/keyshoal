using Keyshoal.Ffi;
using Xunit;

namespace Keyshoal.Core.Tests;

public sealed class RedactionTests
{
    [Fact]
    public void RecordsHideSecretsInToString()
    {
        var kit = new EmergencyKit("Personal vault", 1, "ABCD-EFGH-JKMN", ["ABCD", "EFGH", "JKMN"], "keyshoal-recovery:ABCDEFGHJKMN");
        var text = kit.ToString();
        Assert.Contains("Personal vault", text);
        Assert.DoesNotContain("ABCD", text);
        Assert.DoesNotContain("keyshoal-recovery", text);

        var login = new LoginInput("GitHub", "https://github.com", "demo-login", "fixture-password-1");
        Assert.Contains("demo-login", login.ToString());
        Assert.DoesNotContain("fixture-password-1", login.ToString());

        var rotated = new RotationResult(2, kit);
        Assert.Contains("Moved = 2", rotated.ToString());
        Assert.DoesNotContain("ABCD", rotated.ToString());
    }

    [Fact]
    public void TheRealKitHidesItsKey()
    {
        var dir = Path.Combine(Path.GetTempPath(), "ks-cs-" + Guid.NewGuid().ToString("N")[..12]);
        try
        {
            using var vault = new Ffi.Keyshoal(dir);
            var kit = vault.Create(BindingTests.Pass, "Personal vault");
            Assert.DoesNotContain(kit.Groups[0], kit.ToString());
            Assert.DoesNotContain(kit.RecoveryKey, $"{kit}");
        }
        finally
        {
            Directory.Delete(dir, true);
        }
    }
}
