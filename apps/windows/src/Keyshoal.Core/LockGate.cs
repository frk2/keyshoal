namespace Keyshoal.Core;

/// <summary>
/// Counts locks so a slow call (unlock, create, recover, rotate) that
/// finishes after a lock can tell, and its result can be dropped.
/// </summary>
public sealed class LockGate
{
    private int generation;

    /// <summary>Taken before the slow call starts.</summary>
    public int Begin() => Volatile.Read(ref generation);

    /// <summary>True when no lock happened since <paramref name="ticket"/> was taken.</summary>
    public bool StillOpen(int ticket) => Volatile.Read(ref generation) == ticket;

    /// <summary>Every lock, also while the vault is already locked or unlocking.</summary>
    public void Lock() => Interlocked.Increment(ref generation);
}
