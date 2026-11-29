using Xunit;

namespace Keyshoal.Core.Tests;

public sealed class LockGateTests
{
    [Fact]
    public void ALockDuringACallInvalidatesIt()
    {
        var gate = new LockGate();
        var ticket = gate.Begin();
        Assert.True(gate.StillOpen(ticket));
        gate.Lock();
        Assert.False(gate.StillOpen(ticket));
        var next = gate.Begin();
        Assert.True(gate.StillOpen(next));
    }

    [Fact]
    public async Task AResultThatArrivesAfterALockIsDropped()
    {
        var gate = new LockGate();
        var finish = new TaskCompletionSource<string>();
        var ticket = gate.Begin();
        var call = Task.Run(async () => await finish.Task);
        gate.Lock();
        finish.SetResult("kit");
        var result = await call;
        Assert.Equal("kit", result);
        Assert.False(gate.StillOpen(ticket));
    }
}
