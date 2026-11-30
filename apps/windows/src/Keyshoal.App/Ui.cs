using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace Keyshoal.App;

/// <summary>
/// A panel that appears in UI Automation as a group, so its name and
/// automation ID reach screen readers and tests. Plain panels and borders have
/// no automation peer.
/// </summary>
internal sealed partial class AutomationGroup : Grid
{
    protected override Microsoft.UI.Xaml.Automation.Peers.AutomationPeer OnCreateAutomationPeer() =>
        new Microsoft.UI.Xaml.Automation.Peers.FrameworkElementAutomationPeer(this);
}

/// <summary>
/// Small builders for the code-built UI. Every control a test or a screen
/// reader needs gets an automation ID and a name here.
/// </summary>
internal static class Ui
{
    public static T Id<T>(this T element, string automationId) where T : FrameworkElement
    {
        AutomationProperties.SetAutomationId(element, automationId);
        return element;
    }

    public static T Named<T>(this T element, string name) where T : DependencyObject
    {
        AutomationProperties.SetName(element, name);
        return element;
    }

    public static T Margin<T>(this T element, double left, double top, double right, double bottom) where T : FrameworkElement
    {
        element.Margin = new Thickness(left, top, right, bottom);
        return element;
    }

    public static Brush Brush(string key)
    {
        if (Application.Current.Resources.TryGetValue(key, out var value) && value is Brush brush)
        {
            return brush;
        }
        App.Log("Missing theme brush " + key);
        return new SolidColorBrush(Microsoft.UI.Colors.Gray);
    }

    public static TextBlock Text(string text, string style = "BodyTextBlockStyle", bool wrap = true)
    {
        var block = new TextBlock { Text = text, TextWrapping = wrap ? TextWrapping.Wrap : TextWrapping.NoWrap };
        if (Application.Current.Resources.TryGetValue(style, out var value) && value is Style s)
        {
            block.Style = s;
        }
        return block;
    }

    public static TextBlock Heading(string text, string style = "TitleTextBlockStyle")
    {
        var block = Text(text, style);
        AutomationProperties.SetHeadingLevel(block, Microsoft.UI.Xaml.Automation.Peers.AutomationHeadingLevel.Level1);
        return block;
    }

    public static TextBlock Secondary(string text)
    {
        var block = Text(text, "CaptionTextBlockStyle");
        block.Foreground = Brush("TextFillColorSecondaryBrush");
        return block;
    }

    public static TextBlock Label(string text)
    {
        var block = Text(text, "BodyStrongTextBlockStyle");
        block.Margin = new Thickness(0, 12, 0, 4);
        return block;
    }

    public static Button Button(string text, RoutedEventHandler click, bool accent = false, string? id = null)
    {
        var button = new Button { Content = text };
        if (accent)
        {
            button.Style = (Style)Application.Current.Resources["AccentButtonStyle"];
        }
        button.Click += click;
        AutomationProperties.SetName(button, text);
        if (id is not null)
        {
            AutomationProperties.SetAutomationId(button, id);
        }
        return button;
    }

    public static Button IconButton(string glyph, string name, RoutedEventHandler click, string? id = null)
    {
        var button = new Button
        {
            Content = new FontIcon { Glyph = glyph, FontSize = 14 },
            Padding = new Thickness(8, 6, 8, 6),
        };
        ToolTipService.SetToolTip(button, name);
        AutomationProperties.SetName(button, name);
        if (id is not null)
        {
            AutomationProperties.SetAutomationId(button, id);
        }
        button.Click += click;
        return button;
    }

    public static HyperlinkButton Link(string text, RoutedEventHandler click, string id)
    {
        var link = new HyperlinkButton { Content = text, Padding = new Thickness(0, 4, 0, 4) };
        link.Click += click;
        AutomationProperties.SetName(link, text);
        AutomationProperties.SetAutomationId(link, id);
        return link;
    }

    public static TextBox TextBox(string header, string id, string? placeholder = null)
    {
        var box = new TextBox { Header = header, PlaceholderText = placeholder ?? "", IsSpellCheckEnabled = false };
        AutomationProperties.SetName(box, header);
        AutomationProperties.SetAutomationId(box, id);
        return box;
    }

    /// <summary>
    /// A box that holds a secret the user types or pastes (recovery key,
    /// setup code, kit groups): no prediction or spell check, and no copy or
    /// cut, which would bypass the private clipboard.
    /// </summary>
    public static TextBox Secret(TextBox box)
    {
        box.IsTextPredictionEnabled = false;
        box.IsSpellCheckEnabled = false;
        box.CopyingToClipboard += (_, e) => e.Handled = true;
        box.CuttingToClipboard += (_, e) => e.Handled = true;
        return box;
    }

    public static PasswordBox Password(string header, string id)
    {
        var box = new PasswordBox { Header = header, PasswordRevealMode = PasswordRevealMode.Peek };
        AutomationProperties.SetName(box, header);
        AutomationProperties.SetAutomationId(box, id);
        return box;
    }

    public static StackPanel Stack(double spacing, params UIElement[] children)
    {
        var panel = new StackPanel { Spacing = spacing };
        foreach (var child in children)
        {
            panel.Children.Add(child);
        }
        return panel;
    }

    public static StackPanel Row(double spacing, params UIElement[] children)
    {
        var panel = Stack(spacing, children);
        panel.Orientation = Orientation.Horizontal;
        return panel;
    }

    /// <summary>A message line under a form; tests read it by its ID.</summary>
    public static InfoBar Message(string id)
    {
        var bar = new InfoBar { IsOpen = false, IsClosable = false, Severity = InfoBarSeverity.Error };
        AutomationProperties.SetAutomationId(bar, id);
        AutomationProperties.SetLiveSetting(bar, Microsoft.UI.Xaml.Automation.Peers.AutomationLiveSetting.Assertive);
        return bar;
    }

    public static void Show(this InfoBar bar, string message, InfoBarSeverity severity = InfoBarSeverity.Error)
    {
        bar.Severity = severity;
        bar.Message = message;
        bar.IsOpen = true;
        AutomationProperties.SetName(bar, message);
    }

    public static void Hide(this InfoBar bar)
    {
        bar.IsOpen = false;
        bar.Message = "";
    }

    /// <summary>A centred column for the screens before the vault opens.</summary>
    public static UIElement Centered(UIElement content, double width = 440)
    {
        var column = new Grid { MaxWidth = width, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
        column.Margin = new Thickness(16);
        column.Children.Add(content);
        return new ScrollViewer { Content = column, VerticalScrollBarVisibility = ScrollBarVisibility.Auto };
    }

    /// <summary>A card on the layer background, as Fluent settings pages use.</summary>
    public static Border Card(UIElement child, double padding = 12)
    {
        return new Border
        {
            Child = child,
            Padding = new Thickness(padding),
            CornerRadius = new CornerRadius(8),
            BorderThickness = new Thickness(1),
            Background = Brush("CardBackgroundFillColorDefaultBrush"),
            BorderBrush = Brush("CardStrokeColorDefaultBrush"),
        };
    }

    public static Windows.UI.Text.FontWeight SemiBold => FontWeights.SemiBold;

    public static readonly FontFamily Mono = new("Cascadia Mono, Consolas");

    public const string Masked = "••••••••••••";
}
