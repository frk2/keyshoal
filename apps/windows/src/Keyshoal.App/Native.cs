using System.Runtime.InteropServices;

namespace Keyshoal.App;

/// <summary>The few Win32 calls WinUI does not wrap.</summary>
internal static partial class Native
{
    public const uint WM_POWERBROADCAST = 0x0218;
    public const uint WM_WTSSESSION_CHANGE = 0x02B1;
    public const nint PBT_APMSUSPEND = 0x4;
    public const nint WTS_SESSION_LOCK = 0x7;
    private const int GWLP_WNDPROC = -4;
    private const uint CF_UNICODETEXT = 13;
    private const uint GMEM_MOVEABLE = 0x0002;

    public delegate nint WndProc(nint hwnd, uint message, nint wParam, nint lParam);

    [LibraryImport("user32.dll", EntryPoint = "SetWindowLongPtrW", SetLastError = true)]
    private static partial nint SetWindowLongPtr(nint hwnd, int index, nint value);

    [LibraryImport("user32.dll", EntryPoint = "CallWindowProcW")]
    private static partial nint CallWindowProc(nint previous, nint hwnd, uint message, nint wParam, nint lParam);

    [LibraryImport("wtsapi32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool WTSRegisterSessionNotification(nint hwnd, uint flags);

    [LibraryImport("user32.dll", SetLastError = true)]
    private static partial nint RegisterSuspendResumeNotification(nint recipient, uint flags);

    [LibraryImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool OpenClipboard(nint owner);

    [LibraryImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool CloseClipboard();

    [LibraryImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool EmptyClipboard();

    [LibraryImport("user32.dll", SetLastError = true)]
    private static partial nint SetClipboardData(uint format, nint memory);

    [LibraryImport("user32.dll", EntryPoint = "RegisterClipboardFormatW", StringMarshalling = StringMarshalling.Utf16, SetLastError = true)]
    private static partial uint RegisterClipboardFormat(string name);

    [LibraryImport("user32.dll")]
    public static partial uint GetClipboardSequenceNumber();

    [LibraryImport("kernel32.dll", SetLastError = true)]
    private static partial nint GlobalAlloc(uint flags, nuint bytes);

    [LibraryImport("kernel32.dll", SetLastError = true)]
    private static partial nint GlobalLock(nint memory);

    [LibraryImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GlobalUnlock(nint memory);

    [LibraryImport("kernel32.dll", SetLastError = true)]
    private static partial nint GlobalFree(nint memory);

    [LibraryImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static partial bool SetForegroundWindow(nint hwnd);

    [LibraryImport("user32.dll")]
    public static partial uint GetDpiForWindow(nint hwnd);

    private delegate bool EnumWindowsProc(nint hwnd, nint lParam);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool EnumWindows(EnumWindowsProc proc, nint lParam);

    [LibraryImport("user32.dll")]
    private static partial nint GetWindow(nint hwnd, uint command);

    [LibraryImport("user32.dll", EntryPoint = "PostMessageW")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool PostMessage(nint hwnd, uint message, nint wParam, nint lParam);

    [LibraryImport("user32.dll")]
    private static partial uint GetWindowThreadProcessId(nint hwnd, out uint processId);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool IsWindowVisible(nint hwnd);

    /// <summary>
    /// The windows of Windows' print dialog for this window: top-level windows
    /// of other processes that <paramref name="owner"/> owns, directly or
    /// through another owned window, and the visible top-level windows of the
    /// given print dialog processes.
    /// </summary>
    public static List<nint> PrintDialogWindows(nint owner, IReadOnlySet<uint> dialogProcesses)
    {
        var self = (uint)Environment.ProcessId;
        var found = new List<nint>();
        EnumWindows((hwnd, _) =>
        {
            GetWindowThreadProcessId(hwnd, out var pid);
            if (pid != self && (OwnedBy(hwnd, owner) || dialogProcesses.Contains(pid) && IsWindowVisible(hwnd)))
            {
                found.Add(hwnd);
            }
            return true;
        }, 0);
        return found;
    }

    private static bool OwnedBy(nint hwnd, nint owner)
    {
        var current = GetWindow(hwnd, 4 /* GW_OWNER */);
        for (var depth = 0; current != 0 && depth < 8; depth++)
        {
            if (current == owner)
            {
                return true;
            }
            current = GetWindow(current, 4 /* GW_OWNER */);
        }
        return false;
    }

    /// <summary>Asks a window to close, as its title bar's close button does.</summary>
    public static void Close(nint hwnd)
    {
        PostMessage(hwnd, 0x0112 /* WM_SYSCOMMAND */, 0xF060 /* SC_CLOSE */, 0);
        PostMessage(hwnd, 0x0010 /* WM_CLOSE */, 0, 0);
    }

    /// <summary>Replaces the window procedure; returns the previous one for <see cref="CallPrevious"/>.</summary>
    public static nint Subclass(nint hwnd, WndProc proc) =>
        SetWindowLongPtr(hwnd, GWLP_WNDPROC, Marshal.GetFunctionPointerForDelegate(proc));

    public static nint CallPrevious(nint previous, nint hwnd, uint message, nint wParam, nint lParam) =>
        CallWindowProc(previous, hwnd, message, wParam, lParam);

    /// <summary>Session lock and sleep (including modern standby) reach this window.</summary>
    public static void RegisterLockAndSuspend(nint hwnd)
    {
        WTSRegisterSessionNotification(hwnd, 0 /* NOTIFY_FOR_THIS_SESSION */);
        RegisterSuspendResumeNotification(hwnd, 0 /* DEVICE_NOTIFY_WINDOW_HANDLE */);
    }

    /// <summary>
    /// Puts text on the clipboard with the formats that keep it out of
    /// clipboard history and cloud clipboard, and out of clipboard monitors.
    /// Returns the clipboard sequence number after the write.
    /// </summary>
    public static uint SetPrivateClipboardText(nint owner, ReadOnlySpan<char> text)
    {
        for (var attempt = 0; !OpenClipboard(owner); attempt++)
        {
            if (attempt >= 10)
            {
                throw new InvalidOperationException("Another app is using the clipboard. Try again.");
            }
            Thread.Sleep(20);
        }
        try
        {
            EmptyClipboard();
            var bytes = (text.Length + 1) * sizeof(char);
            var memory = GlobalAlloc(GMEM_MOVEABLE, (nuint)bytes);
            if (memory == 0)
            {
                throw new OutOfMemoryException();
            }
            unsafe
            {
                var target = new Span<char>((void*)GlobalLock(memory), text.Length + 1);
                text.CopyTo(target);
                target[text.Length] = '\0';
            }
            GlobalUnlock(memory);
            if (SetClipboardData(CF_UNICODETEXT, memory) == 0)
            {
                GlobalFree(memory);
                throw new InvalidOperationException("Keyshoal could not use the clipboard.");
            }
            SetDword("ExcludeClipboardContentFromMonitorProcessing", 0);
            SetDword("CanIncludeInClipboardHistory", 0);
            SetDword("CanUploadToCloudClipboard", 0);
        }
        finally
        {
            CloseClipboard();
        }
        return GetClipboardSequenceNumber();
    }

    private static void SetDword(string format, uint value)
    {
        var id = RegisterClipboardFormat(format);
        var memory = GlobalAlloc(GMEM_MOVEABLE, sizeof(uint));
        if (id == 0 || memory == 0)
        {
            return;
        }
        unsafe
        {
            *(uint*)GlobalLock(memory) = value;
        }
        GlobalUnlock(memory);
        if (SetClipboardData(id, memory) == 0)
        {
            GlobalFree(memory);
        }
    }

    public enum ClipboardClear
    {
        Cleared,
        /// <summary>Someone else replaced our value: leave it.</summary>
        Changed,
        /// <summary>Another app held the clipboard open: try again later.</summary>
        Busy,
    }

    /// <summary>Empties the clipboard if nothing changed it since <paramref name="sequence"/>.</summary>
    public static ClipboardClear ClearClipboardIfUnchanged(nint owner, uint sequence)
    {
        if (GetClipboardSequenceNumber() != sequence)
        {
            return ClipboardClear.Changed;
        }
        for (var attempt = 0; !OpenClipboard(owner); attempt++)
        {
            if (attempt >= 10)
            {
                return ClipboardClear.Busy;
            }
            Thread.Sleep(20);
        }
        try
        {
            if (GetClipboardSequenceNumber() != sequence)
            {
                return ClipboardClear.Changed;
            }
            return EmptyClipboard() ? ClipboardClear.Cleared : ClipboardClear.Busy;
        }
        finally
        {
            CloseClipboard();
        }
    }
}
