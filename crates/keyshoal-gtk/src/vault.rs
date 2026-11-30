//! The unlocked vault: logins on the left, the chosen login on the right,
//! folding to one column when the window is narrow.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::gio;
use keyshoal_ffi::{LoginSummary, SyncStatus};

use crate::app::App;
use crate::widgets;

pub struct VaultView {
    pub root: adw::NavigationSplitView,
    title: adw::WindowTitle,
    add: gtk::Button,
    search: gtk::SearchEntry,
    list: gtk::ListBox,
    empty: adw::StatusPage,
    empty_add: gtk::Button,
    sidebar_stack: gtk::Stack,
    content_page: adw::NavigationPage,
    edit: gtk::Button,
    delete: gtk::Button,
    content: adw::Bin,
    rows: RefCell<Vec<LoginSummary>>,
    selected: RefCell<Option<String>>,
    /// The login on the right now, so a refresh with no change to it keeps
    /// the page as it is (a revealed password stays revealed).
    shown: RefCell<Option<LoginSummary>>,
    /// Rows that showed a password, masked again on reset.
    revealed: RefCell<Vec<gtk::glib::WeakRef<adw::ActionRow>>>,
    conflicts: RefCell<usize>,
}

fn menu() -> gio::Menu {
    let menu = gio::Menu::new();
    let sync = gio::Menu::new();
    sync.append(Some("Devices"), Some("win.devices"));
    sync.append(Some("Pause sync"), Some("win.pause-sync"));
    menu.append_section(None, &sync);
    let chrome = gio::Menu::new();
    chrome.append(Some("Chrome…"), Some("win.chrome"));
    chrome.append(Some("Let Chrome save logins"), Some("win.chrome-writes"));
    menu.append_section(None, &chrome);
    let me = gio::Menu::new();
    me.append(Some("Your identity…"), Some("win.identity"));
    menu.append_section(None, &me);
    let keys = gio::Menu::new();
    keys.append(Some("Show Emergency Kit"), Some("win.show-kit"));
    keys.append(Some("Change passphrase…"), Some("win.change-passphrase"));
    keys.append(Some("Rotate recovery key…"), Some("win.rotate-key"));
    menu.append_section(None, &keys);
    let rest = gio::Menu::new();
    rest.append(Some("Lock"), Some("win.lock"));
    rest.append(Some("Vault locking…"), Some("win.lock-settings"));
    rest.append(Some("About Keyshoal"), Some("win.about"));
    menu.append_section(None, &rest);
    menu
}

impl VaultView {
    pub fn build(window: &adw::ApplicationWindow) -> VaultView {
        // Sidebar: + Logins (sync status) ⋮
        let header = adw::HeaderBar::new();
        let add = widgets::icon_button("list-add-symbolic", "Add login");
        header.pack_start(&add);
        let title = adw::WindowTitle::new("Logins", "");
        header.set_title_widget(Some(&title));
        let menu_button = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .menu_model(&menu())
            .primary(true)
            .tooltip_text("Main menu")
            .build();
        menu_button.update_property(&[gtk::accessible::Property::Label("Main menu")]);
        header.pack_end(&menu_button);
        let search = gtk::SearchEntry::builder()
            .placeholder_text("Search logins")
            .margin_start(12)
            .margin_end(12)
            .margin_bottom(2)
            .build();
        search.update_property(&[gtk::accessible::Property::Label("Search logins")]);
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Single)
            .build();
        list.add_css_class("navigation-sidebar");
        list.add_css_class("keyshoal-login-list");
        list.update_property(&[gtk::accessible::Property::Label("Logins")]);
        let empty_add = widgets::pill("Add login", true);
        let empty = adw::StatusPage::builder()
            .icon_name("dialog-password-symbolic")
            .title("No logins yet")
            .description("Add a login, or sync with another device of this vault.")
            .child(&empty_add)
            .build();
        empty.add_css_class("compact");
        // A stack rather than a list placeholder, which AT-SPI doesn't expose.
        let sidebar_stack = gtk::Stack::builder().vexpand(true).build();
        sidebar_stack.add_named(
            &gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .child(&list)
                .build(),
            Some("list"),
        );
        sidebar_stack.add_named(&empty, Some("empty"));
        let sidebar_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        sidebar_box.append(&search);
        sidebar_box.append(&sidebar_stack);
        let sidebar_view = adw::ToolbarView::new();
        sidebar_view.add_top_bar(&header);
        sidebar_view.set_content(Some(&sidebar_box));
        let sidebar = adw::NavigationPage::builder()
            .title("Logins")
            .tag("logins")
            .child(&sidebar_view)
            .build();

        // Content: the chosen login.
        let content_header = adw::HeaderBar::new();
        let delete = widgets::icon_button("user-trash-symbolic", "Delete");
        let edit = gtk::Button::with_label("Edit");
        content_header.pack_end(&edit);
        content_header.pack_end(&delete);
        let content = adw::Bin::new();
        let content_view = adw::ToolbarView::new();
        content_view.add_top_bar(&content_header);
        content_view.set_content(Some(&content));
        let content_page = adw::NavigationPage::builder()
            .title("Login")
            .tag("login")
            .child(&content_view)
            .build();

        let root = adw::NavigationSplitView::builder()
            .sidebar(&sidebar)
            .content(&content_page)
            .min_sidebar_width(260.0)
            .max_sidebar_width(300.0)
            .build();
        let breakpoint = adw::Breakpoint::new(
            adw::BreakpointCondition::parse("max-width: 640sp").expect("breakpoint"),
        );
        breakpoint.add_setter(&root, "collapsed", Some(&true.to_value()));
        window.add_breakpoint(breakpoint);

        VaultView {
            root,
            title,
            add,
            search,
            list,
            empty,
            empty_add,
            sidebar_stack,
            content_page,
            edit,
            delete,
            content,
            rows: RefCell::default(),
            selected: RefCell::default(),
            shown: RefCell::default(),
            revealed: RefCell::default(),
            conflicts: RefCell::new(0),
        }
    }

    /// Back to an empty view: on lock, delete and open.
    pub fn reset(&self) {
        for row in self.revealed.take() {
            if let Some(row) = row.upgrade() {
                row.set_subtitle("••••••••••••");
            }
        }
        self.search.set_text("");
        self.rows.replace(Vec::new());
        self.selected.replace(None);
        self.list.remove_all();
        self.title.set_subtitle("");
        self.show_nothing();
    }

    pub fn focus_search(&self) {
        self.root.set_show_content(false);
        self.search.grab_focus();
    }

    pub fn show_status(&self, status: &SyncStatus, paused: bool) {
        self.title.set_subtitle(&crate::status::headline(
            status,
            paused,
            *self.conflicts.borrow(),
        ));
    }

    fn show_nothing(&self) {
        self.shown.replace(None);
        let page = adw::StatusPage::builder()
            .icon_name("dialog-password-symbolic")
            .title("No login selected")
            .build();
        self.content.set_child(Some(&page));
        self.content_page.set_title("Login");
        self.edit.set_visible(false);
        self.delete.set_visible(false);
    }

    pub fn selected(&self) -> Option<LoginSummary> {
        let id = self.selected.borrow().clone()?;
        self.rows.borrow().iter().find(|r| r.id == id).cloned()
    }
}

fn row(item: &LoginSummary) -> adw::ActionRow {
    let subtitle = if item.username.is_empty() {
        item.origin.clone()
    } else {
        item.username.clone()
    };
    let row = adw::ActionRow::builder()
        .title(&item.title)
        .subtitle(&subtitle)
        .title_lines(1)
        .subtitle_lines(1)
        .use_markup(false)
        .activatable(true)
        .build();
    if item.conflict {
        let badge = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        badge.append(&gtk::Image::from_icon_name("dialog-warning-symbolic"));
        badge.append(&gtk::Label::new(Some("Conflict")));
        badge.add_css_class("warning");
        row.add_suffix(&badge);
        row.update_property(&[gtk::accessible::Property::Description(
            "Conflict: more than one version",
        )]);
    }
    row
}

/// Reloads the list from the vault, keeping the selection.
pub fn refresh(app: &Rc<App>) {
    let view = &app.vault;
    let query = view.search.text().to_string();
    let all = match app.ks.list() {
        Ok(all) => all,
        Err(_) => return,
    };
    view.conflicts
        .replace(all.iter().filter(|i| i.conflict).count());
    let items = if query.trim().is_empty() {
        all
    } else {
        app.ks.search(query.trim().to_owned()).unwrap_or_default()
    };
    view.empty.set_title(if query.trim().is_empty() {
        "No logins yet"
    } else {
        "No matching logins"
    });
    view.empty_add.set_visible(query.trim().is_empty());
    view.sidebar_stack
        .set_visible_child_name(if items.is_empty() { "empty" } else { "list" });
    view.rows.replace(items.clone());
    view.list.remove_all();
    let selected = view.selected.borrow().clone();
    let mut keep = None;
    for item in &items {
        let r = row(item);
        view.list.append(&r);
        if selected.as_deref() == Some(item.id.as_str()) {
            keep = Some(r);
        }
    }
    match keep {
        Some(r) => {
            view.list.select_row(Some(&r));
            show_login(app);
        }
        None => {
            // Keep showing a login hidden only by the search.
            let still = selected.as_ref().is_some_and(|id| {
                app.ks
                    .list()
                    .unwrap_or_default()
                    .iter()
                    .any(|i| &i.id == id)
            });
            if !still {
                view.selected.replace(None);
                view.show_nothing();
                view.root.set_show_content(false);
            }
        }
    }
    if let Some(status) = app.sync_status() {
        view.show_status(&status, app.paused.get());
    }
}

fn selected_summary(app: &Rc<App>) -> Option<LoginSummary> {
    let id = app.vault.selected.borrow().clone()?;
    app.ks.list().ok()?.into_iter().find(|i| i.id == id)
}

/// Shows the selected login, or its versions when it is in conflict.
fn show_login(app: &Rc<App>) {
    let view = &app.vault;
    let Some(item) = selected_summary(app) else {
        view.show_nothing();
        return;
    };
    if view.shown.borrow().as_ref() == Some(&item) {
        return;
    }
    view.shown.replace(Some(item.clone()));
    view.content_page.set_title(&item.title);
    if item.conflict {
        view.edit.set_visible(false);
        view.delete.set_visible(false);
        view.content.set_child(Some(&conflict_view(app, &item)));
        return;
    }
    view.edit.set_visible(true);
    view.delete.set_visible(true);

    let column = gtk::Box::new(gtk::Orientation::Vertical, 10);
    column.set_margin_top(12);
    column.set_margin_bottom(12);
    column.set_margin_start(12);
    column.set_margin_end(12);
    let heading = gtk::Label::builder()
        .label(&item.title)
        .xalign(0.0)
        .wrap(true)
        .build();
    heading.add_css_class("title-1");
    heading.set_accessible_role(gtk::AccessibleRole::Heading);
    let origin = gtk::Label::builder()
        .label(&item.origin)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .selectable(true)
        .build();
    origin.add_css_class("dim-label");
    column.append(&heading);
    column.append(&origin);

    let group = adw::PreferencesGroup::new();
    let username = adw::ActionRow::builder()
        .title("Username")
        .subtitle(if item.username.is_empty() {
            "—"
        } else {
            &item.username
        })
        .subtitle_selectable(true)
        .use_markup(false)
        .build();
    username.add_css_class("property");
    let copy_user = widgets::row_button("edit-copy-symbolic", "Copy username");
    username.add_suffix(&copy_user);
    let password = adw::ActionRow::builder()
        .title("Password")
        .subtitle("••••••••••••")
        .use_markup(false)
        .build();
    password.add_css_class("property");
    let reveal = gtk::ToggleButton::builder()
        .icon_name("view-reveal-symbolic")
        .tooltip_text("Reveal password")
        .valign(gtk::Align::Center)
        .build();
    reveal.add_css_class("flat");
    reveal.update_property(&[gtk::accessible::Property::Label("Reveal password")]);
    let copy_pass = widgets::row_button("edit-copy-symbolic", "Copy password");
    password.add_suffix(&reveal);
    password.add_suffix(&copy_pass);
    let website = adw::ActionRow::builder()
        .title("Website")
        .subtitle(if item.origin.is_empty() {
            "—"
        } else {
            &item.origin
        })
        .subtitle_selectable(true)
        .use_markup(false)
        .build();
    website.add_css_class("property");
    group.add(&username);
    group.add(&password);
    group.add(&website);
    column.append(&group);
    if let Some(history) = history_group(app, &item.id) {
        column.append(&history);
    }

    let id = item.id.clone();
    let weak = app.weak();
    // Weak: the row owns this button, so a strong capture would keep a
    // revealed password alive after the page is gone.
    let row = password.downgrade();
    reveal.connect_toggled(move |button| {
        let (Some(app), Some(row)) = (weak.upgrade(), row.upgrade()) else {
            return;
        };
        if button.is_active() {
            match app.ks.reveal(id.clone(), None) {
                Ok(secret) => {
                    row.set_subtitle(&secret);
                    app.vault.revealed.borrow_mut().push(row.downgrade());
                    button.set_icon_name("view-conceal-symbolic");
                    button.set_tooltip_text(Some("Hide password"));
                    button.update_property(&[gtk::accessible::Property::Label("Hide password")]);
                }
                Err(error) => app.toast(&error.to_string()),
            }
        } else {
            row.set_subtitle("••••••••••••");
            button.set_icon_name("view-reveal-symbolic");
            button.set_tooltip_text(Some("Reveal password"));
            button.update_property(&[gtk::accessible::Property::Label("Reveal password")]);
        }
    });
    let id = item.id.clone();
    let weak = app.weak();
    copy_pass.connect_clicked(move |_| {
        let Some(app) = weak.upgrade() else { return };
        match app.ks.reveal(id.clone(), None) {
            Ok(secret) => {
                app.clipboard.copy(&secret);
                app.toast("Password copied · clears in 30 s");
            }
            Err(error) => app.toast(&error.to_string()),
        }
    });
    let name = item.username.clone();
    let weak = app.weak();
    copy_user.connect_clicked(move |_| {
        if let Some(app) = weak.upgrade() {
            app.clipboard.copy(&name);
            app.toast("Username copied · clears in 30 s");
        }
    });

    view.content.set_child(Some(
        &gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(
                &adw::Clamp::builder()
                    .maximum_size(600)
                    .child(&column)
                    .build(),
            )
            .build(),
    ));
}

/// The passwords this login replaced, masked, each with Reveal and Copy.
/// Each button opens the history again, so no password is kept meanwhile.
fn history_group(app: &Rc<App>, id: &str) -> Option<adw::PreferencesGroup> {
    let dates: Vec<u64> = app
        .ks
        .password_history(id.to_owned(), None)
        .ok()?
        .into_iter()
        .map(|past| past.replaced_at_ms)
        .collect();
    if dates.is_empty() {
        return None;
    }
    let group = adw::PreferencesGroup::builder()
        .title("Previous passwords")
        .description("Keyshoal keeps the last 5 passwords this login replaced, newest first.")
        .build();
    for (index, at) in dates.into_iter().enumerate() {
        let title = if at == 0 {
            "Replaced earlier".to_owned()
        } else {
            format!("Replaced {} at {}", widgets::date(at), widgets::time(at))
        };
        let row = adw::ActionRow::builder()
            .title(title)
            .subtitle("••••••••••••")
            .use_markup(false)
            .build();
        row.add_css_class("property");
        let number = index + 1;
        let reveal = gtk::ToggleButton::builder()
            .icon_name("view-reveal-symbolic")
            .tooltip_text("Reveal previous password")
            .valign(gtk::Align::Center)
            .build();
        reveal.add_css_class("flat");
        reveal.update_property(&[gtk::accessible::Property::Label(&format!(
            "Reveal previous password {number}"
        ))]);
        let copy = widgets::row_button(
            "edit-copy-symbolic",
            &format!("Copy previous password {number}"),
        );
        row.add_suffix(&reveal);
        row.add_suffix(&copy);
        group.add(&row);
        let fetch = {
            let id = id.to_owned();
            move |app: &App| {
                app.ks
                    .password_history(id.clone(), None)
                    .map_err(|e| e.to_string())
                    .and_then(|list| {
                        list.into_iter()
                            .nth(index)
                            .map(|past| past.password)
                            .ok_or_else(|| "That password is no longer in the history.".to_owned())
                    })
            }
        };
        let (weak, weak_row, get) = (app.weak(), row.downgrade(), fetch.clone());
        reveal.connect_toggled(move |button| {
            let (Some(app), Some(row)) = (weak.upgrade(), weak_row.upgrade()) else {
                return;
            };
            if button.is_active() {
                match get(&app) {
                    Ok(secret) => {
                        row.set_subtitle(&secret);
                        app.vault.revealed.borrow_mut().push(row.downgrade());
                        button.set_icon_name("view-conceal-symbolic");
                    }
                    Err(message) => app.toast(&message),
                }
            } else {
                row.set_subtitle("••••••••••••");
                button.set_icon_name("view-reveal-symbolic");
            }
        });
        let weak = app.weak();
        copy.connect_clicked(move |_| {
            let Some(app) = weak.upgrade() else { return };
            match fetch(&app) {
                Ok(secret) => {
                    app.clipboard.copy(&secret);
                    app.toast("Previous password copied · clears in 30 s");
                }
                Err(message) => app.toast(&message),
            }
        });
    }
    Some(group)
}

fn conflict_view(app: &Rc<App>, item: &LoginSummary) -> gtk::Widget {
    let column = gtk::Box::new(gtk::Orientation::Vertical, 10);
    column.set_margin_top(12);
    column.set_margin_bottom(12);
    column.set_margin_start(12);
    column.set_margin_end(12);
    let heading = gtk::Label::builder()
        .label("Choose a version")
        .xalign(0.0)
        .build();
    heading.add_css_class("title-1");
    heading.set_accessible_role(gtk::AccessibleRole::Heading);
    column.append(&heading);
    column.append(&widgets::note(
        "This login changed on two devices before they synced. Keep one version; your other devices get your choice when they sync. Until then Chrome won’t fill it.",
    ));
    let versions = app.ks.versions(item.id.clone()).unwrap_or_default();
    for (i, version) in versions.iter().enumerate() {
        let number = i + 1;
        let group = adw::PreferencesGroup::builder()
            .title(format!("Version {number}"))
            .build();
        let keep = gtk::Button::with_label("Keep this version");
        keep.add_css_class("suggested-action");
        keep.set_valign(gtk::Align::Center);
        let what = if version.deleted {
            "deleted"
        } else {
            version.title.as_str()
        };
        keep.update_property(&[gtk::accessible::Property::Description(&format!(
            "Version {number}: {what}"
        ))]);
        group.set_header_suffix(Some(&keep));
        if version.deleted {
            group.add(
                &adw::ActionRow::builder()
                    .title("Deleted")
                    .subtitle("This version removes the login.")
                    .build(),
            );
        } else {
            for (title, value) in [
                ("Title", &version.title),
                ("Website", &version.origin),
                ("Username", &version.username),
            ] {
                let row = adw::ActionRow::builder()
                    .title(title)
                    .subtitle(if value.is_empty() { "—" } else { value })
                    .subtitle_selectable(true)
                    .use_markup(false)
                    .build();
                row.add_css_class("property");
                group.add(&row);
            }
            let password = adw::ActionRow::builder()
                .title("Password")
                .subtitle("••••••••••••")
                .use_markup(false)
                .build();
            password.add_css_class("property");
            let reveal = gtk::ToggleButton::builder()
                .icon_name("view-reveal-symbolic")
                .valign(gtk::Align::Center)
                .build();
            reveal.add_css_class("flat");
            let label = format!("Reveal password of version {number}");
            reveal.set_tooltip_text(Some(&label));
            reveal.update_property(&[gtk::accessible::Property::Label(&label)]);
            password.add_suffix(&reveal);
            let (weak, id, v, row) = (
                app.weak(),
                item.id.clone(),
                version.version.clone(),
                password.downgrade(),
            );
            reveal.connect_toggled(move |button| {
                let (Some(app), Some(row)) = (weak.upgrade(), row.upgrade()) else {
                    return;
                };
                if button.is_active() {
                    match app.ks.reveal(id.clone(), Some(v.clone())) {
                        Ok(secret) => {
                            row.set_subtitle(&secret);
                            app.vault.revealed.borrow_mut().push(row.downgrade());
                        }
                        Err(error) => app.toast(&error.to_string()),
                    }
                } else {
                    row.set_subtitle("••••••••••••");
                }
            });
            group.add(&password);
        }
        let (weak, id, v, stamp) = (
            app.weak(),
            item.id.clone(),
            version.version.clone(),
            item.stamp.clone(),
        );
        keep.connect_clicked(move |_| {
            let Some(app) = weak.upgrade() else { return };
            match app
                .ks
                .resolve_conflict(id.clone(), v.clone(), stamp.clone())
            {
                Ok(()) => {
                    app.toast("Conflict resolved.");
                    app.refresh();
                }
                Err(error) => {
                    app.toast(&error.to_string());
                    app.refresh();
                }
            }
        });
        column.append(&group);
    }
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(
            &adw::Clamp::builder()
                .maximum_size(600)
                .child(&column)
                .build(),
        )
        .build()
        .upcast()
}

pub fn connect(app: &Rc<App>) {
    let view = &app.vault;
    for button in [&view.add, &view.empty_add] {
        let weak = app.weak();
        button.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                crate::dialogs::edit_login(&app, None);
            }
        });
    }
    let weak = app.weak();
    view.edit.connect_clicked(move |_| {
        if let Some(app) = weak.upgrade()
            && let Some(item) = app.vault.selected()
        {
            crate::dialogs::edit_login(&app, Some(item));
        }
    });
    let weak = app.weak();
    view.delete.connect_clicked(move |_| {
        if let Some(app) = weak.upgrade()
            && let Some(item) = app.vault.selected()
        {
            crate::dialogs::delete_login(&app, item);
        }
    });
    let weak = app.weak();
    view.search.connect_search_changed(move |_| {
        if let Some(app) = weak.upgrade() {
            refresh(&app);
        }
    });
    let weak = app.weak();
    view.list.connect_row_selected(move |_, row| {
        let Some(app) = weak.upgrade() else { return };
        let Some(row) = row else { return };
        let id = app
            .vault
            .rows
            .borrow()
            .get(row.index() as usize)
            .map(|i| i.id.clone());
        if id.is_some() && id != *app.vault.selected.borrow() {
            app.vault.selected.replace(id);
            show_login(&app);
        }
    });
    let weak = app.weak();
    view.list.connect_row_activated(move |_, _| {
        if let Some(app) = weak.upgrade() {
            app.vault.root.set_show_content(true);
        }
    });
}

/// After saving: select and show that login.
pub fn select(app: &Rc<App>, id: String) {
    app.vault.selected.replace(Some(id));
    refresh(app);
    app.vault.root.set_show_content(true);
}
