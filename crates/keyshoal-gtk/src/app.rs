//! The window, its pages, and the vault's lifecycle: create, join, unlock,
//! recover, lock and delete.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use keyshoal_ffi::{EmergencyKit, Keyshoal, KeyshoalError, VaultState};

use crate::clipboard::{CLEAR_AFTER, SecretClipboard};
use crate::dialogs::{ChromeView, DevicesView};
use crate::kit::{KitMode, KitPages};
use crate::lock_settings::LockSettings;
use crate::vault::VaultView;
use crate::watch::{self, Idle, Trigger};
use crate::widgets::{self, FormPage, set_error};

pub struct App {
    pub ks: Arc<Keyshoal>,
    /// The vault folder, for the unconfirmed-kit marker (see `kit`).
    pub data_dir: std::path::PathBuf,
    pub window: adw::ApplicationWindow,
    toasts: adw::ToastOverlay,
    stack: gtk::Stack,
    pub clipboard: SecretClipboard<gdk::Clipboard>,
    idle: Rc<Idle>,
    lock_settings: Cell<LockSettings>,
    /// The user paused sync. Kept for this run of the app.
    pub paused: Cell<bool>,
    revision: Cell<u64>,
    passphrase_news_shown: Cell<bool>,
    invalid_notice_shown: Cell<bool>,
    pub kit: RefCell<Option<(KitMode, EmergencyKit)>>,
    forms: Forms,
    pub kit_pages: KitPages,
    pub vault: VaultView,
    pub devices: RefCell<Option<DevicesView>>,
    /// The bridge's state and Chrome's last request.
    pub chrome: crate::chrome::Chrome,
    /// The open Chrome dialog, refreshed each tick.
    pub chrome_view: RefCell<Option<ChromeView>>,
    watch: RefCell<Option<watch::Watch>>,
    /// Starts (true) and stops (false) the LAN transport in order, off the
    /// main thread: stopping waits for its threads.
    lan: mpsc::Sender<bool>,
    lan_error: Arc<Mutex<Option<String>>>,
    /// Goes up at each lock. Work that started before a lock and ends
    /// after it is dropped (see `background`).
    generation: Cell<u64>,
    /// True while the core is locking on a worker thread.
    locking: Cell<bool>,
    /// logind delay inhibitors held while the vault is open.
    inhibitors: RefCell<Vec<std::os::fd::OwnedFd>>,
    /// A print of the Emergency Kit in progress, cancelled on lock.
    pub print: RefCell<Option<gtk::PrintOperation>>,
    no_lock_sources_shown: Cell<bool>,
}

struct CreateForm {
    page: FormPage,
    name: adw::EntryRow,
    pass: adw::PasswordEntryRow,
    confirm: adw::PasswordEntryRow,
    button: gtk::Button,
    error: gtk::Label,
}

struct JoinForm {
    page: FormPage,
    code: adw::EntryRow,
    pass: adw::PasswordEntryRow,
    button: gtk::Button,
    error: gtk::Label,
}

struct UnlockForm {
    page: FormPage,
    pass: adw::PasswordEntryRow,
    button: gtk::Button,
    error: gtk::Label,
    forgot: gtk::Button,
    delete: gtk::Button,
}

struct RecoverForm {
    page: FormPage,
    key: adw::EntryRow,
    pass: adw::PasswordEntryRow,
    confirm: adw::PasswordEntryRow,
    button: gtk::Button,
    error: gtk::Label,
}

struct Forms {
    welcome: FormPage,
    create_button: gtk::Button,
    join_button: gtk::Button,
    create: CreateForm,
    join: JoinForm,
    unlock: UnlockForm,
    recover: RecoverForm,
}

fn text(editable: &impl IsA<gtk::Editable>) -> String {
    editable.text().to_string()
}

impl Forms {
    fn build() -> Forms {
        let welcome = widgets::form_page(
            "Welcome to Keyshoal",
            "Keep your website logins in an encrypted vault on this computer, and sync them with your other devices over your own network.",
            false,
        );
        let create_button = widgets::pill("Create a new vault", true);
        let join_button = widgets::pill("Join with a setup code", false);
        welcome.column.append(&create_button);
        welcome.column.append(&join_button);

        let page = widgets::form_page(
            "Create a vault",
            "Choose a long passphrase, ideally several random words. You will unlock with it. Next, Keyshoal shows your Emergency Kit, the only way back if you forget the passphrase.",
            true,
        );
        let list = widgets::boxed_list();
        let name = widgets::entry("Vault name");
        name.set_text("Personal vault");
        let pass = widgets::secret("Passphrase");
        let confirm = widgets::secret("Confirm passphrase");
        list.append(&name);
        list.append(&pass);
        list.append(&confirm);
        page.column.append(&list);
        page.column.append(&widgets::note(
            "At least 10 characters. Keyshoal never stores your passphrase.",
        ));
        let error = widgets::error_label();
        page.column.append(&error);
        let button = widgets::pill("Create vault", true);
        page.column.append(&button);
        let create = CreateForm {
            page,
            name,
            pass,
            confirm,
            button,
            error,
        };

        let page = widgets::form_page(
            "Join a vault",
            "On a device that already has the vault, open Devices and copy the setup code. Paste it here and enter the vault’s passphrase.",
            true,
        );
        let list = widgets::boxed_list();
        let code = widgets::entry("Setup code");
        let pass = widgets::secret("Passphrase");
        list.append(&code);
        list.append(&pass);
        page.column.append(&list);
        let error = widgets::error_label();
        page.column.append(&error);
        let button = widgets::pill("Join vault", true);
        page.column.append(&button);
        let join = JoinForm {
            page,
            code,
            pass,
            button,
            error,
        };

        let page = widgets::form_page(
            "Unlock Keyshoal",
            "Enter the passphrase of this computer’s vault.",
            false,
        );
        let list = widgets::boxed_list();
        let pass = widgets::secret("Passphrase");
        list.append(&pass);
        page.column.append(&list);
        let error = widgets::error_label();
        page.column.append(&error);
        let button = widgets::pill("Unlock", true);
        page.column.append(&button);
        let forgot = widgets::link("Forgot passphrase?", false);
        let delete = widgets::link("Delete vault from this computer…", true);
        let links = gtk::Box::new(gtk::Orientation::Vertical, 0);
        links.append(&forgot);
        links.append(&delete);
        page.column.append(&links);
        let unlock = UnlockForm {
            page,
            pass,
            button,
            error,
            forgot,
            delete,
        };

        let page = widgets::form_page(
            "Forgot passphrase",
            "Type the recovery key from your Emergency Kit, then choose a new passphrase. It stays the same vault; your other devices get the new passphrase when they sync.",
            true,
        );
        let list = widgets::boxed_list();
        let key = widgets::entry("Recovery key");
        let pass = widgets::secret("New passphrase");
        let confirm = widgets::secret("Confirm new passphrase");
        list.append(&key);
        list.append(&pass);
        list.append(&confirm);
        page.column.append(&list);
        let error = widgets::error_label();
        page.column.append(&error);
        let button = widgets::pill("Set new passphrase", true);
        page.column.append(&button);
        let recover = RecoverForm {
            page,
            key,
            pass,
            confirm,
            button,
            error,
        };

        Forms {
            welcome,
            create_button,
            join_button,
            create,
            join,
            unlock,
            recover,
        }
    }

    /// Forgets everything typed into the forms.
    fn clear(&self) {
        for entry in [
            self.create.pass.upcast_ref::<gtk::Editable>(),
            self.create.confirm.upcast_ref(),
            self.join.code.upcast_ref(),
            self.join.pass.upcast_ref(),
            self.unlock.pass.upcast_ref(),
            self.recover.key.upcast_ref(),
            self.recover.pass.upcast_ref(),
            self.recover.confirm.upcast_ref(),
        ] {
            entry.set_text("");
        }
        for error in [
            &self.create.error,
            &self.join.error,
            &self.unlock.error,
            &self.recover.error,
        ] {
            set_error(error, "");
        }
    }
}

pub const APP_ID: &str = "app.keyshoal.Vault";

impl App {
    pub fn new(
        application: &adw::Application,
        ks: Arc<Keyshoal>,
        data_dir: std::path::PathBuf,
        chrome: crate::chrome::Chrome,
    ) -> Rc<App> {
        let window = adw::ApplicationWindow::builder()
            .application(application)
            .title("Keyshoal")
            .icon_name(APP_ID)
            .default_width(800)
            .default_height(560)
            .width_request(360)
            .height_request(480)
            .build();
        widgets::install_density_styles(&gtk::prelude::WidgetExt::display(&window));
        let toasts = adw::ToastOverlay::new();
        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .build();
        toasts.set_child(Some(&stack));
        window.set_content(Some(&toasts));

        let forms = Forms::build();
        stack.add_named(&forms.welcome.root, Some("welcome"));
        stack.add_named(&forms.create.page.root, Some("create"));
        stack.add_named(&forms.join.page.root, Some("join"));
        stack.add_named(&forms.unlock.page.root, Some("unlock"));
        stack.add_named(&forms.recover.page.root, Some("recover"));
        let kit_pages = KitPages::build();
        stack.add_named(&kit_pages.kit_root, Some("kit"));
        stack.add_named(&kit_pages.check_root, Some("check"));
        let vault = VaultView::build(&window);
        stack.add_named(&vault.root, Some("vault"));

        let (lan, orders) = mpsc::channel::<bool>();
        let lan_error: Arc<Mutex<Option<String>>> = Arc::default();
        let (worker_ks, worker_error) = (ks.clone(), lan_error.clone());
        std::thread::Builder::new()
            .name("keyshoal-lan-control".into())
            .spawn(move || {
                for start in orders {
                    if start {
                        if let Err(error) = worker_ks.lan_start() {
                            *worker_error.lock().unwrap_or_else(|p| p.into_inner()) =
                                Some(error.to_string());
                        }
                    } else {
                        worker_ks.lan_stop();
                    }
                }
            })
            .expect("thread");
        let clipboard = SecretClipboard::new(
            gtk::prelude::WidgetExt::display(&window).clipboard(),
            CLEAR_AFTER,
            crate::clock::boot_now,
        );
        let lock_settings = LockSettings::load(&data_dir);
        let app = Rc::new(App {
            ks,
            data_dir,
            window,
            toasts,
            stack,
            clipboard,
            idle: Idle::new(Idle::limit_from_env()),
            lock_settings: Cell::new(lock_settings),
            paused: Cell::new(false),
            revision: Cell::new(u64::MAX),
            passphrase_news_shown: Cell::new(false),
            invalid_notice_shown: Cell::new(false),
            kit: RefCell::new(None),
            forms,
            kit_pages,
            vault,
            devices: RefCell::new(None),
            chrome,
            chrome_view: RefCell::new(None),
            watch: RefCell::new(None),
            lan,
            lan_error,
            generation: Cell::new(0),
            locking: Cell::new(false),
            inhibitors: RefCell::default(),
            print: RefCell::new(None),
            no_lock_sources_shown: Cell::new(false),
        });
        app.connect_forms();
        crate::kit::connect(&app);
        crate::vault::connect(&app);
        app.install_actions(application);
        app.watch_activity();
        app.show_start();
        app
    }

    pub fn weak(self: &Rc<Self>) -> Weak<App> {
        Rc::downgrade(self)
    }

    pub fn toast(&self, message: &str) {
        let toast = adw::Toast::new(message);
        toast.set_timeout(4);
        // The newest message replaces the one on screen instead of queueing.
        toast.set_priority(adw::ToastPriority::High);
        self.toasts.add_toast(toast);
        self.window
            .announce(message, gtk::AccessibleAnnouncementPriority::Medium);
    }

    pub fn show(&self, page: &str) {
        self.stack.set_visible_child_name(page);
        let focus: Option<gtk::Widget> = match page {
            "unlock" => Some(self.forms.unlock.pass.clone().upcast()),
            "create" => Some(self.forms.create.pass.clone().upcast()),
            "join" => Some(self.forms.join.code.clone().upcast()),
            "recover" => Some(self.forms.recover.key.clone().upcast()),
            _ => None,
        };
        if let Some(focus) = focus {
            focus.grab_focus();
        }
    }

    pub fn page(&self) -> String {
        self.stack
            .visible_child_name()
            .map(|n| n.to_string())
            .unwrap_or_default()
    }

    pub fn show_start(&self) {
        match self.ks.state() {
            VaultState::NoVault => self.show("welcome"),
            VaultState::Locked => self.show("unlock"),
            // Never at start; the core opens locked.
            VaultState::Unlocked => self.show("vault"),
        }
    }

    /// Runs `work` on a worker thread (the KDF calls take about a second),
    /// with `busy` insensitive meanwhile, then `done` on the main thread.
    ///
    /// If Keyshoal locked while `work` ran, `done` is skipped: a result from
    /// before the lock must not reappear after it. If `work` opened the
    /// vault meanwhile (unlock, create, rotate…), it is locked again.
    pub fn background<T: Send + 'static>(
        self: &Rc<Self>,
        busy: &[gtk::Widget],
        work: impl FnOnce(&Keyshoal) -> T + Send + 'static,
        done: impl FnOnce(&Rc<App>, T) + 'static,
    ) {
        let ks = self.ks.clone();
        let busy = busy.to_vec();
        for widget in &busy {
            widget.set_sensitive(false);
        }
        let app = self.clone();
        let generation = self.generation.get();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || work(&ks)).await;
            for widget in &busy {
                widget.set_sensitive(true);
            }
            if app.generation.get() != generation {
                drop(result);
                app.relock_stale();
                return;
            }
            match result {
                Ok(value) => done(&app, value),
                Err(_) => app.toast("Keyshoal hit an internal error."),
            }
        });
    }

    /// Work that began before a lock finished after it.
    fn relock_stale(self: &Rc<Self>) {
        if self.ks.state() == VaultState::Unlocked {
            // The core drops the keys at once; stopping LAN runs in the background.
            self.ks.lock();
            self.inhibitors.take();
        }
        self.forms.clear();
        self.kit.replace(None);
        self.kit_pages.clear();
        self.show_start();
        if crate::kit::has_unconfirmed(self) {
            self.toast(
                "Keyshoal locked before you saved your Emergency Kit. Unlock to see it again.",
            );
        }
    }

    /// Counts locks; see `background`.
    pub fn generation(&self) -> u64 {
        self.generation.get()
    }

    /// The vault just opened: start sync and show the logins.
    pub fn opened(self: &Rc<Self>) {
        self.forms.clear();
        self.revision.set(u64::MAX);
        self.passphrase_news_shown.set(false);
        self.invalid_notice_shown.set(false);
        self.idle.touch();
        self.start_sync();
        self.hold_sleep();
        self.vault.reset();
        self.refresh();
        if crate::kit::resume_unconfirmed(self) {
            return;
        }
        self.show("vault");
        let quiet = self
            .watch
            .borrow()
            .as_ref()
            .is_some_and(|w| !w.has_screen_source);
        if quiet && self.lock_settings().screen && !self.no_lock_sources_shown.replace(true) {
            self.toast("Keyshoal can’t detect screen locking on this desktop. You can enable another trigger in Vault locking.");
        }
    }

    pub fn lock_settings(&self) -> LockSettings {
        self.lock_settings.get()
    }

    pub fn set_lock_settings(self: &Rc<Self>, settings: LockSettings) -> bool {
        let previous = self.lock_settings();
        if previous == settings {
            return true;
        }
        if settings.save(&self.data_dir).is_err() {
            self.toast("Keyshoal couldn’t save the lock settings.");
            return false;
        }
        self.lock_settings.set(settings);
        self.idle.touch();
        if previous.sleep != settings.sleep {
            if settings.sleep && self.ks.state() == VaultState::Unlocked {
                self.hold_sleep();
            } else {
                self.inhibitors.take();
            }
        }
        true
    }

    pub fn inactivity_enabled(&self) -> bool {
        self.idle.limit(self.lock_settings().inactivity).is_some()
    }

    pub fn inactivity_overridden(&self) -> bool {
        self.idle.overridden()
    }

    /// Holds logind's sleep delay inhibitors while the vault is open.
    fn hold_sleep(self: &Rc<Self>) {
        if !self.lock_settings().sleep {
            return;
        }
        let weak = self.weak();
        let generation = self.generation.get();
        if let Some(watch) = self.watch.borrow().as_ref() {
            watch.inhibit_sleep(move |fds| {
                if let Some(app) = weak.upgrade()
                    && app.generation.get() == generation
                    && app.lock_settings().sleep
                    && app.ks.state() == VaultState::Unlocked
                {
                    app.inhibitors.replace(fds);
                }
                // Otherwise the fds drop here: locked meanwhile.
            });
        }
    }

    pub fn start_sync(&self) {
        if !self.paused.get() {
            let _ = self.lan.send(true);
        }
    }

    pub fn stop_sync(&self) {
        let _ = self.lan.send(false);
    }

    pub fn set_paused(self: &Rc<Self>, paused: bool) {
        self.paused.set(paused);
        if paused {
            self.stop_sync();
        } else if self.ks.state() == VaultState::Unlocked {
            self.start_sync();
        }
        if let Some(action) = self.window.lookup_action("pause-sync")
            && let Ok(action) = action.downcast::<gio::SimpleAction>()
        {
            action.set_state(&paused.to_variant());
        }
        self.tick();
    }

    /// Locks now, from the menu, a shortcut, the inactivity timer or a
    /// session signal.
    ///
    /// The screen forgets every secret at once. The core then drops the
    /// keys on a worker thread (it stops the LAN transport first, which can
    /// take a second or two), and only after that are the sleep inhibitors
    /// released, so the system can't suspend or hibernate with the keys in
    /// memory.
    pub fn lock(self: &Rc<Self>, reason: Option<Trigger>) {
        if self.locking.get() {
            return;
        }
        let unlocked = self.ks.state() == VaultState::Unlocked;
        // Results of anything started before this (an unlock, a create, a
        // confirmation) no longer apply.
        self.generation.set(self.generation.get() + 1);
        if !unlocked {
            // Still clear what was typed before unlocking: a recovery key,
            // a setup code, passphrases, and any open dialog.
            self.clipboard.clear_now();
            self.close_secondary_windows();
            self.forms.clear();
            self.kit.replace(None);
            self.kit_pages.clear();
            self.idle.touch();
            self.show_start();
            return;
        }
        self.locking.set(true);
        self.clipboard.clear_now();
        self.close_secondary_windows();
        self.devices.replace(None);
        self.kit.replace(None);
        self.kit_pages.clear();
        self.vault.reset();
        self.forms.clear();
        self.show("unlock");
        if let Some(reason) = reason {
            eprintln!("keyshoal: locked ({reason:?})");
            self.toast("Keyshoal locked itself.");
        }
        let inhibitors = self.inhibitors.take();
        let ks = self.ks.clone();
        let weak = self.weak();
        glib::spawn_future_local(async move {
            let _ = gio::spawn_blocking(move || ks.lock()).await;
            drop(inhibitors);
            if let Some(app) = weak.upgrade() {
                app.locking.set(false);
            }
        });
    }

    /// Closes dialogs, the print dialog and any other window but the main one.
    fn close_secondary_windows(&self) {
        // Dialogs inside the window, innermost first; stop if one refuses.
        let mut previous = None;
        while let Some(dialog) = self.window.visible_dialog() {
            if previous.as_ref() == Some(&dialog) {
                break;
            }
            dialog.force_close();
            previous = Some(dialog);
        }
        if let Some(print) = self.print.take() {
            print.cancel();
        }
        let main: gtk::Window = self.window.clone().upcast();
        for window in gtk::Window::list_toplevels() {
            if let Ok(window) = window.downcast::<gtk::Window>()
                && window != main
            {
                window.destroy();
            }
        }
    }

    /// Called every second: sync status, new logins from sync, and the
    /// inactivity timer.
    pub fn tick(self: &Rc<Self>) {
        self.clipboard.poll();
        if let Some(view) = self.chrome_view.borrow().as_ref() {
            view.update(self);
        }
        if self.locking.get() {
            return;
        }
        if self.idle.expired_at(
            crate::clock::boot_now(),
            self.lock_settings().accepts(Trigger::Inactive),
        ) {
            // Locked or not: an unattended form is cleared too.
            self.lock(Some(Trigger::Inactive));
            return;
        }
        if self.ks.state() != VaultState::Unlocked {
            if self.page() == "vault" || self.page() == "kit" || self.page() == "check" {
                self.show_start();
            }
            return;
        }
        let failed = self
            .lan_error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        if let Some(message) = failed {
            self.toast(&message);
        }
        let Some(status) = self.sync_status() else {
            return;
        };
        if status.revision != self.revision.get() {
            self.revision.set(status.revision);
            self.refresh();
            // `set_state`, not `change_state`: showing the value saves nothing.
            if let (Some(action), Ok(allowed)) = (
                self.window
                    .lookup_action("chrome-writes")
                    .and_then(|a| a.downcast::<gio::SimpleAction>().ok()),
                self.ks.chrome_writes_allowed(),
            ) {
                action.set_state(&allowed.to_variant());
            }
        }
        // Every login Chrome adds or changes is shown, so none goes unseen.
        let notices = self.ks.take_chrome_notices();
        if !notices.is_empty() {
            self.toast(&notices.join(" "));
        }
        self.vault.show_status(&status, self.paused.get());
        if let Some(devices) = self.devices.borrow().as_ref() {
            devices.update(self, &status);
        }
        if !self.passphrase_news_shown.get()
            && let Ok(news) = self.ks.passphrase_status()
        {
            if news.updated_from_sync {
                self.passphrase_news_shown.set(true);
                self.toast("Your passphrase was changed on another device. Use the new one next time you unlock.");
            } else if news.invalid_changes > 0 && !self.invalid_notice_shown.get() {
                // Quiet: once per unlock, and the details stay in Devices.
                self.invalid_notice_shown.set(true);
                self.toast(&crate::dialogs::invalid_notice(news.invalid_changes));
            }
        }
    }

    pub fn sync_status(&self) -> Option<keyshoal_ffi::SyncStatus> {
        Some(self.ks.sync_status())
    }

    pub fn refresh(self: &Rc<Self>) {
        crate::vault::refresh(self);
    }

    fn watch_activity(self: &Rc<Self>) {
        {
            for controller in [
                gtk::EventControllerKey::new().upcast::<gtk::EventController>(),
                gtk::EventControllerMotion::new().upcast(),
                gtk::GestureClick::new().upcast(),
                gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES)
                    .upcast(),
            ] {
                controller.set_propagation_phase(gtk::PropagationPhase::Capture);
                let idle = self.idle.clone();
                match controller.clone().downcast::<gtk::EventControllerKey>() {
                    Ok(key) => {
                        key.connect_key_pressed(move |_, _, _, _| {
                            idle.touch();
                            glib::Propagation::Proceed
                        });
                    }
                    Err(controller) => {
                        if let Some(motion) =
                            controller.downcast_ref::<gtk::EventControllerMotion>()
                        {
                            motion.connect_motion(move |_, _, _| idle.touch());
                        } else if let Some(click) = controller.downcast_ref::<gtk::GestureClick>() {
                            click.connect_pressed(move |_, _, _, _| idle.touch());
                        } else if let Some(scroll) =
                            controller.downcast_ref::<gtk::EventControllerScroll>()
                        {
                            scroll.connect_scroll(move |_, _, _| {
                                idle.touch();
                                glib::Propagation::Proceed
                            });
                        }
                    }
                }
                self.window.add_controller(controller);
            }
        }
        let weak = self.weak();
        self.watch.replace(Some(watch::watch(move |trigger| {
            if let Some(app) = weak.upgrade()
                && app.lock_settings().accepts(trigger)
            {
                app.lock(Some(trigger));
            }
        })));
        let weak = self.weak();
        glib::timeout_add_local(Duration::from_secs(1), move || match weak.upgrade() {
            Some(app) => {
                app.tick();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
    }

    pub fn shutdown(&self) {
        self.clipboard.clear_now();
        self.ks.lan_stop();
        self.ks.lock();
        self.inhibitors.take();
        self.watch.replace(None);
    }

    fn install_actions(self: &Rc<Self>, application: &adw::Application) {
        let add = |name: &str, run: fn(&Rc<App>)| {
            let action = gio::SimpleAction::new(name, None);
            let weak = self.weak();
            action.connect_activate(move |_, _| {
                if let Some(app) = weak.upgrade() {
                    run(&app);
                }
            });
            self.window.add_action(&action);
            action
        };
        add("lock", |app| app.lock(None));
        add("lock-settings", crate::lock_settings::show);
        add("devices", crate::dialogs::devices);
        add("chrome", crate::dialogs::chrome);
        add("identity", crate::dialogs::identity);
        add("show-kit", |app| match app.ks.emergency_kit() {
            Ok(kit) => crate::kit::start(app, KitMode::Show, kit),
            Err(error) => app.toast(&error.to_string()),
        });
        add("change-passphrase", crate::dialogs::change_passphrase);
        add("rotate-key", crate::dialogs::rotate_key);
        add("add-login", |app| {
            if app.page() == "vault" {
                crate::dialogs::edit_login(app, None);
            }
        });
        add("search", |app| {
            if app.page() == "vault" {
                app.vault.focus_search();
            }
        });
        add("about", crate::dialogs::about);
        let pause = gio::SimpleAction::new_stateful("pause-sync", None, &false.to_variant());
        let weak = self.weak();
        pause.connect_change_state(move |_, value| {
            if let (Some(app), Some(paused)) = (weak.upgrade(), value.and_then(|v| v.get::<bool>()))
            {
                app.set_paused(paused);
            }
        });
        self.window.add_action(&pause);
        // A vault setting that syncs; `tick` shows its current value.
        let chrome = gio::SimpleAction::new_stateful("chrome-writes", None, &true.to_variant());
        let weak = self.weak();
        chrome.connect_change_state(move |action, value| {
            let (Some(app), Some(allowed)) = (weak.upgrade(), value.and_then(|v| v.get::<bool>()))
            else {
                return;
            };
            match app.ks.set_chrome_writes_allowed(allowed) {
                Ok(()) => {
                    action.set_state(&allowed.to_variant());
                    app.toast(if allowed {
                        "Chrome can save logins and remember sign-in forms."
                    } else {
                        "Chrome can no longer save logins or remember sign-in forms."
                    });
                }
                Err(e) => app.toast(&e.to_string()),
            }
        });
        self.window.add_action(&chrome);

        application.set_accels_for_action("win.lock", &["<Control>l"]);
        application.set_accels_for_action("win.add-login", &["<Control>n"]);
        application.set_accels_for_action("win.search", &["<Control>f"]);
        application.set_accels_for_action("window.close", &["<Control>w"]);
        application.set_accels_for_action("app.quit", &["<Control>q"]);
    }

    fn connect_forms(self: &Rc<Self>) {
        let f = &self.forms;
        let go = |button: &gtk::Button, page: &'static str| {
            let weak = self.weak();
            button.connect_clicked(move |_| {
                if let Some(app) = weak.upgrade() {
                    app.forms.clear();
                    app.show(page);
                }
            });
        };
        go(&f.create_button, "create");
        go(&f.join_button, "join");
        go(f.create.page.back.as_ref().expect("back"), "welcome");
        go(f.join.page.back.as_ref().expect("back"), "welcome");
        go(f.recover.page.back.as_ref().expect("back"), "unlock");
        go(&f.unlock.forgot, "recover");

        // Create
        let submit = {
            let weak = self.weak();
            move || {
                let Some(app) = weak.upgrade() else { return };
                let c = &app.forms.create;
                let (pass, confirm) = (text(&c.pass), text(&c.confirm));
                if pass != confirm {
                    set_error(&c.error, "The passphrases don’t match.");
                    return;
                }
                let name = match text(&c.name).trim() {
                    "" => "Personal vault".to_owned(),
                    name => name.to_owned(),
                };
                set_error(&c.error, "");
                c.button.set_label("Creating…");
                let busy = [c.button.clone().upcast(), c.page.root.clone().upcast()];
                // Marked as soon as the core committed (it drops the vault if a
                // lock came during the KDF), so a lock or a crash before the
                // save check brings the kit back at the next unlock.
                let dir = app.data_dir.clone();
                app.background(
                    &busy,
                    move |ks| {
                        let created = ks.create(pass, name);
                        if created.is_ok() {
                            crate::kit::mark_unconfirmed(&dir, KitMode::Create);
                        }
                        created
                    },
                    |app, result| {
                        app.forms.create.button.set_label("Create vault");
                        match result {
                            Ok(kit) => {
                                app.forms.clear();
                                app.revision.set(u64::MAX);
                                crate::kit::start(app, KitMode::Create, kit);
                            }
                            // A lock during the KDF cancels the call; nothing to report.
                            Err(KeyshoalError::Locked) => {}
                            Err(error) => set_error(&app.forms.create.error, &error.to_string()),
                        }
                    },
                );
            }
        };
        let submit = Rc::new(submit);
        let s = submit.clone();
        f.create.button.connect_clicked(move |_| s());
        let s = submit.clone();
        f.create.confirm.connect_entry_activated(move |_| s());

        // Join
        let submit = {
            let weak = self.weak();
            move || {
                let Some(app) = weak.upgrade() else { return };
                let j = &app.forms.join;
                let code = text(&j.code).trim().to_owned();
                if let Err(error) = keyshoal_ffi::check_setup_code(code.clone()) {
                    set_error(&j.error, &error.to_string());
                    return;
                }
                let pass = text(&j.pass);
                set_error(&j.error, "");
                j.button.set_label("Joining…");
                let busy = [j.button.clone().upcast(), j.page.root.clone().upcast()];
                app.background(&busy, move |ks| ks.join(code, pass), |app, result| {
                    app.forms.join.button.set_label("Join vault");
                    match result {
                        Ok(()) => {
                            app.opened();
                            app.toast("Joined. Your logins arrive when this computer syncs with another device of the vault.");
                        }
                        // A lock during the KDF cancels the call; nothing to report.
                        Err(KeyshoalError::Locked) => {}
                        Err(error) => set_error(&app.forms.join.error, &error.to_string()),
                    }
                });
            }
        };
        let submit = Rc::new(submit);
        let s = submit.clone();
        f.join.button.connect_clicked(move |_| s());
        let s = submit.clone();
        f.join.pass.connect_entry_activated(move |_| s());

        // Unlock
        let submit = {
            let weak = self.weak();
            move || {
                let Some(app) = weak.upgrade() else { return };
                let u = &app.forms.unlock;
                let pass = text(&u.pass);
                if pass.is_empty() {
                    return;
                }
                set_error(&u.error, "");
                u.button.set_label("Unlocking…");
                let busy = [u.button.clone().upcast(), u.page.root.clone().upcast()];
                app.background(
                    &busy,
                    move |ks| ks.unlock(pass),
                    |app, result| {
                        let u = &app.forms.unlock;
                        u.button.set_label("Unlock");
                        match result {
                            Ok(()) => app.opened(),
                            // A lock during the KDF cancels the call; nothing to report.
                            Err(KeyshoalError::Locked) => {}
                            Err(error) => {
                                u.pass.set_text("");
                                set_error(&u.error, &error.to_string());
                                u.pass.grab_focus();
                            }
                        }
                    },
                );
            }
        };
        let submit = Rc::new(submit);
        let s = submit.clone();
        f.unlock.button.connect_clicked(move |_| s());
        let s = submit.clone();
        f.unlock.pass.connect_entry_activated(move |_| s());

        let weak = self.weak();
        f.unlock.delete.connect_clicked(move |_| {
            if let Some(app) = weak.upgrade() {
                crate::dialogs::delete_vault(&app);
            }
        });

        // Forgot passphrase
        let weak = self.weak();
        f.recover.key.connect_changed(move |row| {
            let Some(app) = weak.upgrade() else { return };
            let typed = text(row);
            let digits = typed.chars().filter(|c| c.is_ascii_alphanumeric()).count();
            // Check the checksum once the whole key is there.
            let message = if digits >= 56 {
                keyshoal_ffi::check_recovery_key(typed)
                    .err()
                    .map(|e| e.to_string())
            } else {
                None
            };
            set_error(&app.forms.recover.error, message.as_deref().unwrap_or(""));
        });
        let submit = {
            let weak = self.weak();
            move || {
                let Some(app) = weak.upgrade() else { return };
                let r = &app.forms.recover;
                let key = text(&r.key);
                if let Err(error) = keyshoal_ffi::check_recovery_key(key.clone()) {
                    set_error(&r.error, &error.to_string());
                    return;
                }
                let (pass, confirm) = (text(&r.pass), text(&r.confirm));
                if pass != confirm {
                    set_error(&r.error, "The passphrases don’t match.");
                    return;
                }
                set_error(&r.error, "");
                r.button.set_label("Checking…");
                let busy = [r.button.clone().upcast(), r.page.root.clone().upcast()];
                app.background(
                    &busy,
                    move |ks| ks.recover(key, pass),
                    |app, result| {
                        app.forms.recover.button.set_label("Set new passphrase");
                        match result {
                            Ok(()) => {
                                app.opened();
                                app.toast(
                                    "New passphrase set. Your other devices get it when they sync.",
                                );
                            }
                            Err(error @ KeyshoalError::WrongRecoveryKey)
                            | Err(error @ KeyshoalError::Input(_)) => {
                                set_error(&app.forms.recover.error, &error.to_string())
                            }
                            // A lock during the KDF cancels the call; nothing to report.
                            Err(KeyshoalError::Locked) => {}
                            Err(error) => set_error(&app.forms.recover.error, &error.to_string()),
                        }
                    },
                );
            }
        };
        let submit = Rc::new(submit);
        let s = submit.clone();
        f.recover.button.connect_clicked(move |_| s());
        let s = submit.clone();
        f.recover.confirm.connect_entry_activated(move |_| s());
    }

    /// After Delete vault: back to the start.
    pub fn deleted(self: &Rc<Self>) {
        crate::kit::clear_unconfirmed(self);
        self.generation.set(self.generation.get() + 1);
        self.inhibitors.take();
        self.clipboard.clear_now();
        self.vault.reset();
        self.forms.clear();
        self.show("welcome");
        self.toast("The vault was deleted from this computer.");
    }
}
