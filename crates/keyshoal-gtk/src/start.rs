//! Starting the app: the vault folder, the Chrome bridge and the window.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use adw::prelude::*;
use gtk::{gio, glib};
use keyshoal_ffi::Keyshoal;

use crate::APP_ID;

/// Opens the vault directory, or says why not.
fn open_vault() -> Result<(Arc<Keyshoal>, std::path::PathBuf), String> {
    let dir = crate::paths::data_dir().map_err(|e| e.to_string())?;
    crate::paths::prepare_private_dir(&dir).map_err(|e| e.to_string())?;
    crate::paths::check_files(&dir).map_err(|e| e.to_string())?;
    let path = dir.clone();
    let dir = dir
        .to_str()
        .ok_or("The data directory path is not valid UTF-8.")?
        .to_owned();
    Keyshoal::new(dir)
        .map(|ks| (ks, path))
        .map_err(|e| e.to_string())
}

fn start_bridge(ks: &Arc<Keyshoal>) -> Option<crate::bridge::Bridge> {
    let runtime = std::env::var("XDG_RUNTIME_DIR").ok();
    let socket = match crate::paths::bridge_socket(runtime.as_deref()) {
        Ok(socket) => socket,
        Err(error) => {
            eprintln!("keyshoal: Chrome bridge off: {error}");
            return None;
        }
    };
    let ks = ks.clone();
    match crate::bridge::Bridge::start(
        &socket,
        Arc::new(move |request: &str| ks.fill_answer(request.to_owned())),
    ) {
        Ok(bridge) => Some(bridge),
        Err(error) => {
            eprintln!("keyshoal: Chrome bridge off: {error}");
            None
        }
    }
}

fn error_window(application: &adw::Application, message: &str) {
    let status = adw::StatusPage::builder()
        .icon_name("dialog-error-symbolic")
        .title("Keyshoal can’t open its vault folder")
        .description(glib::markup_escape_text(message).as_str())
        .build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&status));
    adw::ApplicationWindow::builder()
        .application(application)
        .title("Keyshoal")
        .default_width(560)
        .default_height(420)
        .content(&view)
        .build()
        .present();
}

/// The running app and its Chrome bridge, once the window opened.
type Running = Rc<RefCell<Option<(Rc<crate::app::App>, Option<crate::bridge::Bridge>)>>>;

pub fn main() -> glib::ExitCode {
    glib::set_application_name("Keyshoal");
    glib::set_prgname(Some("keyshoal"));
    // Several replicas side by side (tests, or a second vault folder) must
    // not hand their launch to the first one.
    let flags = if std::env::var_os("KEYSHOAL_DATA_DIR").is_some() {
        gio::ApplicationFlags::NON_UNIQUE
    } else {
        gio::ApplicationFlags::empty()
    };
    let application = adw::Application::builder()
        .application_id(APP_ID)
        .flags(flags)
        .build();
    let state: Running = Rc::default();

    application.connect_startup(|_| {
        // A debug build finds its icon next to the sources; a release build
        // uses the installed one only.
        #[cfg(debug_assertions)]
        {
            let icons = concat!(env!("CARGO_MANIFEST_DIR"), "/data/icons");
            if std::path::Path::new(icons).is_dir()
                && let Some(display) = gtk::gdk::Display::default()
            {
                gtk::IconTheme::for_display(&display).add_search_path(icons);
            }
        }
        gtk::Window::set_default_icon_name(APP_ID);
    });

    let s = state.clone();
    application.connect_activate(move |application| {
        if let Some((app, _)) = s.borrow().as_ref() {
            app.window.present();
            return;
        }
        match open_vault() {
            Ok((ks, data_dir)) => {
                let bridge = start_bridge(&ks);
                let app = crate::app::App::new(application, ks, data_dir);
                app.window.present();
                s.replace(Some((app, bridge)));
            }
            Err(message) => error_window(application, &message),
        }
    });

    let quit = gio::SimpleAction::new("quit", None);
    let a = application.clone();
    quit.connect_activate(move |_, _| a.quit());
    application.add_action(&quit);

    let s = state.clone();
    application.connect_shutdown(move |_| {
        if let Some((app, bridge)) = s.borrow_mut().take() {
            app.shutdown();
            drop(bridge);
        }
    });
    application.run()
}
