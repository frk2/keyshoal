using System.Runtime.InteropServices;

namespace Keyshoal.UiTests;

/// <summary>Reads what Keyshoal put on the clipboard, including the history and cloud formats.</summary>
internal static partial class ClipboardProbe
{
    private const uint CF_UNICODETEXT = 13;

    [LibraryImport("user32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool OpenClipboard(nint owner);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool CloseClipboard();

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool IsClipboardFormatAvailable(uint format);

    [LibraryImport("user32.dll")]
    private static partial nint GetClipboardData(uint format);

    [LibraryImport("user32.dll", EntryPoint = "RegisterClipboardFormatW", StringMarshalling = StringMarshalling.Utf16)]
    private static partial uint RegisterClipboardFormat(string name);

    [LibraryImport("kernel32.dll")]
    private static partial nint GlobalLock(nint memory);

    [LibraryImport("kernel32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool GlobalUnlock(nint memory);

    [LibraryImport("kernel32.dll")]
    private static partial nuint GlobalSize(nint memory);

    public sealed record Snapshot(string? Text, uint? CanIncludeInHistory, uint? CanUploadToCloud, bool ExcludedFromMonitors);

    public static Snapshot Read()
    {
        for (var attempt = 0; !OpenClipboard(0); attempt++)
        {
            if (attempt > 50)
            {
                throw new CheckFailed("The clipboard stayed busy.");
            }
            Thread.Sleep(20);
        }
        try
        {
            string? text = null;
            if (IsClipboardFormatAvailable(CF_UNICODETEXT))
            {
                var handle = GetClipboardData(CF_UNICODETEXT);
                var pointer = GlobalLock(handle);
                text = Marshal.PtrToStringUni(pointer);
                GlobalUnlock(handle);
            }
            return new Snapshot(
                text,
                Dword("CanIncludeInClipboardHistory"),
                Dword("CanUploadToCloudClipboard"),
                IsClipboardFormatAvailable(RegisterClipboardFormat("ExcludeClipboardContentFromMonitorProcessing")));
        }
        finally
        {
            CloseClipboard();
        }
    }

    private static uint? Dword(string name)
    {
        var format = RegisterClipboardFormat(name);
        if (!IsClipboardFormatAvailable(format))
        {
            return null;
        }
        var handle = GetClipboardData(format);
        if (handle == 0 || GlobalSize(handle) < 4)
        {
            return null;
        }
        var value = (uint)Marshal.ReadInt32(GlobalLock(handle));
        GlobalUnlock(handle);
        return value;
    }

    /// <summary>Holds the clipboard open, as a busy app would.</summary>
    public static void HoldOpen(TimeSpan time)
    {
        for (var attempt = 0; !OpenClipboard(0); attempt++)
        {
            if (attempt > 50)
            {
                throw new CheckFailed("Could not open the clipboard.");
            }
            Thread.Sleep(20);
        }
        try
        {
            Thread.Sleep(time);
        }
        finally
        {
            CloseClipboard();
        }
    }

    /// <summary>Puts the test's own text on the clipboard.</summary>
    public static void SetText(string text)
    {
        var thread = new Thread(() => System.Windows.Forms.Clipboard.SetText(text));
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        thread.Join();
    }
}
