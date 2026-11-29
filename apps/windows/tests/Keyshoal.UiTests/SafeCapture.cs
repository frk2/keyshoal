using System.Drawing;
using System.Drawing.Imaging;
using FlaUI.Core.AutomationElements;
using FlaUI.Core.Capturing;
using FlaUI.UIA3;

namespace Keyshoal.UiTests;

/// <summary>
/// Every screenshot goes through here. Random secrets (the Emergency Kit,
/// QR codes, setup codes, typed recovery keys and kit groups) are painted over
/// in every Keyshoal window first; if they cannot be located, the picture is
/// not saved. Only the fixed test passwords may appear.
/// </summary>
internal static class SafeCapture
{
    private static readonly string[] SecretIds = ["KitCard", "SetupCodeText", "SetupCode", "RecoveryKey", "KitCheck0", "KitCheck1"];
    private static readonly string[] SecretNames = ["Recovery key QR code", "Setup code QR code"];
    private static readonly UIA3Automation Automation = new();

    /// <summary>The areas to paint over, in screen coordinates; null if a Keyshoal window could not be inspected.</summary>
    private static List<Rectangle>? Secrets(nint only)
    {
        var areas = new List<Rectangle>();
        try
        {
            foreach (var window in Automation.GetDesktop().FindAllChildren(cf => cf.ByClassName("WinUIDesktopWin32WindowClass")))
            {
                if (only != 0 && window.Properties.NativeWindowHandle.ValueOrDefault != only)
                {
                    continue;
                }
                var found = window.FindAllDescendants(cf =>
                {
                    FlaUI.Core.Conditions.ConditionBase condition = cf.ByAutomationId(SecretIds[0]);
                    foreach (var id in SecretIds.Skip(1))
                    {
                        condition = condition.Or(cf.ByAutomationId(id));
                    }
                    foreach (var name in SecretNames)
                    {
                        condition = condition.Or(cf.ByName(name));
                    }
                    return condition;
                });
                areas.AddRange(found.Select(e => e.BoundingRectangle).Where(r => !r.IsEmpty));
            }
            if (only == 0)
            {
                // Windows' print dialog previews the kit. Its content is not in
                // the UI Automation tree, so everything right of its settings
                // column is painted over.
                foreach (var dialog in Automation.GetDesktop().FindAllChildren(cf => cf.ByClassName("ApplicationFrameWindow")))
                {
                    var r = dialog.BoundingRectangle;
                    if (!r.IsEmpty && r.Width > 320)
                    {
                        areas.Add(Rectangle.FromLTRB(r.Left + 320, r.Top + 40, r.Right, r.Bottom));
                    }
                }
            }
            return areas;
        }
        catch (Exception error)
        {
            Console.WriteLine("  not saving a screenshot: could not locate secrets (" + error.Message + ")");
            return null;
        }
    }

    /// <summary>The whole screen, with the secrets of every Keyshoal window painted over.</summary>
    public static bool Screen(string path) => Save(Capture.Screen(), new Rectangle(System.Windows.Forms.Screen.PrimaryScreen!.Bounds.Location, Size.Empty), path, 0);

    /// <summary>One foreground Keyshoal window: only its own secrets can show.</summary>
    public static bool Window(nint hwnd, Rectangle region, string path) => Save(Capture.Rectangle(region), region, path, hwnd);

    private static bool Save(CaptureImage image, Rectangle origin, string path, nint only)
    {
        using (image)
        {
            var secrets = Secrets(only);
            if (secrets is null)
            {
                return false;
            }
            using (var g = Graphics.FromImage(image.Bitmap))
            using (var font = new Font("Segoe UI", 9))
            {
                foreach (var area in secrets)
                {
                    var r = area;
                    r.Offset(-origin.X, -origin.Y);
                    g.FillRectangle(Brushes.DimGray, r);
                    g.DrawString("redacted", font, Brushes.White, r.X + 4, r.Y + 2);
                }
            }
            image.Bitmap.Save(path, ImageFormat.Png);
            return true;
        }
    }
}
