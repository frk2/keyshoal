using Keyshoal.Core;
using Keyshoal.Ffi;
using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Windows.Foundation;

namespace Keyshoal.App;

/// <summary>The QR code as one vector path, so it is sharp on screen and on paper.</summary>
internal static class QrView
{
    public static FrameworkElement Create(string text, double size, string name)
    {
        var matrix = QrMatrix.Encode(text);
        var group = new GeometryGroup { FillRule = FillRule.Nonzero };
        var cell = size / matrix.Size;
        for (var r = 0; r < matrix.Size; r++)
        {
            for (var c = 0; c < matrix.Size; c++)
            {
                if (matrix[r, c])
                {
                    group.Children.Add(new RectangleGeometry { Rect = new Rect(c * cell, r * cell, cell + 0.02, cell + 0.02) });
                }
            }
        }
        var path = new Microsoft.UI.Xaml.Shapes.Path { Data = group, Fill = new SolidColorBrush(Colors.Black) };
        var frame = new AutomationGroup
        {
            Width = size,
            Height = size,
            Background = new SolidColorBrush(Colors.White),
        };
        frame.Children.Add(path);
        AutomationProperties.SetName(frame, name);
        return frame;
    }
}

/// <summary>
/// The Emergency Kit, drawn the same way on screen and on paper: always black
/// on white, whatever the app theme.
/// </summary>
internal static class KitCard
{
    public static FrameworkElement Create(EmergencyKit kit, bool forPrint)
    {
        var black = new SolidColorBrush(Colors.Black);
        var grey = new SolidColorBrush(ColorHelper.FromArgb(255, 0x4A, 0x55, 0x68));
        TextBlock T(string text, double size, bool bold = false, Brush? brush = null) => new()
        {
            Text = text,
            FontSize = size,
            FontWeight = bold ? Ui.SemiBold : Microsoft.UI.Text.FontWeights.Normal,
            Foreground = brush ?? black,
            TextWrapping = TextWrapping.Wrap,
        };

        var groups = new Grid { ColumnSpacing = 14, RowSpacing = 8 };
        for (var c = 0; c < 4; c++)
        {
            groups.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        }
        for (var r = 0; r < 4; r++)
        {
            groups.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        }
        for (var i = 0; i < kit.Groups.Length; i++)
        {
            var cell = new StackPanel { Spacing = 0 };
            cell.Children.Add(T((i + 1).ToString(System.Globalization.CultureInfo.InvariantCulture), 10, brush: grey));
            var group = T(kit.Groups[i], 22, true);
            group.FontFamily = Ui.Mono;
            // Not selectable: Ctrl+C would put the key in clipboard history.
            group.IsTextSelectionEnabled = false;
            if (!forPrint)
            {
                AutomationProperties.SetAutomationId(group, "KitGroup" + i);
                AutomationProperties.SetName(group, $"Group {i + 1}: {string.Join(" ", kit.Groups[i].ToCharArray())}");
            }
            cell.Children.Add(group);
            Grid.SetRow(cell, i / 4);
            Grid.SetColumn(cell, i % 4);
            groups.Children.Add(cell);
        }

        var left = new StackPanel { Spacing = 4 };
        left.Children.Add(T("Recovery key", 13, true, grey));
        left.Children.Add(groups);

        var qr = QrView.Create(kit.QrPayload, forPrint ? 170 : 150, "Recovery key QR code");
        var qrColumn = new StackPanel { Spacing = 6, VerticalAlignment = VerticalAlignment.Top };
        qrColumn.Children.Add(qr);
        var qrNote = T("Holds only the recovery key", 10, brush: grey);
        qrNote.MaxWidth = 170;
        qrNote.TextAlignment = TextAlignment.Center;
        qrColumn.Children.Add(qrNote);

        var keyRow = new Grid { ColumnSpacing = 24 };
        keyRow.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        keyRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        keyRow.Children.Add(left);
        Grid.SetColumn(qrColumn, 1);
        keyRow.Children.Add(qrColumn);

        var passLine = new Border
        {
            Height = 36,
            BorderBrush = grey,
            BorderThickness = new Thickness(0, 0, 0, 1),
        };

        var body = new StackPanel { Spacing = 10 };
        body.Children.Add(T("Keyshoal Emergency Kit", 26, true));
        body.Children.Add(T($"{kit.VaultName} · created {Labels.Date(kit.CreatedAtMs)}", 14, brush: grey));
        body.Children.Add(new Border { Height = 8 });
        body.Children.Add(keyRow);
        body.Children.Add(new Border { Height = 8 });
        body.Children.Add(T("Passphrase (write it here, or keep it only in your head)", 13, true, grey));
        body.Children.Add(passLine);
        body.Children.Add(new Border { Height = 8 });
        body.Children.Add(T(
            "Print this or save the PDF somewhere offline. Keyshoal can't recover your vault without it. " +
            "Keep it apart from your devices. On the Forgot passphrase screen, type the recovery key or paste the text the QR code holds.",
            12, brush: grey));

        var card = new Border
        {
            Child = body,
            Background = new SolidColorBrush(Colors.White),
            BorderBrush = new SolidColorBrush(ColorHelper.FromArgb(255, 0xC7, 0xD2, 0xE1)),
            BorderThickness = new Thickness(forPrint ? 0 : 1),
            CornerRadius = new CornerRadius(forPrint ? 0 : 8),
            Padding = new Thickness(forPrint ? 0 : 28),
            RequestedTheme = ElementTheme.Light,
        };
        if (forPrint)
        {
            return card;
        }
        var wrapper = new AutomationGroup();
        wrapper.Children.Add(card);
        AutomationProperties.SetAutomationId(wrapper, "KitCard");
        AutomationProperties.SetName(wrapper, "Emergency Kit");
        return wrapper;
    }
}
