//! Local preferences, never part of the synced vault.

use std::path::Path;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::app::App;
use crate::watch::Trigger;

const FILE: &str = "vault-lock.ini";
const GROUP: &str = "Lock";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LockSettings {
    pub screen: bool,
    pub sleep: bool,
    pub system_idle: bool,
    pub inactivity: bool,
}

impl Default for LockSettings {
    fn default() -> Self {
        Self {
            screen: true,
            sleep: false,
            system_idle: false,
            inactivity: false,
        }
    }
}

impl LockSettings {
    pub fn load(dir: &Path) -> Self {
        let settings = Self::default();
        let file = glib::KeyFile::new();
        if file
            .load_from_file(dir.join(FILE), glib::KeyFileFlags::NONE)
            .is_err()
        {
            return settings;
        }
        let get = |name, default| file.boolean(GROUP, name).unwrap_or(default);
        Self {
            screen: get("ScreenLock", settings.screen),
            sleep: get("Sleep", settings.sleep),
            system_idle: get("SystemIdle", settings.system_idle),
            inactivity: get("Inactivity", settings.inactivity),
        }
    }

    pub fn save(self, dir: &Path) -> Result<(), glib::Error> {
        let file = glib::KeyFile::new();
        file.set_boolean(GROUP, "ScreenLock", self.screen);
        file.set_boolean(GROUP, "Sleep", self.sleep);
        file.set_boolean(GROUP, "SystemIdle", self.system_idle);
        file.set_boolean(GROUP, "Inactivity", self.inactivity);
        file.save_to_file(dir.join(FILE))
    }

    pub fn accepts(self, reason: Trigger) -> bool {
        match reason {
            Trigger::SessionLocked => self.screen,
            Trigger::Suspend => self.sleep,
            Trigger::SessionIdle | Trigger::ScreenSaver => self.system_idle,
            Trigger::Inactive => self.inactivity,
        }
    }
}

pub fn show(app: &Rc<App>) {
    let dialog = adw::PreferencesDialog::builder()
        .title("Vault locking")
        .build();
    let page = adw::PreferencesPage::new();
    let group = adw::PreferencesGroup::new();
    let settings = app.lock_settings();
    let add = |title: &str, active: bool, set: fn(&mut LockSettings, bool), overridden: bool| {
        let row = adw::SwitchRow::builder()
            .title(title)
            .active(active)
            .sensitive(!overridden)
            .build();
        if overridden {
            row.set_subtitle("Set by KEYSHOAL_IDLE_LOCK_SECONDS");
        }
        let weak = app.weak();
        row.connect_active_notify(move |row| {
            if let Some(app) = weak.upgrade() {
                let mut settings = app.lock_settings();
                set(&mut settings, row.is_active());
                if !app.set_lock_settings(settings) {
                    row.set_active(!row.is_active());
                }
            }
        });
        group.add(&row);
    };
    add(
        "Lock when the screen locks",
        settings.screen,
        |s, on| s.screen = on,
        false,
    );
    add(
        "Lock when the computer sleeps",
        settings.sleep,
        |s, on| s.sleep = on,
        false,
    );
    add(
        "Lock when the desktop goes idle or blanks",
        settings.system_idle,
        |s, on| s.system_idle = on,
        false,
    );
    add(
        "Lock after 1 hour without using Keyshoal",
        app.inactivity_enabled(),
        |s, on| s.inactivity = on,
        app.inactivity_overridden(),
    );
    let lock = gtk::Button::builder()
        .label("Lock now")
        .halign(gtk::Align::Start)
        .build();
    let weak = app.weak();
    lock.connect_clicked(move |_| {
        if let Some(app) = weak.upgrade() {
            app.lock(None);
        }
    });
    let actions = adw::PreferencesGroup::new();
    actions.add(&lock);
    page.add(&group);
    page.add(&actions);
    dialog.add(&page);
    dialog.present(Some(&app.window));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_only_accepts_a_screen_lock() {
        let settings = LockSettings::default();
        assert!(settings.accepts(Trigger::SessionLocked));
        for reason in [
            Trigger::Suspend,
            Trigger::SessionIdle,
            Trigger::ScreenSaver,
            Trigger::Inactive,
        ] {
            assert!(!settings.accepts(reason));
        }
    }

    #[test]
    fn preferences_survive_restart_and_invalid_values_use_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(LockSettings::load(dir.path()), LockSettings::default());
        let selected = LockSettings {
            screen: false,
            sleep: true,
            system_idle: true,
            inactivity: true,
        };
        selected.save(dir.path()).unwrap();
        assert_eq!(LockSettings::load(dir.path()), selected);
        std::fs::write(
            dir.path().join(FILE),
            "[Lock]\nScreenLock=bad\nSleep=true\n",
        )
        .unwrap();
        assert_eq!(
            LockSettings::load(dir.path()),
            LockSettings {
                sleep: true,
                ..Default::default()
            }
        );
    }
}
