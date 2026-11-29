using QRCoder;

namespace Keyshoal.Core;

/// <summary>The modules of a QR code, which the app draws as vector shapes so it prints sharply.</summary>
public sealed class QrMatrix
{
    private readonly bool[,] modules;

    private QrMatrix(bool[,] modules) => this.modules = modules;

    /// <summary>Modules per side, including the 4-module quiet zone.</summary>
    public int Size => modules.GetLength(0);

    public bool this[int row, int column] => modules[row, column];

    public static QrMatrix Encode(string text)
    {
        using var generator = new QRCodeGenerator();
        using var data = generator.CreateQrCode(text, QRCodeGenerator.ECCLevel.M);
        var rows = data.ModuleMatrix;
        var size = rows.Count;
        var modules = new bool[size, size];
        for (var r = 0; r < size; r++)
        {
            for (var c = 0; c < size; c++)
            {
                modules[r, c] = rows[r][c];
            }
        }
        return new QrMatrix(modules);
    }
}
