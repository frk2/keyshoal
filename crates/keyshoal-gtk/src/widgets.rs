//! Small builders shared by the pages and dialogs.

use adw::prelude::*;
use gtk::glib;

/// Keep native row widgets and let their contents grow at larger text sizes.
pub fn install_density_styles(display: &gtk::gdk::Display) {
    let css = gtk::CssProvider::new();
    css.load_from_string(
        ".keyshoal-login-list > row > box.header { min-height: 40px; }
         .keyshoal-login-list > row > box.header > box.title { margin-top: 3px; margin-bottom: 3px; }
         statuspage.compact.keyshoal-form > scrolledwindow > viewport > box {
             margin: 12px; border-spacing: 12px;
         }
         statuspage.compact.keyshoal-form .icon { -gtk-icon-size: 64px; }
         statuspage.compact.keyshoal-form .icon:not(:last-child) { margin-bottom: 6px; }",
    );
    gtk::style_context_add_provider_for_display(
        display,
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

/// A flat icon button with an accessible name and a tooltip.
pub fn icon_button(icon: &str, label: &str) -> gtk::Button {
    let button = gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(label)
        .valign(gtk::Align::Center)
        .build();
    button.update_property(&[gtk::accessible::Property::Label(label)]);
    button
}

/// A flat icon button for a row suffix.
pub fn row_button(icon: &str, label: &str) -> gtk::Button {
    let button = icon_button(icon, label);
    button.add_css_class("flat");
    button
}

/// A pill button for the main action of a page.
pub fn pill(label: &str, suggested: bool) -> gtk::Button {
    let button = gtk::Button::builder()
        .label(label)
        .halign(gtk::Align::Center)
        .build();
    button.add_css_class("pill");
    if suggested {
        button.add_css_class("suggested-action");
    }
    button
}

/// A flat link-like button for secondary actions under a form.
pub fn link(label: &str, destructive: bool) -> gtk::Button {
    let button = gtk::Button::builder()
        .label(label)
        .halign(gtk::Align::Center)
        .build();
    button.add_css_class("flat");
    if destructive {
        button.add_css_class("error");
    }
    button
}

/// An error line that hides itself while empty.
pub fn error_label() -> gtk::Label {
    let label = gtk::Label::builder()
        .wrap(true)
        .justify(gtk::Justification::Center)
        .visible(false)
        .build();
    label.add_css_class("error");
    // Tests find error lines by this description.
    label.update_property(&[gtk::accessible::Property::Description("Error")]);
    label
}

pub fn set_error(label: &gtk::Label, message: &str) {
    label.set_text(message);
    label.set_visible(!message.is_empty());
    if !message.is_empty() {
        label.announce(message, gtk::AccessibleAnnouncementPriority::High);
    }
}

pub fn note(text: &str) -> gtk::Label {
    let label = gtk::Label::builder()
        .label(text)
        .wrap(true)
        .xalign(0.0)
        .build();
    label.add_css_class("dim-label");
    label
}

/// A page with a header bar and a centred, width-limited column.
pub struct FormPage {
    pub root: adw::ToolbarView,
    pub column: gtk::Box,
    pub back: Option<gtk::Button>,
}

pub fn form_page(title: &str, description: &str, back: bool) -> FormPage {
    let header = adw::HeaderBar::new();
    let back = back.then(|| {
        let button = icon_button("go-previous-symbolic", "Back");
        header.pack_start(&button);
        button
    });
    let column = gtk::Box::new(gtk::Orientation::Vertical, 10);
    let status = adw::StatusPage::builder()
        .icon_name(crate::APP_ID)
        .title(title)
        .description(description)
        .child(
            &adw::Clamp::builder()
                .maximum_size(440)
                .child(&column)
                .build(),
        )
        .build();
    status.add_css_class("compact");
    status.add_css_class("keyshoal-form");
    let root = adw::ToolbarView::new();
    root.add_top_bar(&header);
    root.set_content(Some(&status));
    FormPage { root, column, back }
}

pub fn boxed_list() -> gtk::ListBox {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    list.add_css_class("boxed-list");
    list
}

pub fn entry(title: &str) -> adw::EntryRow {
    adw::EntryRow::builder().title(title).build()
}

pub fn secret(title: &str) -> adw::PasswordEntryRow {
    adw::PasswordEntryRow::builder().title(title).build()
}

/// Formats a Unix time in milliseconds as a local date, such as 28 November 2026.
pub fn date(ms: u64) -> String {
    glib::DateTime::from_unix_local((ms / 1000) as i64)
        .and_then(|d| d.format("%-d %B %Y"))
        .map(|s| s.to_string())
        .unwrap_or_default()
}

/// Formats a Unix time in milliseconds as a local time of day.
pub fn time(ms: u64) -> String {
    glib::DateTime::from_unix_local((ms / 1000) as i64)
        .and_then(|d| d.format("%H:%M:%S"))
        .map(|s| s.to_string())
        .unwrap_or_default()
}
