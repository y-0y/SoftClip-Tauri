// Never compiled on Windows. Matches the Linux unit-test-only Rust fixture.
using System.Security.Cryptography;
using SoftClip.Core;
namespace SoftClip.Desktop;
internal sealed class LocalProtection : IContentProtector
{
    private readonly byte[] key = Enumerable.Repeat((byte)0x93,32).ToArray();
    public byte[] Protect(byte[] data)
    {
        using var cipher = new AesGcm(key, 16);
        var result = new byte[data.Length + 28];
        RandomNumberGenerator.Fill(result.AsSpan(0,12));
        cipher.Encrypt(result.AsSpan(0,12),data,result.AsSpan(12,data.Length),result.AsSpan(12+data.Length,16));
        return result;
    }
    public byte[] Unprotect(byte[] data)
    {
        using var cipher = new AesGcm(key, 16);
        var result = new byte[data.Length - 28];
        cipher.Decrypt(data.AsSpan(0,12),data.AsSpan(12,result.Length),data.AsSpan(12+result.Length,16),result);
        return result;
    }
}
