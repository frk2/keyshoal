using System.Buffers.Binary;
using System.Diagnostics;
using System.Text;

namespace Keyshoal.UiTests;

/// <summary>
/// Asks the running app through the real Chrome relay, as Chrome would:
/// <c>keyshoal-chrome-host.exe chrome-extension://…/</c> with a framed request.
/// It shows what the core answers right now, without the UI.
/// </summary>
internal static class Relay
{
    public static string Ask(TestContext context, string json)
    {
        var info = new ProcessStartInfo(context.ChromeHost)
        {
            UseShellExecute = false,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            CreateNoWindow = true,
        };
        info.ArgumentList.Add("chrome-extension://" + new string('a', 32) + "/");
        using var process = Process.Start(info)!;
        var body = Encoding.UTF8.GetBytes(json);
        var header = new byte[4];
        BinaryPrimitives.WriteUInt32LittleEndian(header, (uint)body.Length);
        var input = process.StandardInput.BaseStream;
        input.Write(header);
        input.Write(body);
        input.Flush();
        var output = process.StandardOutput.BaseStream;
        output.ReadExactly(header);
        var reply = new byte[BinaryPrimitives.ReadUInt32LittleEndian(header)];
        output.ReadExactly(reply);
        process.WaitForExit(5000);
        return Encoding.UTF8.GetString(reply);
    }

    public static bool Locked(TestContext context) =>
        Ask(context, "{\"action\":\"list\",\"origin\":\"https://idle.example\"}").Contains("unlock the Keyshoal desktop app", StringComparison.Ordinal);
}
