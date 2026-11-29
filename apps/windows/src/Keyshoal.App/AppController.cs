using Keyshoal.Core;
using Keyshoal.Ffi;
using Microsoft.UI.Dispatching;
using Vault = Keyshoal.Ffi.Keyshoal;

namespace Keyshoal.App;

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
    private DispatcherQueueTimer? clipboardTimer;
    private DateTime lastActivity = DateTime.UtcNow;
    private ulong lastRevision = ulong.MaxValue;
    private int polling;

    public AppController(DispatcherQueue ui)
    {
        this.ui = ui;
        IdleLimit = IdleLimitFromEnvironment();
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
    public bool BridgeRunning => broker?.IsRunning == true;
    public TimeSpan IdleLimit { get; }
    public SyncStatus? Status { get; private set; }
    public int Conflicts { get; private set; }

    /// <summary>The vault locked, unlocked, appeared or went away.</summary>
    public event Action? StateChanged;

    /// <summary>New sync status, about once a second.</summary>
    public event Action? StatusChanged;

    /// <summary>The logins changed here or by sync.</summary>
    public event Action? LoginsChanged;

    public event Action? BridgeChanged;

    public VaultState State => Vault?.State() ?? VaultState.NoVault;

    // --- Opening -----------------------------------------------------------

    public void Open(string? hostExe)
    {
        try
        {
            DataDir = VaultDirectory.Resolve(
                Environment.GetEnvironmentVariable("KEYSHOAL_DATA_DIR"),
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData));
            VaultDirectory.PreparePrivate(DataDir);
            VaultDirectory.CheckVaultFiles(DataDir);
            Vault = new Vault(DataDir);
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
            broker = ChromeBroker.Start(hostExe, vault.FillAnswer);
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

    /// <summary>Re-checks the files' ACL before every unlock, as the Electron app does.</summary>
    private void CheckFiles()
    {
        if (DataDir is not null)
        {
            VaultDirectory.CheckVaultFiles(DataDir);
        }
    }

    public async Task<EmergencyKit> CreateAsync(string passphrase, string name)
    {
        var vault = Require();
        App.Log("create: start");
        var kit = await Task.Run(() => vault.Create(passphrase, name));
        App.Log("create: done");
        Opened();
        return kit;
    }

    public async Task JoinAsync(string setupCode, string passphrase)
    {
        var vault = Require();
        await Task.Run(() =>
        {
            KeyshoalFfiMethods.CheckSetupCode(setupCode.Trim());
            vault.Join(setupCode.Trim(), passphrase);
        });
        Opened();
    }

    public async Task UnlockAsync(string passphrase)
    {
        var vault = Require();
        await Task.Run(() =>
        {
            CheckFiles();
            vault.Unlock(passphrase);
        });
        Opened();
    }

    public async Task RecoverAsync(string recoveryKey, string newPassphrase)
    {
        var vault = Require();
        await Task.Run(() =>
        {
            CheckFiles();
            KeyshoalFfiMethods.CheckRecoveryKey(recoveryKey.Trim());
            vault.Recover(recoveryKey.Trim(), newPassphrase);
        });
        Opened();
    }

    public Task ChangePassphraseAsync(string current, string next)
    {
        var vault = Require();
        return Task.Run(() => vault.ChangePassphrase(current, next));
    }

    public async Task<RotationResult> RotateAsync(string passphrase)
    {
        var vault = Require();
        var result = await Task.Run(() => vault.RotateRecoveryKey(passphrase));
        Changed();
        return result;
    }

    public void DeleteVault()
    {
        var vault = Require();
        ClearClipboardNow();
        // The core stops LAN sync with the vault; a new vault starts it again.
        vault.DeleteVault();
        SyncPaused = false;
        StateChanged?.Invoke();
    }

    private void Opened()
    {
        App.Log("opened");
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
    /// stops LAN sync while locked and restarts it at the next unlock.
    /// </summary>
    public void Lock()
    {
        if (Vault is null || Vault.State() != VaultState.Unlocked)
        {
            return;
        }
        Vault.Lock();
        ClearClipboardNow();
        StateChanged?.Invoke();
    }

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
        clipboardTimer?.Stop();
        clipboardTimer = ui.CreateTimer();
        clipboardTimer.Interval = ClipboardClear;
        clipboardTimer.IsRepeating = false;
        clipboardTimer.Tick += (_, _) => ClearClipboardNow();
        clipboardTimer.Start();
    }

    private void ClearClipboardNow()
    {
        clipboardTimer?.Stop();
        clipboardTimer = null;
        if (clipboardSequence != 0)
        {
            Native.ClearClipboardIfUnchanged(hwnd, clipboardSequence);
            clipboardSequence = 0;
        }
    }

    // --- Automatic lock ------------------------------------------------------

    /// <summary>Five minutes, as the Electron app; tests may shorten it with KEYSHOAL_IDLE_LOCK_SECONDS.</summary>
    private static TimeSpan IdleLimitFromEnvironment()
    {
        var value = Environment.GetEnvironmentVariable("KEYSHOAL_IDLE_LOCK_SECONDS");
        if (int.TryParse(value, out var seconds) && seconds is >= 5 and < 300)
        {
            return TimeSpan.FromSeconds(seconds);
        }
        return TimeSpan.FromMinutes(5);
    }

    /// <summary>Called for input in the window and for each vault action.</summary>
    public void Touch() => lastActivity = DateTime.UtcNow;

    private void CheckIdle()
    {
        if (State == VaultState.Unlocked && DateTime.UtcNow - lastActivity > IdleLimit)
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
