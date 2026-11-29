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
    private static List<Rectangle>? Secrets()
    {
        var areas = new List<Rectangle>();
        try
        {
            foreach (var window in Automation.GetDesktop().FindAllChildren(cf => cf.ByClassName("WinUIDesktopWin32WindowClass")))
            {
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
            return areas;
        }
        catch (Exception error)
        {
            Console.WriteLine("  not saving a screenshot: could not locate secrets (" + error.Message + ")");
            return null;
        }
    }

    public static bool Screen(string path) => Save(Capture.Screen(), new Rectangle(System.Windows.Forms.Screen.PrimaryScreen!.Bounds.Location, Size.Empty), path);

    public static bool Region(Rectangle region, string path) => Save(Capture.Rectangle(region), region, path);

    private static bool Save(CaptureImage image, Rectangle origin, string path)
    {
        using (image)
        {
            var secrets = Secrets();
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
