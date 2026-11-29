//! The Emergency Kit: shown after creating a vault or rotating its recovery
//! key, and again on request. It prints through GtkPrintOperation, whose
//! dialog also offers Print to File for a PDF. After creation, a save check
//! asks for two groups of the key before Finish works.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{glib, pango};
use keyshoal_ffi::EmergencyKit;

use crate::app::App;
use crate::qr::Matrix;
use crate::widgets::{self, set_error};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KitMode {
    /// A new vault: the save check follows.
    Create,
    /// A rotated recovery key: the save check follows.
    Rotate { moved: u32 },
    /// Shown again from the menu.
    Show,
}

pub struct KitPages {
    pub kit_root: adw::ToolbarView,
    heading: gtk::Label,
    meta: gtk::Label,
    groups: gtk::Grid,
    qr: gtk::DrawingArea,
    matrix: Rc<RefCell<Option<Matrix>>>,
    print: gtk::Button,
    next: gtk::Button,
    close: gtk::Button,
    pub check_root: adw::ToolbarView,
    prompt: gtk::Label,
    first: adw::EntryRow,
    second: adw::EntryRow,
    finish: gtk::Button,
    again: gtk::Button,
    check_error: gtk::Label,
    positions: RefCell<Vec<u32>>,
}

/// Groups per printed and shown line.
const PER_LINE: usize = 5;

impl KitPages {
    pub fn build() -> KitPages {
        let header = adw::HeaderBar::new();
        let close = widgets::icon_button("window-close-symbolic", "Close Emergency Kit");
        header.pack_start(&close);
        let column = gtk::Box::new(gtk::Orientation::Vertical, 18);
        column.set_margin_top(24);
        column.set_margin_bottom(24);
        column.set_margin_start(12);
        column.set_margin_end(12);
        let heading = gtk::Label::new(Some("Your Emergency Kit"));
        heading.add_css_class("title-1");
        heading.set_accessible_role(gtk::AccessibleRole::Heading);
        let meta = gtk::Label::new(None);
        meta.add_css_class("dim-label");
        column.append(&heading);
        column.append(&meta);

        let card = gtk::Box::new(gtk::Orientation::Horizontal, 24);
        card.add_css_class("card");
        card.set_halign(gtk::Align::Center);
        let left = gtk::Box::new(gtk::Orientation::Vertical, 10);
        left.set_margin_top(18);
        left.set_margin_bottom(18);
        left.set_margin_start(18);
        let label = gtk::Label::new(Some("Recovery key"));
        label.add_css_class("heading");
        label.set_xalign(0.0);
        left.append(&label);
        let groups = gtk::Grid::builder()
            .row_spacing(6)
            .column_spacing(14)
            .build();
        groups.update_property(&[gtk::accessible::Property::Label("Recovery key")]);
        left.append(&groups);
        card.append(&left);
        let matrix: Rc<RefCell<Option<Matrix>>> = Rc::default();
        let qr = gtk::DrawingArea::builder()
            .content_width(168)
            .content_height(168)
            .valign(gtk::Align::Center)
            .margin_end(18)
            .build();
        qr.update_property(&[gtk::accessible::Property::Label("Recovery key QR code")]);
        qr.set_accessible_role(gtk::AccessibleRole::Img);
        let m = matrix.clone();
        qr.set_draw_func(move |_, cr, w, h| {
            if let Some(matrix) = m.borrow().as_ref() {
                let size = w.min(h) as f64;
                matrix.draw(cr, (w as f64 - size) / 2.0, (h as f64 - size) / 2.0, size);
            }
        });
        card.append(&qr);
        column.append(&card);
        column.append(&widgets::note(
            "Print this, or save it as a PDF and keep the file offline (not in email or cloud storage). Keyshoal can’t recover your vault without it. Keep it apart from your devices. With it, Forgot passphrase? sets a new passphrase for this vault. The QR holds only the recovery key.",
        ));
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        buttons.set_halign(gtk::Align::Center);
        let print = widgets::pill("Print or save PDF…", false);
        let next = widgets::pill("Continue", true);
        buttons.append(&print);
        buttons.append(&next);
        column.append(&buttons);
        let kit_root = adw::ToolbarView::new();
        kit_root.add_top_bar(&header);
        kit_root.set_content(Some(
            &gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .child(
                    &adw::Clamp::builder()
                        .maximum_size(640)
                        .child(&column)
                        .build(),
                )
                .build(),
        ));

        let page = widgets::form_page("Check your Emergency Kit", "", false);
        let prompt = gtk::Label::new(None);
        prompt.set_wrap(true);
        page.column.append(&prompt);
        let list = widgets::boxed_list();
        let first = widgets::entry("Group");
        let second = widgets::entry("Group");
        list.append(&first);
        list.append(&second);
        page.column.append(&list);
        let check_error = widgets::error_label();
        page.column.append(&check_error);
        let finish = widgets::pill("Finish", true);
        finish.set_sensitive(false);
        let again = widgets::link("Show kit again", false);
        page.column.append(&finish);
        page.column.append(&again);

        KitPages {
            kit_root,
            heading,
            meta,
            groups,
            qr,
            matrix,
            print,
            next,
            close,
            check_root: page.root,
            prompt,
            first,
            second,
            finish,
            again,
            check_error,
            positions: RefCell::default(),
        }
    }

    fn fill(&self, mode: KitMode, kit: &EmergencyKit) {
        self.heading.set_text(match mode {
            KitMode::Rotate { .. } => "Your new Emergency Kit",
            _ => "Your Emergency Kit",
        });
        let mut meta = kit.vault_name.clone();
        if kit.created_at_ms > 0 {
            meta.push_str(" · created ");
            meta.push_str(&widgets::date(kit.created_at_ms));
        }
        self.meta.set_text(&meta);
        while let Some(child) = self.groups.first_child() {
            self.groups.remove(&child);
        }
        for (i, group) in kit.groups.iter().enumerate() {
            let cell = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let number = gtk::Label::new(Some(&(i + 1).to_string()));
            number.add_css_class("caption");
            number.add_css_class("dim-label");
            number.set_xalign(0.0);
            let text = gtk::Label::new(Some(group));
            text.add_css_class("title-3");
            text.add_css_class("monospace");
            // Not selectable: a copy would skip the private clipboard path.
            text.update_property(&[gtk::accessible::Property::Label(&format!(
                "Group {}",
                i + 1
            ))]);
            cell.append(&number);
            cell.append(&text);
            self.groups
                .attach(&cell, (i % PER_LINE) as i32, (i / PER_LINE) as i32, 1, 1);
        }
        self.matrix.replace(Matrix::new(&kit.qr_payload));
        self.qr.queue_draw();
        self.next.set_label(if mode == KitMode::Show {
            "Done"
        } else {
            "Continue"
        });
        // A new kit must pass the save check; only a reshown kit can close.
        self.close.set_visible(mode == KitMode::Show);
    }

    /// Forgets the key shown on screen.
    pub fn clear(&self) {
        while let Some(child) = self.groups.first_child() {
            self.groups.remove(&child);
        }
        self.matrix.replace(None);
        self.first.set_text("");
        self.second.set_text("");
        self.positions.replace(Vec::new());
    }
}

/// A new kit (after Create or Rotate) is "unconfirmed" until its save check
/// passes. A marker file in the vault folder records that, so a lock, a quit
/// or a crash before then shows the kit and the check again at the next
/// unlock. It holds no secret: only which flow it was.
const MARKER: &str = "keyshoal-gtk.kit-unconfirmed";

fn marker_text(mode: KitMode) -> Option<String> {
    match mode {
        KitMode::Create => Some("create".to_owned()),
        KitMode::Rotate { moved } => Some(format!("rotate {moved}")),
        KitMode::Show => None,
    }
}

fn parse_marker(text: &str) -> Option<KitMode> {
    let text = text.trim();
    if text == "create" {
        return Some(KitMode::Create);
    }
    let moved = text.strip_prefix("rotate")?.trim();
    Some(KitMode::Rotate {
        moved: moved.parse().unwrap_or(0),
    })
}

/// Records an unconfirmed kit in `data_dir`. Call it once the core has
/// committed the new vault (on the worker thread, before any lock can drop
/// the result on the UI side).
pub fn mark_unconfirmed(data_dir: &std::path::Path, mode: KitMode) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let Some(text) = marker_text(mode) else {
        return;
    };
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(data_dir.join(MARKER))
        .and_then(|mut file| file.write_all(text.as_bytes()));
    if let Err(error) = written {
        eprintln!("keyshoal: could not record the unconfirmed kit: {error}");
    }
}

pub fn clear_unconfirmed(app: &App) {
    let _ = std::fs::remove_file(app.data_dir.join(MARKER));
}

pub fn has_unconfirmed(app: &App) -> bool {
    unconfirmed(app).is_some()
}

fn unconfirmed(app: &App) -> Option<KitMode> {
    let path = app.data_dir.join(MARKER);
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > 64 {
        return None;
    }
    parse_marker(&std::fs::read_to_string(path).ok()?)
}

/// After an unlock: shows a kit whose save check never passed. True if it did.
pub fn resume_unconfirmed(app: &Rc<App>) -> bool {
    let Some(mode) = unconfirmed(app) else {
        return false;
    };
    match app.ks.emergency_kit() {
        Ok(kit) => {
            start(app, mode, kit);
            app.toast("Your Emergency Kit isn’t saved yet. Print it or save it, then check it.");
            true
        }
        Err(_) => false,
    }
}

/// Shows a kit. Create and Rotate continue to the save check.
pub fn start(app: &Rc<App>, mode: KitMode, kit: EmergencyKit) {
    app.kit_pages.fill(mode, &kit);
    app.kit.replace(Some((mode, kit)));
    app.show("kit");
}

fn begin_check(app: &Rc<App>) {
    let pages = &app.kit_pages;
    let positions = match app.ks.kit_check_positions() {
        Ok(p) if p.len() == 2 => p,
        _ => {
            app.toast("Keyshoal could not start the check.");
            return;
        }
    };
    let (a, b) = (positions[0] + 1, positions[1] + 1);
    pages.prompt.set_text(&format!(
        "Type groups {a} and {b} from your kit to show that you saved it."
    ));
    pages.first.set_title(&format!("Group {a}"));
    pages.second.set_title(&format!("Group {b}"));
    pages.first.set_text("");
    pages.second.set_text("");
    pages.finish.set_sensitive(false);
    set_error(&pages.check_error, "");
    pages.positions.replace(positions);
    app.show("check");
    pages.first.grab_focus();
}

fn checked(app: &Rc<App>) -> bool {
    let pages = &app.kit_pages;
    let typed = [
        pages.first.text().to_string(),
        pages.second.text().to_string(),
    ];
    if typed.iter().any(|t| t.trim().len() < 4) {
        return false;
    }
    app.ks
        .check_kit_groups(pages.positions.borrow().clone(), typed.to_vec())
        .unwrap_or(false)
}

fn finish(app: &Rc<App>) {
    if !checked(app) {
        set_error(
            &app.kit_pages.check_error,
            "Those groups don’t match your kit. Check them, or show the kit again.",
        );
        return;
    }
    let mode = app.kit.replace(None).map(|(mode, _)| mode);
    app.kit_pages.clear();
    if mode != Some(KitMode::Show) {
        clear_unconfirmed(app);
    }
    match mode {
        Some(KitMode::Create) => {
            app.opened();
            app.toast("Your vault is ready.");
        }
        Some(KitMode::Rotate { moved }) => {
            app.opened();
            app.toast(&format!(
                "New recovery key in use. Moved {moved} {} into the new vault. Other devices must delete their vault and join again.",
                if moved == 1 { "login" } else { "logins" }
            ));
        }
        _ => app.show("vault"),
    }
}

pub fn connect(app: &Rc<App>) {
    let pages = &app.kit_pages;
    let weak = app.weak();
    pages.next.connect_clicked(move |_| {
        let Some(app) = weak.upgrade() else { return };
        let mode = app.kit.borrow().as_ref().map(|(mode, _)| *mode);
        match mode {
            Some(KitMode::Show) | None => {
                app.kit.replace(None);
                app.kit_pages.clear();
                app.show("vault");
            }
            Some(_) => begin_check(&app),
        }
    });
    let weak = app.weak();
    pages.close.connect_clicked(move |_| {
        if let Some(app) = weak.upgrade() {
            app.kit.replace(None);
            app.kit_pages.clear();
            app.show("vault");
        }
    });
    let weak = app.weak();
    pages.again.connect_clicked(move |_| {
        if let Some(app) = weak.upgrade() {
            app.show("kit");
        }
    });
    let weak = app.weak();
    pages.print.connect_clicked(move |_| {
        if let Some(app) = weak.upgrade() {
            print(&app);
        }
    });
    for entry in [&pages.first, &pages.second] {
        let weak = app.weak();
        entry.connect_changed(move |_| {
            if let Some(app) = weak.upgrade() {
                let ok = checked(&app);
                app.kit_pages.finish.set_sensitive(ok);
                if ok {
                    set_error(&app.kit_pages.check_error, "");
                }
            }
        });
        let weak = app.weak();
        entry.connect_entry_activated(move |_| {
            if let Some(app) = weak.upgrade() {
                finish(&app);
            }
        });
    }
    let weak = app.weak();
    pages.finish.connect_clicked(move |_| {
        if let Some(app) = weak.upgrade() {
            finish(&app);
        }
    });
}

/// Prints the kit shown now, through the print dialog (which also offers
/// Print to File for a PDF). The page is drawn from `app.kit` when the
/// print runs, so the operation holds no copy of the key, and a lock
/// cancels it and closes the dialog.
pub fn print(app: &Rc<App>) {
    if app.kit.borrow().is_none() || app.print.borrow().is_some() {
        return;
    }
    let operation = gtk::PrintOperation::new();
    operation.set_job_name("Keyshoal Emergency Kit");
    operation.set_n_pages(1);
    operation.set_embed_page_setup(true);
    operation.set_allow_async(true);
    let weak = app.weak();
    operation.connect_draw_page(move |operation, context, _| {
        let kit = weak
            .upgrade()
            .and_then(|app| app.kit.borrow().as_ref().map(|(_, kit)| kit.clone()));
        match kit {
            Some(kit) => draw_kit(context, &kit),
            None => operation.cancel(),
        }
    });
    let weak = app.weak();
    operation.connect_done(move |operation, result| {
        let Some(app) = weak.upgrade() else { return };
        app.print.replace(None);
        match result {
            gtk::PrintOperationResult::Error => {
                let message = operation
                    .error()
                    .map(|e| e.to_string())
                    .unwrap_or_else(|| "Printing failed.".into());
                app.toast(&message);
            }
            gtk::PrintOperationResult::Apply => app.toast(
                "Emergency Kit printed. If you saved a PDF, keep it offline: not in email or cloud storage.",
            ),
            _ => {}
        }
    });
    app.print.replace(Some(operation.clone()));
    if let Err(error) = operation.run(gtk::PrintOperationAction::PrintDialog, Some(&app.window)) {
        app.print.replace(None);
        app.toast(&error.to_string());
    }
}

fn layout(context: &gtk::PrintContext, markup: &str, font: &str, width: f64) -> pango::Layout {
    let layout = context.create_pango_layout();
    layout.set_font_description(Some(&pango::FontDescription::from_string(font)));
    layout.set_width((width * pango::SCALE as f64) as i32);
    layout.set_wrap(pango::WrapMode::WordChar);
    layout.set_markup(markup);
    layout
}

fn show(cr: &gtk::cairo::Context, layout: &pango::Layout, x: f64, y: f64) -> f64 {
    cr.move_to(x, y);
    pangocairo::functions::show_layout(cr, layout);
    let (_, logical) = layout.pixel_extents();
    y + logical.height() as f64
}

/// Draws one page of the kit in points.
fn draw_kit(context: &gtk::PrintContext, kit: &EmergencyKit) {
    let cr = context.cairo_context();
    let width = context.width();
    let margin = 36.0;
    let text_width = width - 2.0 * margin;
    cr.set_source_rgb(0.08, 0.12, 0.2);
    let mut y = margin;
    let escape = |s: &str| glib::markup_escape_text(s).to_string();
    y = show(
        &cr,
        &layout(
            context,
            "<b>Keyshoal Emergency Kit</b>",
            "Sans 22",
            text_width,
        ),
        margin,
        y,
    );
    let mut meta = escape(&kit.vault_name);
    if kit.created_at_ms > 0 {
        meta.push_str(&format!(
            " · created {}",
            escape(&widgets::date(kit.created_at_ms))
        ));
    }
    y = show(
        &cr,
        &layout(context, &meta, "Sans 12", text_width),
        margin,
        y + 4.0,
    ) + 24.0;

    let qr_size = 150.0;
    y = show(
        &cr,
        &layout(context, "<b>Recovery key</b>", "Sans 13", text_width),
        margin,
        y,
    ) + 8.0;
    let top = y;
    let cell = (text_width - qr_size - 24.0) / PER_LINE as f64;
    for (i, group) in kit.groups.iter().enumerate() {
        let x = margin + (i % PER_LINE) as f64 * cell;
        let row_y = top + (i / PER_LINE) as f64 * 46.0;
        cr.set_source_rgb(0.4, 0.45, 0.55);
        show(
            &cr,
            &layout(context, &(i + 1).to_string(), "Sans 8", cell),
            x,
            row_y,
        );
        cr.set_source_rgb(0.0, 0.0, 0.0);
        show(
            &cr,
            &layout(context, &escape(group), "Monospace Bold 17", cell),
            x,
            row_y + 11.0,
        );
    }
    if let Some(matrix) = Matrix::new(&kit.qr_payload) {
        matrix.draw(&cr, margin + text_width - qr_size, top - 8.0, qr_size);
    }
    y = (top + kit.groups.len().div_ceil(PER_LINE) as f64 * 46.0).max(top + qr_size) + 24.0;

    cr.set_source_rgb(0.08, 0.12, 0.2);
    y = show(
        &cr,
        &layout(
            context,
            "<b>Passphrase</b> (write it here, or keep it only in your head)",
            "Sans 11",
            text_width,
        ),
        margin,
        y,
    ) + 28.0;
    cr.set_line_width(0.8);
    cr.move_to(margin, y);
    cr.line_to(margin + text_width, y);
    let _ = cr.stroke();
    y += 28.0;
    let body = "Keep this kit offline and apart from your devices. If you saved it as a PDF, keep that file offline too (not in email or cloud storage), or delete it once printed. If you forget your passphrase, open Keyshoal, choose <b>Forgot passphrase?</b>, type this recovery key (or scan the QR on a phone) and set a new passphrase. Your vault and your other devices stay as they are.\n\nAnyone with this kit and one of your devices can open your vault, so store it like a passport. If you lose it, or someone else may have seen it, unlock Keyshoal and choose <b>Rotate recovery key</b> to make a new kit.";
    show(
        &cr,
        &layout(context, body, "Sans 10.5", text_width),
        margin,
        y,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unconfirmed_markers() {
        for mode in [
            KitMode::Create,
            KitMode::Rotate { moved: 0 },
            KitMode::Rotate { moved: 7 },
        ] {
            assert_eq!(parse_marker(&marker_text(mode).unwrap()), Some(mode));
        }
        assert_eq!(marker_text(KitMode::Show), None);
        assert_eq!(parse_marker("rotate"), Some(KitMode::Rotate { moved: 0 }));
        assert_eq!(parse_marker("something else"), None);
        assert_eq!(parse_marker(""), None);
    }
}
