using System.Buffers.Binary;
using System.Diagnostics;
using System.Security.Cryptography;
using System.Text;

namespace Keyshoal.Core;

/// <summary>
/// The app side of the Windows Chrome relay (<c>crates/keyshoal-chrome-host</c>;
/// <c>docs/spec.md</c>, "Chrome native-messaging relay").
/// <c>keyshoal-chrome-host.exe --broker &lt;pid&gt;</c> owns the per-user named
/// pipe, writes <c>R</c> when it listens, then forwards each request on its
/// stdout as a 4-byte little-endian length and JSON. The app answers on the
/// broker's stdin in the same framing. The broker exits with the app.
/// </summary>
public static class BrokerProtocol
{
    public const int MaxRequest = 4096;
    public const int MaxResponse = 512 * 1024;
    public const byte Ready = 0x52;
    public const string Rejected = "{\"error\":\"Keyshoal rejected the request.\"}";

    /// <summary>
    /// Serves one request. False at the end of the stream or when the broker
    /// breaks the protocol; the caller then stops the broker.
    /// </summary>
    public static bool ServeOne(Stream fromBroker, Stream toBroker, Func<string, string> answer)
    {
        Span<byte> header = stackalloc byte[4];
        if (!ReadExactly(fromBroker, header))
        {
            return false;
        }
        var length = BinaryPrimitives.ReadUInt32LittleEndian(header);
        if (length < 2 || length > MaxRequest)
        {
            return false;
        }
        var request = new byte[length];
        byte[]? reply = null;
        try
        {
            if (!ReadExactly(fromBroker, request))
            {
                return false;
            }
            string result;
            try
            {
                result = answer(new UTF8Encoding(false, true).GetString(request));
            }
            catch (Exception)
            {
                result = Rejected;
            }
            reply = Encoding.UTF8.GetBytes(result);
            if (reply.Length < 2 || reply.Length > MaxResponse)
            {
                return false;
            }
            var frame = new byte[4 + reply.Length];
            try
            {
                BinaryPrimitives.WriteUInt32LittleEndian(frame, (uint)reply.Length);
                reply.CopyTo(frame, 4);
                toBroker.Write(frame);
                toBroker.Flush();
            }
            finally
            {
                CryptographicOperations.ZeroMemory(frame);
            }
            return true;
        }
        catch (IOException)
        {
            return false;
        }
        finally
        {
            CryptographicOperations.ZeroMemory(request);
            if (reply is not null)
            {
                CryptographicOperations.ZeroMemory(reply);
            }
        }
    }

    private static bool ReadExactly(Stream stream, Span<byte> buffer)
    {
        var read = 0;
        while (read < buffer.Length)
        {
            var n = stream.Read(buffer[read..]);
            if (n == 0)
            {
                return false;
            }
            read += n;
        }
        return true;
    }
}

/// <summary>A running <c>keyshoal-chrome-host.exe --broker</c> child.</summary>
public sealed class ChromeBroker : IDisposable
{
    private readonly Process process;
    private readonly Thread thread;
    private int stopped;

    /// <summary>Raised once, on a background thread, when the broker exits.</summary>
    public event Action? Stopped;

    private ChromeBroker(Process process, Func<string, string> answer)
    {
        this.process = process;
        thread = new Thread(() => Serve(answer)) { IsBackground = true, Name = "Keyshoal Chrome broker" };
    }

    public bool IsRunning => Volatile.Read(ref stopped) == 0;

    /// <summary>Starts the broker and waits up to 3.5 seconds for it to listen.</summary>
    public static ChromeBroker Start(string hostExe, Func<string, string> answer)
    {
        var info = new ProcessStartInfo(hostExe)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
        };
        info.ArgumentList.Add("--broker");
        info.ArgumentList.Add(Environment.ProcessId.ToString(System.Globalization.CultureInfo.InvariantCulture));
        var process = Process.Start(info) ?? throw new InvalidOperationException("Could not launch the Windows Chrome bridge.");
        process.ErrorDataReceived += (_, _) => { };
        process.BeginErrorReadLine();
        var output = process.StandardOutput.BaseStream;
        var ready = new byte[1];
        var read = output.ReadAsync(ready, 0, 1);
        if (!read.Wait(TimeSpan.FromMilliseconds(3500)) || read.Result != 1 || ready[0] != BrokerProtocol.Ready)
        {
            Kill(process);
            throw new InvalidOperationException("Could not start the private Windows Chrome pipe.");
        }
        var broker = new ChromeBroker(process, answer);
        broker.thread.Start();
        return broker;
    }

    private void Serve(Func<string, string> answer)
    {
        try
        {
            var input = process.StandardInput.BaseStream;
            var output = process.StandardOutput.BaseStream;
            while (BrokerProtocol.ServeOne(output, input, answer))
            {
            }
        }
        catch (Exception)
        {
            // The broker went away or broke the protocol.
        }
        finally
        {
            Stop();
        }
    }

    private void Stop()
    {
        if (Interlocked.Exchange(ref stopped, 1) != 0)
        {
            return;
        }
        Kill(process);
        Stopped?.Invoke();
    }

    private static void Kill(Process process)
    {
        try
        {
            if (!process.HasExited)
            {
                process.Kill();
            }
        }
        catch (InvalidOperationException)
        {
        }
        catch (System.ComponentModel.Win32Exception)
        {
        }
    }

    public void Dispose()
    {
        Stop();
        process.Dispose();
    }
}
