using Keyshoal.Core;
using Keyshoal.Ffi;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;

using Vault = Keyshoal.Ffi.Keyshoal;

namespace Keyshoal.App;

/// <summary>The login list with search, and a detail pane that shows, edits or resolves one login.</summary>
internal sealed class LoginsPage
{
    private const uint GeneratedLength = 28;

    private readonly MainWindow window;
    private readonly AppController app;
    private readonly Grid root = new();
    private readonly TextBox search;
    private readonly ListView list = new() { SelectionMode = ListViewSelectionMode.Single };
    private readonly ScrollViewer detail = new() { VerticalScrollBarVisibility = ScrollBarVisibility.Auto };
    private readonly TextBlock count = Ui.Secondary("");
    private LoginSummary[] logins = [];
    private string? selectedId;
    private bool editing;
    private bool updatingList;

    public LoginsPage(MainWindow window, AppController app, string? notice)
    {
        this.window = window;
        this.app = app;
        AutomationProperties.SetAutomationId(list, "LoginList");
        AutomationProperties.SetName(list, "Logins");

        search = new TextBox { PlaceholderText = "Search", IsSpellCheckEnabled = false };
        search.Id("SearchBox").Named("Search logins");
        search.TextChanged += (_, _) => Refresh();

        var add = Ui.Button("Add login", (_, _) => Edit(null), accent: true, id: "AddLogin");
        var top = new Grid { ColumnSpacing = 8 };
        top.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        top.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        top.Children.Add(search);
        Grid.SetColumn(add, 1);
        top.Children.Add(add);

        list.SelectionChanged += (_, _) =>
        {
            if (updatingList)
            {
                return;
            }
            if (list.SelectedItem is ListViewItem { Tag: string id })
            {
                selectedId = id;
                editing = false;
                ShowDetail();
            }
        };

        var left = new Grid { RowSpacing = 6, Padding = new Thickness(12, 8, 8, 8) };
        left.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        left.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
        left.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        left.Children.Add(top);
        Grid.SetRow(list, 1);
        left.Children.Add(list);
        Grid.SetRow(count, 2);
        left.Children.Add(count);

        var right = new Border
        {
            Child = detail,
            Background = Ui.Brush("LayerFillColorDefaultBrush"),
            BorderBrush = Ui.Brush("CardStrokeColorDefaultBrush"),
            BorderThickness = new Thickness(1, 0, 0, 0),
        };
        var split = new Grid();
        split.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(290) });
        split.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        split.Children.Add(left);
        Grid.SetColumn(right, 1);
        split.Children.Add(right);
        root.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
        root.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
        if (notice is not null)
        {
            // Above the list, so refreshes of the detail pane keep it.
            var bar = Ui.Message("ShellNotice");
            bar.Show(notice, InfoBarSeverity.Success);
            bar.IsClosable = true;
            bar.Margin = new Thickness(12, 8, 12, 0);
            root.Children.Add(bar);
        }
        Grid.SetRow(split, 1);
        root.Children.Add(split);

        Refresh();
    }

    public UIElement Root => root;

    /// <summary>Reloads the list after a change here or by sync.</summary>
    public void Refresh()
    {
        var vault = app.Vault;
        if (vault is null || app.State != VaultState.Unlocked)
        {
            return;
        }
        try
        {
            var query = search.Text.Trim();
            logins = query.Length == 0 ? vault.List() : vault.Search(query);
        }
        catch (KeyshoalException)
        {
            return;
        }
        updatingList = true;
        list.Items.Clear();
        foreach (var login in logins)
        {
            list.Items.Add(Item(login, login.Conflict ? VersionCount(vault, login.Id) : 1));
        }
        var selected = list.Items.OfType<ListViewItem>().FirstOrDefault(i => (string)i.Tag == selectedId);
        list.SelectedItem = selected;
        updatingList = false;
        count.Text = logins.Length == 1 ? "1 login" : $"{logins.Length} logins";
        if (!editing)
        {
            ShowDetail();
        }
    }

    private static int VersionCount(Vault vault, string id)
    {
        try
        {
            return vault.Versions(id).Length;
        }
        catch (KeyshoalException)
        {
            return 2;
        }
    }

    private static ListViewItem Item(LoginSummary login, int versions)
    {
        var grid = new Grid { ColumnSpacing = 8, Padding = new Thickness(0, 2, 0, 2) };
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        var title = Ui.Text(login.Title, "BodyStrongTextBlockStyle", wrap: false);
        title.TextTrimming = TextTrimming.CharacterEllipsis;
        var user = Ui.Secondary(login.Username.Length > 0 ? login.Username : login.Origin);
        user.TextTrimming = TextTrimming.CharacterEllipsis;
        user.TextWrapping = TextWrapping.NoWrap;
        grid.Children.Add(Ui.Stack(0, title, user));
        if (login.Conflict)
        {
            var badge = Ui.Row(4,
                new FontIcon { Glyph = "", FontSize = 12, Foreground = Ui.Brush("SystemFillColorCautionBrush") },
                Ui.Secondary(Labels.Versions(versions)));
            badge.VerticalAlignment = VerticalAlignment.Center;
            Grid.SetColumn(badge, 1);
            grid.Children.Add(badge);
        }
        var item = new ListViewItem { Content = grid, Tag = login.Id };
        AutomationProperties.SetName(item, login.Conflict ? login.Title + ", conflict" : login.Title);
        return item;
    }

    private StackPanel Placeholder()
    {
        if (logins.Length == 0 && search.Text.Trim().Length == 0)
        {
            return Ui.Stack(12,
                Ui.Heading("No logins yet"),
                Ui.Text("Add the logins you use. Keyshoal can generate a strong password for each, and Chrome can fill them in from this PC."),
                Ui.Button("Add login", (_, _) => Edit(null), id: "AddFirstLogin"));
        }
        return Ui.Stack(12, Ui.Secondary(logins.Length == 0 ? "No logins match your search." : "Select a login to see it."));
    }

    private void ShowDetail()
    {
        var login = logins.FirstOrDefault(l => l.Id == selectedId);
        if (login is null)
        {
            selectedId = null;
            detail.Content = Placeholder().Margin(16, 12, 16, 16);
            return;
        }
        detail.Content = (login.Conflict ? ConflictView(login) : DetailView(login)).Margin(16, 12, 16, 16);
    }

    private StackPanel DetailView(LoginSummary login)
    {
        var note = Ui.Secondary("").Id("CopyNote");
        AutomationProperties.SetLiveSetting(note, Microsoft.UI.Xaml.Automation.Peers.AutomationLiveSetting.Polite);
        var password = Ui.Text(Ui.Masked, "BodyTextBlockStyle", wrap: true).Id("PasswordValue");
        password.FontFamily = Ui.Mono;
        password.IsTextSelectionEnabled = false;
        var reveal = new ToggleButton { Content = new FontIcon { Glyph = "", FontSize = 14 }, Padding = new Thickness(8, 6, 8, 6) };
        reveal.Id("RevealPassword").Named("Reveal password");
        ToolTipService.SetToolTip(reveal, "Reveal password");
        reveal.Checked += (_, _) =>
        {
            app.Touch();
            try
            {
                password.Text = app.Vault!.Reveal(login.Id, null);
                reveal.Named("Hide password");
            }
            catch (KeyshoalException error)
            {
                note.Text = error.Message;
                reveal.IsChecked = false;
            }
        };
        reveal.Unchecked += (_, _) =>
        {
            password.Text = Ui.Masked;
            reveal.Named("Reveal password");
        };
        void Copy(Func<string> value, string what)
        {
            try
            {
                app.CopySecret(value());
                note.Text = $"{what} copied · clears in 30 s";
            }
            catch (Exception error) when (error is KeyshoalException or InvalidOperationException)
            {
                note.Text = error.Message;
            }
        }

        var fields = new Grid { ColumnSpacing = 8, RowSpacing = 6 };
        fields.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(96) });
        fields.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        fields.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        void Row(int row, string label, FrameworkElement value, UIElement actions)
        {
            fields.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            var name = Ui.Secondary(label);
            name.VerticalAlignment = VerticalAlignment.Center;
            Grid.SetRow(name, row);
            fields.Children.Add(name);
            value.VerticalAlignment = VerticalAlignment.Center;
            Grid.SetRow(value, row);
            Grid.SetColumn(value, 1);
            fields.Children.Add(value);
            Grid.SetRow((FrameworkElement)actions, row);
            Grid.SetColumn((FrameworkElement)actions, 2);
            fields.Children.Add(actions);
        }
        var username = Ui.Text(login.Username.Length > 0 ? login.Username : "—").Id("UsernameValue");
        username.IsTextSelectionEnabled = true;
        Row(0, "Username", username, Ui.Row(4,
            Ui.IconButton("", "Copy username", (_, _) => Copy(() => login.Username, "Username"), "CopyUsername")));
        Row(1, "Password", password, Ui.Row(4, reveal,
            Ui.IconButton("", "Copy password", (_, _) => Copy(() => app.Vault!.Reveal(login.Id, null), "Password"), "CopyPassword")));

        var origin = Ui.Secondary(login.Origin.Length > 0 ? login.Origin : "No website").Id("DetailOrigin");
        origin.IsTextSelectionEnabled = true;
        var view = Ui.Stack(8,
            Ui.Heading(login.Title).Id("DetailTitle"),
            origin,
            Ui.Card(fields),
            note,
            Ui.Row(8,
                Ui.Button("Copy password", (_, _) => Copy(() => app.Vault!.Reveal(login.Id, null), "Password"), accent: true, id: "CopyPasswordButton"),
                Ui.Button("Edit", (_, _) => Edit(login), id: "EditLogin"),
                Ui.Button("Delete", (_, _) => Delete(login), id: "DeleteLogin")));
        if (HistoryCard(login, note) is { } history)
        {
            view.Children.Insert(4, history);
        }
        return view;
    }

    /// <summary>
    /// The passwords this login replaced, masked, each with Reveal and Copy.
    /// Each button reads the history again, so no password is kept meanwhile.
    /// </summary>
    private UIElement? HistoryCard(LoginSummary login, TextBlock note)
    {
        ulong[] dates;
        try
        {
            dates = app.Vault!.PasswordHistory(login.Id, null).Select(p => p.ReplacedAtMs).ToArray();
        }
        catch (KeyshoalException)
        {
            return null;
        }
        if (dates.Length == 0)
        {
            return null;
        }
        string Fetch(int index) => app.Vault!.PasswordHistory(login.Id, null).ElementAtOrDefault(index)?.Password
            ?? throw new InvalidOperationException("That password is no longer in the history.");
        var rows = Ui.Stack(6,
            Ui.Text("Previous passwords", "BodyStrongTextBlockStyle").Id("PreviousPasswords"),
            Ui.Secondary("Keyshoal keeps the last 5 passwords this login replaced, newest first."));
        for (var i = 0; i < dates.Length; i++)
        {
            var index = i;
            var number = i + 1;
            var value = Ui.Text(Ui.Masked, "BodyTextBlockStyle", wrap: true).Id($"PreviousPassword{number}");
            value.FontFamily = Ui.Mono;
            var reveal = new ToggleButton { Content = new FontIcon { Glyph = "\uE7B3", FontSize = 14 }, Padding = new Thickness(8, 6, 8, 6) };
            reveal.Id($"RevealPrevious{number}").Named($"Reveal previous password {number}");
            reveal.Checked += (_, _) =>
            {
                app.Touch();
                try
                {
                    value.Text = Fetch(index);
                }
                catch (Exception error) when (error is KeyshoalException or InvalidOperationException)
                {
                    note.Text = error.Message;
                    reveal.IsChecked = false;
                }
            };
            reveal.Unchecked += (_, _) => value.Text = Ui.Masked;
            var copy = Ui.IconButton("\uE8C8", $"Copy previous password {number}", (_, _) =>
            {
                try
                {
                    app.CopySecret(Fetch(index));
                    note.Text = "Previous password copied · clears in 30 s";
                }
                catch (Exception error) when (error is KeyshoalException or InvalidOperationException)
                {
                    note.Text = error.Message;
                }
            }, $"CopyPrevious{number}");
            var row = new Grid { ColumnSpacing = 12 };
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            row.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            var text = Ui.Stack(2, Ui.Secondary(Labels.Replaced(dates[i])).Id($"PreviousReplaced{number}"), value);
            row.Children.Add(text);
            var actions = Ui.Row(4, reveal, copy);
            Grid.SetColumn(actions, 1);
            row.Children.Add(actions);
            rows.Children.Add(row);
        }
        return Ui.Card(rows);
    }

    private StackPanel ConflictView(LoginSummary login)
    {
        var message = Ui.Message("ConflictError");
        LoginVersion[] versions;
        try
        {
            versions = app.Vault!.Versions(login.Id);
        }
        catch (KeyshoalException error)
        {
            message.Show(error.Message);
            return Ui.Stack(12, Ui.Heading(login.Title), message);
        }
        var panel = Ui.Stack(10,
            Ui.Heading(login.Title).Id("DetailTitle"),
            new InfoBar
            {
                IsOpen = true,
                IsClosable = false,
                Severity = InfoBarSeverity.Warning,
                Title = $"This login has {Labels.Versions(versions.Length)}",
                Message = "It was changed on two devices before they synced. Keep the right version; the others are removed on every device. Chrome won't fill it until you choose.",
            }.Id("ConflictInfo"),
            message);
        for (var i = 0; i < versions.Length; i++)
        {
            var version = versions[i];
            var number = i + 1;
            var content = Ui.Stack(6, Ui.Text($"Version {number}", "BodyStrongTextBlockStyle"));
            if (version.Deleted)
            {
                content.Children.Add(Ui.Text("Deleted on another device."));
            }
            else
            {
                content.Children.Add(Ui.Text(version.Title).Id($"VersionTitle{number}"));
                content.Children.Add(Ui.Secondary(version.Origin));
                content.Children.Add(Ui.Secondary("Username: " + (version.Username.Length > 0 ? version.Username : "—")));
                var secret = Ui.Text(Ui.Masked);
                secret.FontFamily = Ui.Mono;
                var reveal = new ToggleButton { Content = "Reveal" }.Id($"RevealVersion{number}").Named($"Reveal password of version {number}");
                reveal.Checked += (_, _) =>
                {
                    app.Touch();
                    try
                    {
                        secret.Text = app.Vault!.Reveal(login.Id, version.Version);
                    }
                    catch (KeyshoalException error)
                    {
                        message.Show(error.Message);
                        reveal.IsChecked = false;
                    }
                };
                reveal.Unchecked += (_, _) => secret.Text = Ui.Masked;
                content.Children.Add(Ui.Row(8, secret, reveal));
            }
            var keep = Ui.Button(version.Deleted ? $"Keep version {number}: delete the login" : $"Keep version {number}", (_, _) =>
            {
                try
                {
                    app.Vault!.ResolveConflict(login.Id, version.Version, login.Stamp);
                    app.Changed();
                    Refresh();
                }
                catch (KeyshoalException error)
                {
                    message.Show(error.Message);
                    Refresh();
                }
            }, id: $"KeepVersion{number}");
            content.Children.Add(keep.Margin(0, 6, 0, 0));
            panel.Children.Add(Ui.Card(content));
        }
        return panel;
    }

    private void Edit(LoginSummary? login)
    {
        app.Touch();
        editing = true;
        var title = Ui.TextBox("Title", "EditTitle");
        var website = Ui.TextBox("Website", "EditWebsite", "https://example.com");
        var username = Ui.TextBox("Username", "EditUsername");
        var password = Ui.Password("Password", "EditPassword");
        var message = Ui.Message("EditError");
        // While the username is empty, one click puts the owner's email in.
        var email = "";
        try
        {
            email = app.Vault!.Identity().Email;
        }
        catch (KeyshoalException)
        {
            email = "";
        }
        if (login is not null)
        {
            title.Text = login.Title;
            website.Text = login.Origin;
            username.Text = login.Username;
            try
            {
                password.Password = app.Vault!.Reveal(login.Id, null);
            }
            catch (KeyshoalException error)
            {
                message.Show(error.Message);
            }
        }
        var generate = Ui.Button("Generate password", (_, _) =>
        {
            password.Password = KeyshoalFfiMethods.GeneratePassword(GeneratedLength);
            password.PasswordRevealMode = PasswordRevealMode.Peek;
        }, id: "GeneratePassword");
        var save = Ui.Button("Save login", (_, _) =>
        {
            app.Touch();
            if (title.Text.Trim().Length == 0)
            {
                message.Show("Give the login a title.");
                return;
            }
            try
            {
                var input = new LoginInput(title.Text.Trim(), website.Text.Trim(), username.Text.Trim(), password.Password);
                selectedId = app.Vault!.Save(input, login?.Id);
                password.Password = "";
                editing = false;
                search.Text = "";
                app.Changed();
                Refresh();
            }
            catch (KeyshoalException error)
            {
                message.Show(error.Message);
            }
        }, accent: true, id: "SaveLogin");
        var cancel = Ui.Button("Cancel", (_, _) =>
        {
            password.Password = "";
            editing = false;
            ShowDetail();
        }, id: "CancelEdit");
        var useEmail = Ui.Button("Use " + email, (_, _) => username.Text = email, id: "UseEmail");
        useEmail.VerticalAlignment = VerticalAlignment.Bottom;
        void ShowUseEmail() => useEmail.Visibility = email.Length > 0 && username.Text.Length == 0 ? Visibility.Visible : Visibility.Collapsed;
        username.TextChanged += (_, _) => ShowUseEmail();
        ShowUseEmail();
        var usernameRow = new Grid { ColumnSpacing = 8 };
        usernameRow.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        usernameRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        usernameRow.Children.Add(username);
        Grid.SetColumn(useEmail, 1);
        usernameRow.Children.Add(useEmail);
        var passwordRow = new Grid { ColumnSpacing = 8 };
        passwordRow.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        passwordRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        passwordRow.Children.Add(password);
        generate.VerticalAlignment = VerticalAlignment.Bottom;
        Grid.SetColumn(generate, 1);
        passwordRow.Children.Add(generate);
        detail.Content = Ui.Stack(8,
            Ui.Heading(login is null ? "New login" : "Edit login"),
            title, website, usernameRow,
            passwordRow,
            Ui.Secondary("Website is optional. Chrome fills this login only on the exact HTTPS site you save."),
            message,
            Ui.Row(8, save, cancel)).Margin(16, 12, 16, 16);
        title.Focus(FocusState.Programmatic);
    }

    private async void Delete(LoginSummary login)
    {
        app.Touch();
        var dialog = new ContentDialog
        {
            XamlRoot = root.XamlRoot,
            Title = $"Delete {login.Title}?",
            Content = "Keyshoal removes this login from this PC and from your other devices when they sync.",
            PrimaryButtonText = "Delete login",
            CloseButtonText = "Cancel",
            DefaultButton = ContentDialogButton.Close,
        };
        // A lock hides the dialog; a click that lands after the lock deletes nothing.
        var ticket = app.LockTicket();
        window.ActiveDialog = dialog;
        var answer = await dialog.ShowAsync();
        window.ActiveDialog = null;
        if (answer != ContentDialogResult.Primary || !app.StillOpen(ticket))
        {
            return;
        }
        try
        {
            app.Vault!.DeleteLogin(login.Id);
            selectedId = null;
            app.Changed();
            Refresh();
        }
        catch (KeyshoalException error)
        {
            var bar = Ui.Message("DeleteLoginError");
            bar.Show(error.Message);
            detail.Content = Ui.Stack(8, bar).Margin(16, 12, 16, 16);
        }
    }
}
