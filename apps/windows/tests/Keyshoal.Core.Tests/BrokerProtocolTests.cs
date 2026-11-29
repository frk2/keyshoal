using System.Buffers.Binary;
using System.Text;
using Xunit;

namespace Keyshoal.Core.Tests;

public sealed class BrokerProtocolTests
{
    private static byte[] Frame(string json)
    {
        var body = Encoding.UTF8.GetBytes(json);
        var frame = new byte[4 + body.Length];
        BinaryPrimitives.WriteUInt32LittleEndian(frame, (uint)body.Length);
        body.CopyTo(frame, 4);
        return frame;
    }

    private static string ReadReply(byte[] written)
    {
        var length = BinaryPrimitives.ReadUInt32LittleEndian(written);
        Assert.Equal(written.Length - 4, (int)length);
        return Encoding.UTF8.GetString(written, 4, (int)length);
    }

    [Fact]
    public void AnswersEachFramedRequestInOrder()
    {
        var input = new MemoryStream([.. Frame("{\"action\":\"list\"}"), .. Frame("{\"n\":2}")]);
        var seen = new List<string>();
        var first = new MemoryStream();
        Assert.True(BrokerProtocol.ServeOne(input, first, r => { seen.Add(r); return "{\"ok\":1}"; }));
        Assert.Equal("{\"ok\":1}", ReadReply(first.ToArray()));
        var second = new MemoryStream();
        Assert.True(BrokerProtocol.ServeOne(input, second, r => { seen.Add(r); return "{\"ok\":2}"; }));
        Assert.Equal(["{\"action\":\"list\"}", "{\"n\":2}"], seen);
        Assert.False(BrokerProtocol.ServeOne(input, new MemoryStream(), r => r));
    }

    [Theory]
    [InlineData(0u)]
    [InlineData(1u)]
    [InlineData(4097u)]
    public void RefusesBadLengths(uint length)
    {
        var frame = new byte[4 + 8];
        BinaryPrimitives.WriteUInt32LittleEndian(frame, length);
        var output = new MemoryStream();
        Assert.False(BrokerProtocol.ServeOne(new MemoryStream(frame), output, r => r));
        Assert.Equal(0, output.Length);
    }

    [Fact]
    public void StopsOnATruncatedRequest()
    {
        var frame = Frame("{\"action\":\"list\"}")[..10];
        Assert.False(BrokerProtocol.ServeOne(new MemoryStream(frame), new MemoryStream(), r => r));
    }

    [Fact]
    public void AnswersAFailingHandlerWithARejection()
    {
        var output = new MemoryStream();
        Assert.True(BrokerProtocol.ServeOne(new MemoryStream(Frame("{}")), output, _ => throw new InvalidOperationException()));
        Assert.Equal(BrokerProtocol.Rejected, ReadReply(output.ToArray()));
    }

    [Fact]
    public void RejectsInvalidUtf8()
    {
        var frame = new byte[] { 2, 0, 0, 0, 0xff, 0xfe };
        var output = new MemoryStream();
        Assert.True(BrokerProtocol.ServeOne(new MemoryStream(frame), output, r => r));
        Assert.Equal(BrokerProtocol.Rejected, ReadReply(output.ToArray()));
    }

    [Fact]
    public void StopsInsteadOfSendingAnOversizedReply()
    {
        var output = new MemoryStream();
        Assert.False(BrokerProtocol.ServeOne(new MemoryStream(Frame("{}")), output, _ => new string('x', BrokerProtocol.MaxResponse + 1)));
        Assert.Equal(0, output.Length);
    }

    [Fact]
    public void FillAnswerThroughTheProtocol()
    {
        var dir = Path.Combine(Path.GetTempPath(), "ks-cs-" + Guid.NewGuid().ToString("N")[..12]);
        try
        {
            using var vault = new Ffi.Keyshoal(dir);
            vault.Create(BindingTests.Pass, "Personal vault");
            var id = vault.Save(new Ffi.LoginInput("Fixture", "https://127.0.0.1:8443", "demo-login", "fixture-password-1"), null);
            var output = new MemoryStream();
            Assert.True(BrokerProtocol.ServeOne(
                new MemoryStream(Frame($"{{\"action\":\"fill\",\"origin\":\"https://127.0.0.1:8443\",\"id\":\"{id}\"}}")),
                output, vault.FillAnswer));
            var reply = ReadReply(output.ToArray());
            Assert.Contains("fixture-password-1", reply);
            Assert.Contains("demo-login", reply);
            vault.Lock();
            output = new MemoryStream();
            Assert.True(BrokerProtocol.ServeOne(new MemoryStream(Frame("{\"action\":\"list\",\"origin\":\"https://127.0.0.1:8443\"}")), output, vault.FillAnswer));
            Assert.Contains("error", ReadReply(output.ToArray()));
        }
        finally
        {
            Directory.Delete(dir, true);
        }
    }
}
