//! Dialogs: the login editor, confirmations, Devices, Chrome, Your identity,
//! Change passphrase, Rotate recovery key and About.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib::{self, clone};
use keyshoal_ffi::{Identity, KeyshoalError, LoginInput, LoginSummary, SyncStatus};

use crate::app::{APP_ID, App};
use crate::kit::KitMode;
use crate::qr::Matrix;
use crate::widgets::{self, set_error};

/// The generated length; the core allows 20–128.
const GENERATED_LENGTH: u32 = 28;

fn dialog(title: &str, width: i32) -> (adw::Dialog, adw::HeaderBar, gtk::Box) {
    let dialog = adw::Dialog::builder()
        .title(title)
        .content_width(width)
        .build();
    let header = adw::HeaderBar::new();
    let column = gtk::Box::new(gtk::Orientation::Vertical, 10);
    column.set_margin_top(8);
    column.set_margin_bottom(16);
    column.set_margin_start(12);
    column.set_margin_end(12);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.set_content(Some(
        &gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .child(&column)
            .build(),
    ));
    dialog.set_child(Some(&view));
    (dialog, header, column)
}

/// New login (`item` = None) or edit one.
pub fn edit_login(app: &Rc<App>, item: Option<LoginSummary>) {
    let (dialog, header, column) = dialog(
        if item.is_some() {
            "Edit login"
        } else {
            "New login"
        },
        460,
    );
    header.set_show_end_title_buttons(false);
    header.set_show_start_title_buttons(false);
    let cancel = gtk::Button::with_label("Cancel");
    let save = gtk::Button::with_label("Save");
    save.add_css_class("suggested-action");
    header.pack_start(&cancel);
    header.pack_end(&save);

    let list = widgets::boxed_list();
    let title = widgets::entry("Title");
    let website = widgets::entry("Website");
    website.set_input_purpose(gtk::InputPurpose::Url);
    let username = widgets::entry("Username");
    // While the username is empty, one click puts the owner's email in.
    let email = app.ks.identity().map(|me| me.email).unwrap_or_default();
    let use_email = gtk::Button::builder()
        .label(format!("Use {email}"))
        .valign(gtk::Align::Center)
        .visible(false)
        .build();
    use_email.add_css_class("flat");
    username.add_suffix(&use_email);
    let password = widgets::secret("Password");
    let generate = widgets::row_button("view-refresh-symbolic", "Generate password");
    password.add_suffix(&generate);
    for row in [
        title.upcast_ref::<gtk::Widget>(),
        website.upcast_ref(),
        username.upcast_ref(),
        password.upcast_ref(),
    ] {
        list.append(row);
    }
    column.append(&list);
    column.append(&widgets::note("Website is optional. Chrome fills this login only if you save an exact HTTPS site, such as https://example.com."));
    let error = widgets::error_label();
    column.append(&error);

    if let Some(item) = &item {
        title.set_text(&item.title);
        website.set_text(&item.origin);
        username.set_text(&item.username);
        match app.ks.reveal(item.id.clone(), None) {
            Ok(secret) => password.set_text(&secret),
            Err(e) => {
                // A damaged login can't be edited without losing its
                // password; it can still be deleted.
                set_error(&error, &format!("{e} You can delete this login."));
                save.set_sensitive(false);
            }
        }
    }

    if !email.is_empty() {
        let empty = username.text().is_empty();
        use_email.set_visible(empty);
        username.connect_changed(clone!(
            #[weak]
            use_email,
            move |row| use_email.set_visible(row.text().is_empty())
        ));
        use_email.connect_clicked(clone!(
            #[weak]
            username,
            move |_| username.set_text(&email)
        ));
    }

    // Widgets are captured weakly: the dialog owns these buttons, so strong
    // captures would keep a typed password alive after the dialog closed.
    generate.connect_clicked(clone!(
        #[weak]
        password,
        move |_| {
            if let Ok(secret) = keyshoal_ffi::generate_password(GENERATED_LENGTH) {
                password.set_text(&secret);
            }
        }
    ));
    cancel.connect_clicked(clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
        }
    ));
    // Closing, also by a lock, forgets what was typed.
    dialog.connect_closed(clone!(
        #[weak]
        password,
        move |_| password.set_text("")
    ));
    let weak = app.weak();
    let id = item.map(|i| i.id);
    let submit = Rc::new(clone!(
        #[weak]
        dialog,
        #[weak]
        title,
        #[weak]
        website,
        #[weak]
        username,
        #[weak]
        password,
        #[weak]
        error,
        move || {
            let d = dialog;
            let Some(app) = weak.upgrade() else { return };
            let mut origin = website.text().trim().to_owned();
            if !origin.is_empty() && !origin.contains("://") {
                origin = format!("https://{origin}");
            }
            let login = LoginInput {
                title: title.text().trim().to_owned(),
                origin,
                username: username.text().to_string(),
                password: password.text().to_string(),
            };
            if login.title.is_empty() {
                set_error(&error, "Give the login a title.");
                return;
            }
            match app.ks.save(login, id.clone()) {
                Ok(saved) => {
                    password.set_text("");
                    d.close();
                    crate::vault::select(&app, saved);
                    app.toast("Login saved.");
                }
                Err(e) => set_error(&error, &e.to_string()),
            }
        }
    ));
    let s = submit.clone();
    save.connect_clicked(move |_| s());
    dialog.present(Some(&app.window));
}

pub fn delete_login(app: &Rc<App>, item: LoginSummary) {
    let alert = adw::AlertDialog::new(
        Some(&format!("Delete “{}”?", item.title)),
        Some("The login is removed from this computer and from your other devices when they sync."),
    );
    alert.add_response("cancel", "Cancel");
    alert.add_response("delete", "Delete login");
    alert.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    alert.set_default_response(Some("cancel"));
    alert.set_close_response("cancel");
    let weak = app.weak();
    let generation = app.generation();
    alert.connect_response(Some("delete"), move |_, _| {
        let Some(app) = weak.upgrade() else { return };
        // A lock since the question was asked cancels it.
        if app.generation() != generation {
            return;
        }
        match app.ks.delete_login(item.id.clone()) {
            Ok(()) => {
                app.refresh();
                app.toast("Login deleted.");
            }
            Err(e) => app.toast(&e.to_string()),
        }
    });
    alert.present(Some(&app.window));
}

/// The live parts of the Devices dialog, updated every second.
pub struct DevicesView {
    status: adw::ActionRow,
    neighbors: adw::ActionRow,
    last: adw::ActionRow,
    pause: gtk::Button,
    sync_now: gtk::Button,
}

impl DevicesView {
    pub fn update(&self, app: &App, status: &SyncStatus) {
        let paused = app.paused.get();
        self.status
            .set_subtitle(&crate::status::detail(status, paused));
        self.status
            .set_title(&crate::status::headline(status, paused, 0));
        self.neighbors.set_subtitle(&match status.lan_neighbors {
            _ if paused || !status.lan_running => "Not looking while sync is paused".to_owned(),
            0 => "None found yet".to_owned(),
            1 => "1 device found".to_owned(),
            n => format!("{n} devices found"),
        });
        self.last.set_subtitle(
            &status
                .last_sync_ms
                .map(|ms| format!("{} at {}", widgets::date(ms), widgets::time(ms)))
                .unwrap_or_else(|| "Not yet".to_owned()),
        );
        self.pause
            .set_label(if paused { "Resume sync" } else { "Pause sync" });
        self.sync_now.set_sensitive(!paused);
    }
}

pub fn devices(app: &Rc<App>) {
    let (dialog, _, column) = dialog("Devices", 480);

    let group = adw::PreferencesGroup::builder().title("Sync").build();
    let status = adw::ActionRow::builder()
        .title("Status")
        .use_markup(false)
        .build();
    status.set_subtitle_lines(3);
    let neighbors = adw::ActionRow::builder()
        .title("Nearby devices")
        .use_markup(false)
        .build();
    let last = adw::ActionRow::builder()
        .title("Last synced")
        .use_markup(false)
        .build();
    for row in [&status, &neighbors, &last] {
        row.add_css_class("property");
        group.add(row);
    }
    column.append(&group);
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    buttons.set_halign(gtk::Align::Center);
    let pause = widgets::pill("Pause sync", false);
    let sync_now = widgets::pill("Sync now", false);
    buttons.append(&pause);
    buttons.append(&sync_now);
    column.append(&buttons);

    let setup = adw::PreferencesGroup::builder()
        .title("Add a device")
        .description("On the new device, choose Join with a setup code, then enter this code and the vault’s passphrase. Keep the code private: it holds your vault key, sealed by your passphrase. It never contains your recovery key.")
        .build();
    column.append(&setup);
    let setup_buttons = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    setup_buttons.set_halign(gtk::Align::Center);
    let show_qr = widgets::pill("Show setup QR", false);
    let copy = widgets::pill("Copy setup code", false);
    setup_buttons.append(&show_qr);
    setup_buttons.append(&copy);
    column.append(&setup_buttons);
    let matrix: Rc<RefCell<Option<Matrix>>> = Rc::default();
    let qr = gtk::DrawingArea::builder()
        .content_width(240)
        .content_height(240)
        .halign(gtk::Align::Center)
        .visible(false)
        .build();
    qr.set_accessible_role(gtk::AccessibleRole::Img);
    qr.update_property(&[gtk::accessible::Property::Label("Setup QR code")]);
    let m = matrix.clone();
    qr.set_draw_func(move |_, cr, w, h| {
        if let Some(matrix) = m.borrow().as_ref() {
            let size = w.min(h) as f64;
            matrix.draw(cr, (w as f64 - size) / 2.0, (h as f64 - size) / 2.0, size);
        }
    });
    column.append(&qr);

    if let Ok(news) = app.ks.passphrase_status() {
        let group = adw::PreferencesGroup::builder().title("Passphrase").build();
        let row = adw::ActionRow::builder()
            .title("Last changed")
            .subtitle(widgets::date(news.changed_at_ms))
            .build();
        row.add_css_class("property");
        group.add(&row);
        if news.invalid_changes > 0 {
            let row = adw::ActionRow::builder()
                .title("Ignored passphrase changes")
                .subtitle(invalid_notice(news.invalid_changes))
                .build();
            row.set_subtitle_lines(3);
            row.add_css_class("property");
            group.add(&row);
        }
        column.append(&group);
    }

    let weak = app.weak();
    pause.connect_clicked(move |_| {
        if let Some(app) = weak.upgrade() {
            let paused = !app.paused.get();
            app.set_paused(paused);
        }
    });
    let weak = app.weak();
    sync_now.connect_clicked(move |_| {
        if let Some(app) = weak.upgrade() {
            app.ks.lan_sync_now();
            app.toast("Syncing with nearby devices…");
        }
    });
    let weak = app.weak();
    let (m, area) = (matrix.clone(), qr.downgrade());
    show_qr.connect_clicked(move |button| {
        let (Some(app), Some(area)) = (weak.upgrade(), area.upgrade()) else {
            return;
        };
        if area.is_visible() {
            area.set_visible(false);
            m.replace(None);
            button.set_label("Show setup QR");
            return;
        }
        match app.ks.setup_code() {
            Ok(code) => {
                m.replace(Matrix::new(&code));
                area.set_visible(true);
                area.queue_draw();
                button.set_label("Hide setup QR");
            }
            Err(e) => app.toast(&e.to_string()),
        }
    });
    let weak = app.weak();
    copy.connect_clicked(move |_| {
        let Some(app) = weak.upgrade() else { return };
        match app.ks.setup_code() {
            Ok(code) => {
                app.clipboard.copy(&code);
                app.toast("Setup code copied · clears in 30 s");
            }
            Err(e) => app.toast(&e.to_string()),
        }
    });
    let weak = app.weak();
    dialog.connect_closed(move |_| {
        matrix.replace(None);
        if let Some(app) = weak.upgrade() {
            app.devices.replace(None);
        }
    });

    let view = DevicesView {
        status,
        neighbors,
        last,
        pause,
        sync_now,
    };
    if let Some(status) = app.sync_status() {
        view.update(app, &status);
    }
    app.devices.replace(Some(view));
    dialog.present(Some(&app.window));
}

/// The Chrome dialog's live parts, refreshed each tick while it is open.
pub struct ChromeView {
    helper: adw::ActionRow,
    helper_icon: gtk::Image,
    /// The browsers the package registered Keyshoal with.
    browsers: Vec<&'static str>,
    extension: adw::ActionRow,
    icon: gtk::Image,
    /// The steps and the hint after them, hidden once Chrome connected.
    steps: gtk::Box,
    /// The last request shown, so a tick changes nothing when nothing new
    /// came in.
    shown: std::cell::Cell<Option<Option<u64>>>,
}

impl ChromeView {
    pub fn update(&self, app: &App) {
        let last = app.chrome.activity.last_ms();
        if self.shown.get() == Some(last) {
            return;
        }
        self.shown.set(Some(last));
        let (text, connected) = match (&app.chrome.bridge_error, last) {
            (Some(error), _) => (format!("The Chrome bridge is off: {error}"), false),
            (None, Some(ms)) => (
                format!("Connected · last request at {}", widgets::time(ms)),
                true,
            ),
            (None, None) => (
                "Chrome hasn’t connected since Keyshoal started".to_owned(),
                false,
            ),
        };
        self.extension.set_subtitle(&text);
        status_icon(&self.icon, connected, app.chrome.bridge_error.is_some());
        if !self.browsers.is_empty() {
            self.helper
                .set_subtitle(&format!("Installed for {}", self.browsers.join(" and ")));
            status_icon(&self.helper_icon, true, false);
        } else if connected {
            // A build that did not come from the package, registered by hand.
            self.helper.set_subtitle(
                "Not from the package: Chrome reached Keyshoal through your own registration.",
            );
            status_icon(&self.helper_icon, true, false);
        } else {
            self.helper
                .set_subtitle("Not installed. Reinstall the keyshoal package to connect Chrome.");
            status_icon(&self.helper_icon, false, true);
        }
        // Once Chrome has reached Keyshoal, the steps are done.
        self.steps.set_visible(!connected);
    }
}

fn status_icon(icon: &gtk::Image, ok: bool, failed: bool) {
    for class in ["success", "warning", "error"] {
        icon.remove_css_class(class);
    }
    let (name, class) = if ok {
        ("object-select-symbolic", "success")
    } else if failed {
        ("dialog-error-symbolic", "error")
    } else {
        ("content-loading-symbolic", "warning")
    };
    icon.set_icon_name(Some(name));
    icon.add_css_class(class);
}

/// A row with a status icon in front.
fn status_row(title: &str) -> (adw::ActionRow, gtk::Image) {
    let row = adw::ActionRow::builder()
        .title(title)
        .use_markup(false)
        .build();
    row.set_subtitle_lines(3);
    let icon = gtk::Image::new();
    row.add_prefix(&icon);
    (row, icon)
}

/// Copies text that is not secret, such as a folder path.
fn copy_plain(app: &App, text: &str, done: &str) {
    gtk::prelude::WidgetExt::display(&app.window)
        .clipboard()
        .set_text(text);
    app.toast(done);
}

/// Chrome…: whether the package registered Keyshoal's helper, whether
/// Chrome has connected, and the one step left to the user (`chrome.rs`).
pub fn chrome(app: &Rc<App>) {
    let (dialog, _, column) = dialog("Chrome", 480);

    let status = widgets::boxed_list();
    let (helper, helper_icon) = status_row("Keyshoal helper");
    let browsers = crate::chrome::registered_browsers(std::path::Path::new("/"));
    let (extension, icon) = status_row("Extension");
    status.append(&helper);
    status.append(&extension);
    column.append(&status);

    let steps = adw::PreferencesGroup::builder()
        .title("Add the extension")
        .description("Once per Chrome profile. Skip this if Keyshoal already fills logins there.")
        .build();
    let open = adw::ActionRow::builder()
        .title("1. In Chrome, open chrome://extensions and turn on Developer mode")
        .use_markup(false)
        .build();
    open.set_title_lines(3);
    let copy_address = widgets::row_button("edit-copy-symbolic", "Copy address");
    open.add_suffix(&copy_address);
    let load = adw::ActionRow::builder()
        .title("2. Choose Load unpacked and select this folder")
        .subtitle(crate::chrome::EXTENSION_DIR)
        .use_markup(false)
        .subtitle_selectable(true)
        .build();
    load.set_title_lines(3);
    let copy_path = widgets::row_button("edit-copy-symbolic", "Copy folder path");
    load.add_suffix(&copy_path);
    steps.add(&open);
    steps.add(&load);
    let setup = gtk::Box::new(gtk::Orientation::Vertical, 18);
    setup.append(&steps);
    setup.append(&widgets::note(
        "Then open the Keyshoal button in Chrome’s toolbar, or press Alt+Shift+K, on a sign-in page.",
    ));
    column.append(&setup);

    let weak = app.weak();
    copy_address.connect_clicked(move |_| {
        if let Some(app) = weak.upgrade() {
            copy_plain(&app, "chrome://extensions", "Address copied");
        }
    });
    let weak = app.weak();
    copy_path.connect_clicked(move |_| {
        if let Some(app) = weak.upgrade() {
            copy_plain(&app, crate::chrome::EXTENSION_DIR, "Folder path copied");
        }
    });
    let weak = app.weak();
    dialog.connect_closed(move |_| {
        if let Some(app) = weak.upgrade() {
            app.chrome_view.replace(None);
        }
    });

    let view = ChromeView {
        helper,
        helper_icon,
        browsers,
        extension,
        icon,
        steps: setup,
        shown: std::cell::Cell::new(None),
    };
    view.update(app);
    app.chrome_view.replace(Some(view));
    dialog.present(Some(&app.window));
}

/// The owner's name and email: a vault setting that syncs.
pub fn identity(app: &Rc<App>) {
    let (dialog, header, column) = dialog("Your identity", 460);
    header.set_show_end_title_buttons(false);
    header.set_show_start_title_buttons(false);
    let cancel = gtk::Button::with_label("Cancel");
    let save = gtk::Button::with_label("Save");
    save.add_css_class("suggested-action");
    header.pack_start(&cancel);
    header.pack_end(&save);
    column.append(&widgets::note(
        "Keyshoal fills these into a form when you ask it to in Chrome, and suggests your email as the username for new logins. They’re encrypted in your vault and sync to your other devices.",
    ));
    let list = widgets::boxed_list();
    let given = widgets::entry("First name");
    let family = widgets::entry("Last name");
    let email = widgets::entry("Email");
    email.set_input_purpose(gtk::InputPurpose::Email);
    for row in [&given, &family, &email] {
        list.append(row);
    }
    column.append(&list);
    let error = widgets::error_label();
    column.append(&error);
    match app.ks.identity() {
        Ok(me) => {
            given.set_text(&me.given_name);
            family.set_text(&me.family_name);
            email.set_text(&me.email);
        }
        Err(e) => {
            set_error(&error, &e.to_string());
            save.set_sensitive(false);
        }
    }
    cancel.connect_clicked(clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
        }
    ));
    let weak = app.weak();
    save.connect_clicked(clone!(
        #[weak]
        dialog,
        #[weak]
        given,
        #[weak]
        family,
        #[weak]
        email,
        #[weak]
        error,
        move |_| {
            let Some(app) = weak.upgrade() else { return };
            let me = Identity {
                given_name: given.text().to_string(),
                family_name: family.text().to_string(),
                email: email.text().to_string(),
            };
            match app.ks.set_identity(me) {
                Ok(()) => {
                    dialog.close();
                    app.toast("Identity saved.");
                }
                Err(e) => set_error(&error, &e.to_string()),
            }
        }
    ));
    dialog.present(Some(&app.window));
}

/// For PassphraseStatus.invalid_changes above zero.
pub fn invalid_notice(count: u32) -> String {
    let what = if count == 1 {
        "1 passphrase change"
    } else {
        "Some passphrase changes"
    };
    format!(
        "{what} from sync could not be read and {} ignored. Your passphrase works as before; changing it replaces them.",
        if count == 1 { "was" } else { "were" }
    )
}

pub fn change_passphrase(app: &Rc<App>) {
    let (dialog, _, column) = dialog("Change passphrase", 440);
    column.append(&widgets::note(
        "Your other devices get the new passphrase when they sync. Your Emergency Kit keeps working.",
    ));
    let list = widgets::boxed_list();
    let current = widgets::secret("Current passphrase");
    let new = widgets::secret("New passphrase");
    let confirm = widgets::secret("Confirm new passphrase");
    list.append(&current);
    list.append(&new);
    list.append(&confirm);
    column.append(&list);
    let error = widgets::error_label();
    column.append(&error);
    let button = widgets::pill("Change passphrase", true);
    column.append(&button);
    dialog.connect_closed(clone!(
        #[weak]
        current,
        #[weak]
        new,
        #[weak]
        confirm,
        move |_| {
            for field in [&current, &new, &confirm] {
                field.set_text("");
            }
        }
    ));
    let weak = app.weak();
    let submit = Rc::new(clone!(
        #[weak]
        dialog,
        #[weak]
        current,
        #[weak]
        new,
        #[weak]
        confirm,
        #[weak]
        error,
        move || {
            let d = dialog;
            let Some(app) = weak.upgrade() else { return };
            let (old, fresh) = (current.text().to_string(), new.text().to_string());
            if fresh != confirm.text().as_str() {
                set_error(&error, "The new passphrases don’t match.");
                return;
            }
            set_error(&error, "");
            let (d, error, fields) = (
                d.clone(),
                error.clone(),
                [current.clone(), new.clone(), confirm.clone()],
            );
            let busy = [d.clone().upcast::<gtk::Widget>()];
            app.background(
                &busy,
                move |ks| ks.change_passphrase(old, fresh),
                move |app, result| match result {
                    Ok(()) => {
                        for field in &fields {
                            field.set_text("");
                        }
                        d.close();
                        app.toast("Passphrase changed. Your other devices get it when they sync.");
                    }
                    // A lock during the KDF cancels the call; nothing to report.
                    Err(KeyshoalError::Locked) => {}
                    Err(e) => set_error(&error, &e.to_string()),
                },
            );
        }
    ));
    let s = submit.clone();
    button.connect_clicked(move |_| s());
    dialog.present(Some(&app.window));
}

pub fn rotate_key(app: &Rc<App>) {
    let alert = adw::AlertDialog::new(
        Some("Rotate recovery key?"),
        Some(
            "Do this if your Emergency Kit is lost, or someone else may have seen it. Keyshoal makes a new vault with a new recovery key and moves your logins into it. Your old kit stops working, and every other device must delete its vault and join again with a new setup code.",
        ),
    );
    let pass = gtk::PasswordEntry::builder()
        .show_peek_icon(true)
        .placeholder_text("Passphrase")
        .build();
    pass.update_property(&[gtk::accessible::Property::Label("Passphrase")]);
    alert.set_extra_child(Some(&pass));
    alert.add_response("cancel", "Cancel");
    alert.add_response("rotate", "Rotate recovery key");
    alert.set_response_appearance("rotate", adw::ResponseAppearance::Destructive);
    alert.set_default_response(Some("cancel"));
    alert.set_close_response("cancel");
    alert.set_response_enabled("rotate", false);
    pass.connect_changed(clone!(
        #[weak]
        alert,
        move |entry| alert.set_response_enabled("rotate", !entry.text().is_empty())
    ));
    let weak = app.weak();
    // The response handlers find the entry through the alert, so no closure
    // holds it (the alert owns it).
    let generation = app.generation();
    alert.connect_response(Some("rotate"), move |alert, _| {
        let Some(app) = weak.upgrade() else { return };
        if app.generation() != generation {
            return;
        }
        let Some(pass) = alert.extra_child().and_downcast::<gtk::PasswordEntry>() else {
            return;
        };
        let secret = pass.text().to_string();
        pass.set_text("");
        app.toast("Making a new vault…");
        // Marked as soon as the core committed the new vault, before the kit shows.
        let dir = app.data_dir.clone();
        app.background(
            &[],
            move |ks| {
                let rotated = ks.rotate_recovery_key(secret);
                if let Ok(rotation) = &rotated {
                    let mode = KitMode::Rotate {
                        moved: rotation.moved,
                    };
                    crate::kit::mark_unconfirmed(&dir, mode);
                }
                rotated
            },
            |app, result| match result {
                Ok(rotation) => {
                    app.stop_sync();
                    crate::kit::start(
                        app,
                        KitMode::Rotate {
                            moved: rotation.moved,
                        },
                        rotation.kit,
                    );
                }
                // A lock during the KDF cancels the call; nothing to report.
                Err(KeyshoalError::Locked) => {}
                Err(e) => app.toast(&e.to_string()),
            },
        );
    });
    // Any response, also the close a lock forces, forgets the passphrase.
    alert.connect_response(None, |alert, _| {
        if let Some(pass) = alert.extra_child().and_downcast::<gtk::PasswordEntry>() {
            pass.set_text("");
        }
    });
    alert.present(Some(&app.window));
}

pub fn delete_vault(app: &Rc<App>) {
    let alert = adw::AlertDialog::new(
        Some("Delete vault from this computer?"),
        Some(
            "This removes the vault and its key file from this computer. Your other devices keep their copies, and you can join again from one of them. If this is your only device, your logins are gone for good.",
        ),
    );
    let confirm = gtk::Entry::builder()
        .placeholder_text("Type delete to confirm")
        .build();
    confirm.update_property(&[gtk::accessible::Property::Label("Type delete to confirm")]);
    alert.set_extra_child(Some(&confirm));
    alert.add_response("cancel", "Cancel");
    alert.add_response("delete", "Delete vault");
    alert.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    alert.set_default_response(Some("cancel"));
    alert.set_close_response("cancel");
    alert.set_response_enabled("delete", false);
    confirm.connect_changed(clone!(
        #[weak]
        alert,
        move |entry| {
            alert.set_response_enabled("delete", entry.text().trim() == "delete");
        }
    ));
    let weak = app.weak();
    let generation = app.generation();
    alert.connect_response(Some("delete"), move |_, _| {
        let Some(app) = weak.upgrade() else { return };
        if app.generation() != generation {
            return;
        }
        match app.ks.delete_vault() {
            Ok(()) => app.deleted(),
            Err(e) => app.toast(&e.to_string()),
        }
    });
    alert.present(Some(&app.window));
}

pub fn about(app: &Rc<App>) {
    let about = adw::AboutDialog::builder()
        .application_name("Keyshoal")
        .application_icon(APP_ID)
        .version(env!("CARGO_PKG_VERSION"))
        .developer_name("Keyshoal")
        .license_type(gtk::License::MitX11)
        .comments("A local-first password manager. Logins stay in an encrypted vault on your devices and sync over your own network.")
        .website("https://github.com/frk2/keyshoal")
        .build();
    about.present(Some(&app.window));
}
