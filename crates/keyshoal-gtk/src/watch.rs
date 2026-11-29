//! When to lock by itself: on suspend, when the session locks or goes idle,
//! and after a while without input in Keyshoal.
//!
//! - logind on the system bus: `PrepareForSleep(true)` from the manager, and
//!   `Lock` or `IdleHint = true` on this session.
//! - The screen savers on the session bus: GNOME's and the freedesktop one
//!   (KDE, Xfce, Cinnamon, MATE) send `ActiveChanged(true)` when the screen
//!   locks or blanks.
//! - Keyshoal's own inactivity timer, for desktops with none of these.
//!
//! `KEYSHOAL_TEST_LOGIND_BUS=session` listens for the logind signals on the
//! session bus from any sender, so a headless test can send them.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::gio;
use gtk::glib;
use gtk::glib::Variant;
use gtk::prelude::*;

pub const IDLE_LOCK: Duration = Duration::from_secs(5 * 60);

/// Why Keyshoal locked by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    Suspend,
    SessionLocked,
    SessionIdle,
    ScreenSaver,
}

const LOGIN1: &str = "org.freedesktop.login1";
const LOGIN1_MANAGER: &str = "org.freedesktop.login1.Manager";
const LOGIN1_SESSION: &str = "org.freedesktop.login1.Session";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// Whether one D-Bus signal asks Keyshoal to lock.
pub fn trigger_for(interface: &str, member: &str, params: &Variant) -> Option<Trigger> {
    match (interface, member) {
        (LOGIN1_MANAGER, "PrepareForSleep") => params
            .get::<(bool,)>()
            .filter(|(starting,)| *starting)
            .map(|_| Trigger::Suspend),
        (LOGIN1_SESSION, "Lock") => Some(Trigger::SessionLocked),
        (PROPERTIES, "PropertiesChanged") => {
            if !params.is_type(glib::VariantTy::new("(sa{sv}as)").ok()?)
                || params.child_value(0).str() != Some(LOGIN1_SESSION)
            {
                return None;
            }
            let changed = glib::VariantDict::new(Some(&params.child_value(1)));
            (changed.lookup::<bool>("IdleHint").ok().flatten() == Some(true))
                .then_some(Trigger::SessionIdle)
        }
        ("org.gnome.ScreenSaver" | "org.freedesktop.ScreenSaver", "ActiveChanged") => params
            .get::<(bool,)>()
            .filter(|(active,)| *active)
            .map(|_| Trigger::ScreenSaver),
        _ => None,
    }
}

/// Keeps the D-Bus subscriptions alive.
pub struct Watch {
    subscriptions: Vec<(gio::DBusConnection, gio::SignalSubscriptionId)>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        for (connection, id) in self.subscriptions.drain(..) {
            #[allow(deprecated)]
            connection.signal_unsubscribe(id);
        }
    }
}

/// Subscribes to every lock signal that exists here; missing buses or
/// services are skipped. `lock` runs on the main thread.
pub fn watch(lock: impl Fn(Trigger) + 'static) -> Watch {
    let lock = Rc::new(lock);
    let test_bus = std::env::var("KEYSHOAL_TEST_LOGIND_BUS").is_ok_and(|v| v == "session");
    let session = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok();
    let system = if test_bus {
        session.clone()
    } else {
        gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).ok()
    };
    let mut subscriptions = Vec::new();
    let mut subscribe = |connection: &gio::DBusConnection,
                         sender: Option<&str>,
                         interface: &str,
                         member: Option<&str>,
                         path: Option<&str>| {
        let lock = lock.clone();
        #[allow(deprecated)]
        let id = connection.signal_subscribe(
            sender,
            Some(interface),
            member,
            path,
            None,
            gio::DBusSignalFlags::NONE,
            move |_, _, _, interface, member, params| {
                if let Some(trigger) = trigger_for(interface, member, params) {
                    lock(trigger);
                }
            },
        );
        subscriptions.push((connection.clone(), id));
    };

    if let Some(system) = &system {
        let sender = (!test_bus).then_some(LOGIN1);
        subscribe(
            system,
            sender,
            LOGIN1_MANAGER,
            Some("PrepareForSleep"),
            Some("/org/freedesktop/login1"),
        );
        // This session's object path; any session in test mode.
        let path = if test_bus {
            None
        } else {
            own_session_path(system)
        };
        if test_bus || path.is_some() {
            subscribe(
                system,
                sender,
                LOGIN1_SESSION,
                Some("Lock"),
                path.as_deref(),
            );
            subscribe(
                system,
                sender,
                PROPERTIES,
                Some("PropertiesChanged"),
                path.as_deref(),
            );
        }
    }
    if let Some(session) = &session {
        for (name, path) in [
            ("org.gnome.ScreenSaver", "/org/gnome/ScreenSaver"),
            (
                "org.freedesktop.ScreenSaver",
                "/org/freedesktop/ScreenSaver",
            ),
            ("org.freedesktop.ScreenSaver", "/ScreenSaver"),
        ] {
            subscribe(session, Some(name), name, Some("ActiveChanged"), Some(path));
        }
    }
    Watch { subscriptions }
}

/// logind's object path for this process's session, such as
/// `/org/freedesktop/login1/session/_32`. Signals come from that path, not
/// from the `auto` alias.
fn own_session_path(system: &gio::DBusConnection) -> Option<String> {
    let reply = system
        .call_sync(
            Some(LOGIN1),
            "/org/freedesktop/login1",
            LOGIN1_MANAGER,
            "GetSessionByPID",
            Some(&(std::process::id(),).to_variant()),
            Some(glib::VariantTy::new("(o)").ok()?),
            gio::DBusCallFlags::NONE,
            1000,
            gio::Cancellable::NONE,
        )
        .ok()?;
    reply.child_value(0).str().map(str::to_owned)
}

/// Keyshoal's own inactivity timer.
pub struct Idle {
    last: Cell<Instant>,
    limit: Duration,
}

impl Idle {
    pub fn new(limit: Duration) -> Rc<Self> {
        Rc::new(Self {
            last: Cell::new(Instant::now()),
            limit,
        })
    }

    /// The limit from `KEYSHOAL_IDLE_LOCK_SECONDS`, or 5 minutes. Zero
    /// turns the inactivity timer off.
    pub fn limit_from_env() -> Option<Duration> {
        match std::env::var("KEYSHOAL_IDLE_LOCK_SECONDS") {
            Ok(value) => match value.trim().parse::<u64>() {
                Ok(0) => None,
                Ok(seconds) => Some(Duration::from_secs(seconds)),
                Err(_) => Some(IDLE_LOCK),
            },
            Err(_) => Some(IDLE_LOCK),
        }
    }

    pub fn touch(&self) {
        self.last.set(Instant::now());
    }

    pub fn expired_at(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.last.get()) >= self.limit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suspend_locks_only_when_starting() {
        assert_eq!(
            trigger_for(LOGIN1_MANAGER, "PrepareForSleep", &(true,).to_variant()),
            Some(Trigger::Suspend)
        );
        assert_eq!(
            trigger_for(LOGIN1_MANAGER, "PrepareForSleep", &(false,).to_variant()),
            None
        );
        assert_eq!(
            trigger_for(LOGIN1_MANAGER, "PrepareForSleep", &().to_variant()),
            None
        );
    }

    #[test]
    fn session_lock_and_idle_hint() {
        assert_eq!(
            trigger_for(LOGIN1_SESSION, "Lock", &().to_variant()),
            Some(Trigger::SessionLocked)
        );
        assert_eq!(
            trigger_for(LOGIN1_SESSION, "Unlock", &().to_variant()),
            None
        );
        let changed = |interface: &str, idle: bool| {
            let dict = glib::VariantDict::new(None);
            dict.insert("IdleHint", idle);
            Variant::tuple_from_iter([
                interface.to_variant(),
                dict.end(),
                Vec::<String>::new().to_variant(),
            ])
        };
        assert_eq!(
            trigger_for(
                PROPERTIES,
                "PropertiesChanged",
                &changed(LOGIN1_SESSION, true)
            ),
            Some(Trigger::SessionIdle)
        );
        assert_eq!(
            trigger_for(
                PROPERTIES,
                "PropertiesChanged",
                &changed(LOGIN1_SESSION, false)
            ),
            None
        );
        assert_eq!(
            trigger_for(PROPERTIES, "PropertiesChanged", &changed("org.other", true)),
            None
        );
    }

    #[test]
    fn screen_savers() {
        for interface in ["org.gnome.ScreenSaver", "org.freedesktop.ScreenSaver"] {
            assert_eq!(
                trigger_for(interface, "ActiveChanged", &(true,).to_variant()),
                Some(Trigger::ScreenSaver)
            );
            assert_eq!(
                trigger_for(interface, "ActiveChanged", &(false,).to_variant()),
                None
            );
        }
    }

    #[test]
    fn idle_timer() {
        let idle = Idle::new(Duration::from_secs(60));
        let now = Instant::now();
        assert!(!idle.expired_at(now));
        assert!(idle.expired_at(now + Duration::from_secs(61)));
        idle.touch();
        assert!(!idle.expired_at(Instant::now() + Duration::from_secs(59)));
    }
}
