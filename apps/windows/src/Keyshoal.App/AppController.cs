using Keyshoal.Core;
using Keyshoal.Ffi;
using Microsoft.UI.Dispatching;
using Vault = Keyshoal.Ffi.Keyshoal;

namespace Keyshoal.App;

/// <summary>
/// The vault locked while a slow call ran. Either the core cancelled the call
/// (its <c>Locked</c> error: nothing applied) or the call finished and this
/// app dropped its result (<see cref="Applied"/>). Screens show no error.
/// </summary>
internal sealed class LockedMeanwhileException(bool applied) : Exception("Keyshoal locked before this finished.")
{
    public bool Applied { get; } = applied;
}

/// <summary>
/// Owns the one vault object and the platform glue around it: the vault ACL,
/// LAN sync, the Chrome broker, the clipboard and automatic locking. Lives on
/// the UI thread; KDF calls run on the thread pool.
/// </summary>
internal sealed class AppController : IDisposable
{
    public static readonly TimeSpan ClipboardClear = TimeSpan.FromSeconds(30);

    private readonly DispatcherQueue ui;
    private readonly DispatcherQueueTimer idleTimer;
    private readonly Timer statusTimer;
    private ChromeBroker? broker;
    private nint hwnd;
    private uint clipboardSequence;
    private DateTime lastActivity = DateTime.UtcNow;
    private ulong lastRevision = ulong.MaxValue;
    private int polling;
    private readonly LockGate gate = new();
    private DateTime? clipboardDeadline;

    public AppController(DispatcherQueue ui)
    {
        this.ui = ui;
        idleTimer = ui.CreateTimer();
        idleTimer.Interval = TimeSpan.FromSeconds(1);
        idleTimer.Tick += (_, _) => CheckIdle();
        statusTimer = new Timer(_ => PollStatus(), null, Timeout.Infinite, Timeout.Infinite);
    }

    public string? DataDir { get; private set; }
    public Vault? Vault { get; private set; }

    /// <summary>Why the vault cannot be opened at all (wrong ACL, bad path); null when it can.</summary>
    public string? OpenError { get; private set; }

    public bool SyncPaused { get; private set; }
    public string BridgeStatus { get; private set; } = "The Chrome bridge is not running.";

    /// <summary>The app's <c>chrome</c> folder: the relay, its host manifest and the extension.</summary>
    public string? ChromeDir { get; private set; }

    /// <summary>Why Chrome is not registered for this user (<see cref="ChromeSetup"/>), or null when it is.</summary>
    public string? ChromeRegistrationError { get; private set; } = "The Chrome helper is missing from this copy of Keyshoal.";

    private long lastChromeRequestTicks;

    /// <summary>When Chrome last reached the broker in this run, in UTC.</summary>
    public DateTime? LastChromeRequest => Interlocked.Read(ref lastChromeRequestTicks) is var ticks and > 0
        ? new DateTime(ticks, DateTimeKind.Utc)
        : null;
    public bool BridgeRunning => broker?.IsRunning == true;
    public LockOptions LockSettings { get; private set; } = new();
    public SyncStatus? Status { get; private set; }
    public int Conflicts { get; private set; }

    /// <summary>The vault locked, unlocked, appeared or went away.</summary>
    public event Action? StateChanged;

    /// <summary>New sync status, about once a second.</summary>
    public event Action? StatusChanged;

    /// <summary>The logins changed here or by sync.</summary>
    public event Action? LoginsChanged;

    public event Action? BridgeChanged;

    /// <summary>Chrome added or changed logins: the notice to show. Raised on the UI thread.</summary>
    public event Action<string>? ChromeAdded;

    /// <summary>Chrome reached the broker (see <see cref="LastChromeRequest"/>).</summary>
    public event Action? ChromeRequested;

    /// <summary>
    /// The vault's state as this app last set it. The UI thread never asks
    /// the core: <c>State()</c> waits on the core's lock, which a KDF holds
    /// for about a second.
    /// </summary>
    public VaultState State { get; private set; } = VaultState.NoVault;

    /// <summary>Raised on every lock request, also when the vault was not unlocked.</summary>
    public event Action? LockRequested;

    /// <summary>
    /// A message for the unlock screen about work a lock interrupted, such as
    /// a passphrase change that finished after the lock.
    /// </summary>
    public string? PendingNotice { get; set; }

    private string? KitMarker => DataDir is null ? null : Path.Combine(DataDir, "keyshoal-kit-unconfirmed");

    /// <summary>
    /// A kit was made (create or rotate) but its save check was not finished.
    /// A marker file with no content, so it survives a lock, a crash or a restart.
    /// </summary>
    public bool KitUnconfirmed => KitMarker is { } marker && File.Exists(marker);

    public void SetKitUnconfirmed(bool unconfirmed)
    {
        if (KitMarker is not { } marker)
        {
            return;
        }
        try
        {
            if (unconfirmed)
            {
                File.WriteAllBytes(marker, []);
            }
            else
            {
                File.Delete(marker);
            }
        }
        catch (IOException)
        {
        }
        catch (UnauthorizedAccessException)
        {
        }
    }

    /// <summary>A ticket for a step that must not finish after a lock (see <see cref="StillOpen"/>).</summary>
    public int LockTicket() => gate.Begin();

    public bool StillOpen(int ticket) => gate.StillOpen(ticket);

    // --- Opening -----------------------------------------------------------

    /// <summary>Another account can change this copy's program files (see <see cref="AppFolder"/>).</summary>
    public bool AppFolderUnsafe { get; private set; }

    public void Open(string? hostExe)
    {
        if (hostExe is not null && Path.GetDirectoryName(hostExe) is { } chromeDir)
        {
            ChromeDir = chromeDir;
            ChromeRegistrationError = ChromeSetup.Register(chromeDir);
        }
        try
        {
            AppFolderUnsafe = AppFolder.WritableByOthers(AppContext.BaseDirectory);
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException or InvalidOperationException)
        {
            AppFolderUnsafe = true;
        }
        try
        {
            DataDir = VaultDirectory.Resolve(
                Environment.GetEnvironmentVariable("KEYSHOAL_DATA_DIR"),
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData));
            VaultDirectory.PreparePrivate(DataDir);
            VaultDirectory.CheckVaultFiles(DataDir);
            LockSettings = LockOptions.Load(DataDir);
            Vault = new Vault(DataDir);
            // Read once at startup, before any KDF can run.
            State = Vault.State();
        }
        catch (VaultAccessException error)
        {
            OpenError = error.Message;
        }
        catch (KeyshoalException error)
        {
            OpenError = error.Message;
        }
        catch (IOException error)
        {
            OpenError = "Keyshoal could not open its data folder: " + error.Message;
        }
        catch (UnauthorizedAccessException)
        {
            OpenError = "Keyshoal could not read the permissions of its data folder.";
        }
        if (Vault is not null)
        {
            StartBroker(hostExe);
            statusTimer.Change(0, 1000);
            idleTimer.Start();
        }
    }

    private void StartBroker(string? hostExe)
    {
        if (hostExe is null || !File.Exists(hostExe))
        {
            BridgeStatus = "The Chrome relay is missing from this copy of Keyshoal.";
            return;
        }
        try
        {
            var vault = Vault!;
            broker = ChromeBroker.Start(hostExe, request =>
            {
                // On the broker's thread: note that Chrome got here, for Settings.
                Interlocked.Exchange(ref lastChromeRequestTicks, DateTime.UtcNow.Ticks);
                ui.TryEnqueue(() => ChromeRequested?.Invoke());
                return vault.FillAnswer(request);
            });
            broker.Stopped += () => ui.TryEnqueue(() =>
            {
                BridgeStatus = "The Chrome bridge stopped. Restart Keyshoal to reconnect.";
                BridgeChanged?.Invoke();
            });
            BridgeStatus = "Chrome can fill logins from this PC while Keyshoal is unlocked.";
        }
        catch (Exception error) when (error is InvalidOperationException or System.ComponentModel.Win32Exception or IOException)
        {
            BridgeStatus = "Could not start the per-user Chrome bridge.";
        }
    }

    // --- Vault lifecycle -----------------------------------------------------

    private Vault Require() => Vault ?? throw new InvalidOperationException(OpenError ?? "There is no vault.");

    /// <summary>Re-checks the files' ACL before every unlock, so a file changed after it opened is refused.</summary>
    private void CheckFiles()
    {
        if (DataDir is not null)
        {
            VaultDirectory.CheckVaultFiles(DataDir);
        }
    }

    /// <summary>
    /// Runs a slow vault call off the UI thread. If the vault locked while it
    /// ran (idle, session lock, sleep), its result is dropped: the vault is
    /// locked again and <see cref="LockedMeanwhileException"/> is thrown, so
    /// no screen shows what the call returned.
    /// </summary>
    private async Task<T> Guarded<T>(Func<T> work)
    {
        var ticket = gate.Begin();
        T result;
        try
        {
            result = await Task.Run(work);
        }
        catch (KeyshoalException.Locked)
        {
            // The core cancels a KDF call when a lock happens meanwhile.
            throw new LockedMeanwhileException(applied: false);
        }
        if (!gate.StillOpen(ticket))
        {
            var vault = Vault;
            if (vault is not null)
            {
                await Task.Run(vault.Lock);
                State = VaultState.Locked;
            }
            StateChanged?.Invoke();
            throw new LockedMeanwhileException(applied: true);
        }
        return result;
    }

    public async Task<EmergencyKit> CreateAsync(string passphrase, string name)
    {
        var vault = Require();
        var kit = await Guarded(() =>
        {
            var created = vault.Create(passphrase, name);
            // Committed: if a lock drops this result, the next unlock shows the kit.
            SetKitUnconfirmed(true);
            return created;
        });
        Opened();
        return kit;
    }

    public async Task JoinAsync(string setupCode, string passphrase)
    {
        var vault = Require();
        await Guarded(() =>
        {
            KeyshoalFfiMethods.CheckSetupCode(setupCode.Trim());
            vault.Join(setupCode.Trim(), passphrase);
            return true;
        });
        Opened();
    }

    public async Task UnlockAsync(string passphrase)
    {
        var vault = Require();
        await Guarded(() =>
        {
            CheckFiles();
            vault.Unlock(passphrase);
            return true;
        });
        Opened();
    }

    public async Task RecoverAsync(string recoveryKey, string newPassphrase)
    {
        var vault = Require();
        await Guarded(() =>
        {
            CheckFiles();
            KeyshoalFfiMethods.CheckRecoveryKey(recoveryKey.Trim());
            vault.Recover(recoveryKey.Trim(), newPassphrase);
            return true;
        });
        Opened();
    }

    public async Task ChangePassphraseAsync(string current, string next)
    {
        var vault = Require();
        try
        {
            await Guarded(() =>
            {
                vault.ChangePassphrase(current, next);
                return true;
            });
        }
        catch (LockedMeanwhileException dropped) when (dropped.Applied)
        {
            PendingNotice = "Your passphrase change was saved just before Keyshoal locked. Unlock with the new passphrase.";
            throw;
        }
    }

    public async Task<RotationResult> RotateAsync(string passphrase)
    {
        var vault = Require();
        var result = await Guarded(() =>
        {
            var rotated = vault.RotateRecoveryKey(passphrase);
            SetKitUnconfirmed(true);
            return rotated;
        });
        Changed();
        return result;
    }

    public void DeleteVault()
    {
        var vault = Require();
        gate.Lock();
        ClearClipboardNow();
        // The core stops LAN sync with the vault; a new vault starts it again.
        vault.DeleteVault();
        State = VaultState.NoVault;
        SetKitUnconfirmed(false);
        PendingNotice = null;
        SyncPaused = false;
        StateChanged?.Invoke();
    }

    private void Opened()
    {
        App.Log("opened");
        State = VaultState.Unlocked;
        PendingNotice = null;
        Touch();
        if (!SyncPaused)
        {
            StartLan();
        }
        Changed();
        StateChanged?.Invoke();
    }

    /// <summary>
    /// Locks now: forgets the keys and clears our clipboard value. The core
    /// stops LAN sync while locked and restarts it at the next unlock. Any
    /// slow call still running has its result dropped (see Guarded), even
    /// when the vault was not unlocked yet.
    /// </summary>
    public void Lock()
    {
        LockNow();
        AfterLock();
    }

    /// <summary>
    /// The part of a lock that must finish before Windows sleeps: drop late
    /// results, forget the keys and clear our clipboard value. Called
    /// synchronously from the window procedure. <c>Vault.Lock</c> may wait
    /// for a running KDF, which is the point: the keys are gone on return.
    /// </summary>
    public void LockNow()
    {
        gate.Lock();
        Vault?.Lock();
        if (State == VaultState.Unlocked)
        {
            State = VaultState.Locked;
        }
        ClearClipboardNow();
    }

    /// <summary>The screen side of a lock: start screens reset, unlocked screens scrubbed.</summary>
    public void AfterLock() => LockRequested?.Invoke();

    // --- Sync ----------------------------------------------------------------

    private void StartLan()
    {
        try
        {
            App.Log("lan: start");
            Vault?.LanStart();
            App.Log("lan: started");
        }
        catch (KeyshoalException error)
        {
            App.Log("lan: " + error.Message);
            // sync_status reports Unavailable.
        }
    }

    public void SetSyncPaused(bool paused)
    {
        SyncPaused = paused;
        if (paused)
        {
            Vault?.LanStop();
        }
        else if (State == VaultState.Unlocked)
        {
            StartLan();
        }
        PollStatus();
    }

    public void SyncNow() => Vault?.LanSyncNow();

    /// <summary>A change made here: refresh the lists and the status at once.</summary>
    public void Changed()
    {
        Touch();
        PollStatus();
    }

    private void PollStatus()
    {
        var vault = Vault;
        if (vault is null || Interlocked.Exchange(ref polling, 1) == 1)
        {
            return;
        }
        try
        {
            var status = vault.SyncStatus();
            // Every login Chrome adds or changes is shown, so none goes unseen.
            var added = vault.TakeChromeNotices();
            var conflicts = -1;
            if (status.Revision != Volatile.Read(ref lastRevision))
            {
                conflicts = status.Mode == SyncMode.Paused ? 0 : CountConflicts(vault);
            }
            ui.TryEnqueue(() =>
            {
                Status = status;
                if (conflicts >= 0)
                {
                    Conflicts = conflicts;
                }
                StatusChanged?.Invoke();
                if (status.Revision != lastRevision)
                {
                    lastRevision = status.Revision;
                    LoginsChanged?.Invoke();
                }
                if (added.Length > 0)
                {
                    ChromeAdded?.Invoke(string.Join(" ", added));
                }
            });
        }
        finally
        {
            Volatile.Write(ref polling, 0);
        }
    }

    private static int CountConflicts(Vault vault)
    {
        try
        {
            return vault.List().Count(l => l.Conflict);
        }
        catch (KeyshoalException)
        {
            return 0;
        }
    }

    // --- Clipboard -----------------------------------------------------------

    public void AttachWindow(nint windowHandle) => hwnd = windowHandle;

    /// <summary>
    /// Copies a secret out of clipboard history and cloud sync, and clears it
    /// after 30 seconds if nothing replaced it.
    /// </summary>
    public void CopySecret(string text)
    {
        Touch();
        ClearClipboardNow();
        clipboardSequence = Native.SetPrivateClipboardText(hwnd, text);
        // Wall-clock time, checked every second, so time asleep counts too.
        clipboardDeadline = DateTime.UtcNow + ClipboardClear;
    }

    /// <summary>
    /// Empties the clipboard if it still holds our value. When another app
    /// holds the clipboard open, the deadline stays so the next tick retries.
    /// </summary>
    private void ClearClipboardNow()
    {
        if (clipboardSequence == 0)
        {
            clipboardDeadline = null;
            return;
        }
        if (Native.ClearClipboardIfUnchanged(hwnd, clipboardSequence) == Native.ClipboardClear.Busy)
        {
            clipboardDeadline = DateTime.UtcNow;
            return;
        }
        clipboardSequence = 0;
        clipboardDeadline = null;
    }

    // --- Automatic lock ------------------------------------------------------

    public void SetLockSettings(LockOptions settings)
    {
        settings.Save(DataDir!);
        LockSettings = settings;
        Touch();
    }

    /// <summary>Called for input in the window and for each vault action.</summary>
    public void Touch() => lastActivity = DateTime.UtcNow;

    /// <summary>Every second: wall-clock checks, so time the PC was asleep counts.</summary>
    private void CheckIdle()
    {
        var now = DateTime.UtcNow;
        if (clipboardDeadline is { } deadline && now >= deadline)
        {
            ClearClipboardNow();
        }
        if (State == VaultState.Unlocked && LockSettings.IdleExpired(now - lastActivity))
        {
            Lock();
        }
    }

    public void Dispose()
    {
        statusTimer.Dispose();
        idleTimer.Stop();
        try
        {
            Vault?.LanStop();
            Vault?.Lock();
        }
        catch (KeyshoalException)
        {
        }
        ClearClipboardNow();
        broker?.Dispose();
        Vault?.Dispose();
    }
}
