//! When to lock by itself: before sleep, when the session locks or goes
//! idle, and after a while without input in Keyshoal.
//!
//! - logind on the system bus: `PrepareForSleep(true)` from the manager, and
//!   `Lock` or `IdleHint = true` on this session. While the vault is open,
//!   Keyshoal holds a logind *delay* inhibitor for sleep, so the system
//!   waits (up to logind's InhibitDelayMaxSec) until the vault is locked
//!   before it suspends or hibernates.
//! - The screen savers on the session bus: GNOME's and the freedesktop one
//!   (KDE, Xfce, Cinnamon, MATE) send `ActiveChanged(true)` when the screen
//!   locks or blanks.
//! - Keyshoal's own inactivity timer, on the boot-time clock.
//!
//! `KEYSHOAL_TEST_LOGIND_BUS=session` also watches a logind on the session
//! bus, where a test runs a fake one. It adds a source; it never replaces
//! the system bus.

use std::cell::Cell;
use std::os::fd::OwnedFd;
use std::rc::Rc;
use std::time::Duration;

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
    Inactive,
}

const LOGIN1: &str = "org.freedesktop.login1";
const LOGIN1_PATH: &str = "/org/freedesktop/login1";
const LOGIN1_MANAGER: &str = "org.freedesktop.login1.Manager";
const LOGIN1_SESSION: &str = "org.freedesktop.login1.Session";
const LOGIN1_USER: &str = "org.freedesktop.login1.User";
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

/// The subscriptions, and the logind connections to take inhibitors from.
pub struct Watch {
    subscriptions: Vec<(gio::DBusConnection, gio::SignalSubscriptionId)>,
    logind: Vec<gio::DBusConnection>,
    /// Sources that report suspend or a locked session were found.
    pub has_session_sources: bool,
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
    let session = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE).ok();
    let system = gio::bus_get_sync(gio::BusType::System, gio::Cancellable::NONE).ok();
    let mut watch = Watch {
        subscriptions: Vec::new(),
        logind: Vec::new(),
        has_session_sources: false,
    };
    let mut logind_buses: Vec<gio::DBusConnection> = system.iter().cloned().collect();
    if std::env::var("KEYSHOAL_TEST_LOGIND_BUS").is_ok_and(|v| v == "session")
        && let Some(session) = &session
    {
        logind_buses.push(session.clone());
    }
    for bus in logind_buses {
        if !has_owner(&bus, LOGIN1) {
            continue;
        }
        watch.subscribe(
            &bus,
            LOGIN1,
            LOGIN1_MANAGER,
            "PrepareForSleep",
            Some(LOGIN1_PATH),
            &lock,
        );
        match session_path(&bus) {
            Some(path) => {
                watch.subscribe(&bus, LOGIN1, LOGIN1_SESSION, "Lock", Some(&path), &lock);
                watch.subscribe(
                    &bus,
                    LOGIN1,
                    PROPERTIES,
                    "PropertiesChanged",
                    Some(&path),
                    &lock,
                );
            }
            None => eprintln!(
                "keyshoal: no logind session found; session lock and idle are not watched"
            ),
        }
        watch.logind.push(bus);
        watch.has_session_sources = true;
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
            watch.subscribe(session, name, name, "ActiveChanged", Some(path), &lock);
            watch.has_session_sources |= has_owner(session, name);
        }
    }
    watch
}

impl Watch {
    fn subscribe(
        &mut self,
        connection: &gio::DBusConnection,
        sender: &str,
        interface: &str,
        member: &str,
        path: Option<&str>,
        lock: &Rc<impl Fn(Trigger) + 'static>,
    ) {
        let lock = lock.clone();
        #[allow(deprecated)]
        let id = connection.signal_subscribe(
            Some(sender),
            Some(interface),
            Some(member),
            path,
            None,
            gio::DBusSignalFlags::NONE,
            move |_, _, _, interface, member, params| {
                if let Some(trigger) = trigger_for(interface, member, params) {
                    lock(trigger);
                }
            },
        );
        self.subscriptions.push((connection.clone(), id));
    }

    /// Takes a sleep delay inhibitor from each logind; `done` gets the fds.
    /// Closing them lets the system sleep.
    pub fn inhibit_sleep(&self, done: impl FnOnce(Vec<OwnedFd>) + 'static) {
        let buses = self.logind.clone();
        glib::spawn_future_local(async move {
            let mut fds = Vec::new();
            for bus in buses {
                let reply = bus
                    .call_with_unix_fd_list_future(
                        Some(LOGIN1),
                        LOGIN1_PATH,
                        LOGIN1_MANAGER,
                        "Inhibit",
                        Some(
                            &("sleep", "Keyshoal", "Lock the vault before sleep", "delay")
                                .to_variant(),
                        ),
                        Some(glib::VariantTy::new("(h)").expect("type")),
                        gio::DBusCallFlags::NONE,
                        2000,
                        gio::UnixFDList::NONE,
                    )
                    .await;
                match reply {
                    Ok((reply, Some(list))) => {
                        let index = reply
                            .child_value(0)
                            .get::<glib::variant::Handle>()
                            .map(|h| h.0);
                        if let Some(fd) = index.and_then(|i| list.get(i).ok()) {
                            fds.push(fd);
                        }
                    }
                    Ok((_, None)) => {}
                    Err(error) => eprintln!("keyshoal: could not delay sleep: {error}"),
                }
            }
            done(fds);
        });
    }
}

fn has_owner(bus: &gio::DBusConnection, name: &str) -> bool {
    bus.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "NameHasOwner",
        Some(&(name,).to_variant()),
        Some(glib::VariantTy::new("(b)").expect("type")),
        gio::DBusCallFlags::NONE,
        1000,
        gio::Cancellable::NONE,
    )
    .ok()
    .and_then(|reply| reply.child_value(0).get::<bool>())
    .unwrap_or(false)
}

fn call(
    bus: &gio::DBusConnection,
    path: &str,
    interface: &str,
    method: &str,
    args: Variant,
    reply: &str,
) -> Option<Variant> {
    bus.call_sync(
        Some(LOGIN1),
        path,
        interface,
        method,
        Some(&args),
        Some(glib::VariantTy::new(reply).ok()?),
        gio::DBusCallFlags::NONE,
        1000,
        gio::Cancellable::NONE,
    )
    .ok()
}

/// logind's object path for this user's session, such as
/// `/org/freedesktop/login1/session/_32`. Signals come from that path, not
/// from the `auto` alias.
///
/// `GetSession("auto")` finds the caller's session, and works for apps in
/// GNOME's and KDE's `app-*.scope` units, where `GetSessionByPID` fails.
/// Without one (a process outside any session), the user's display session.
pub fn session_path(bus: &gio::DBusConnection) -> Option<String> {
    let path = |reply: Variant| reply.child_value(0).str().map(str::to_owned);
    if let Some(found) = call(
        bus,
        LOGIN1_PATH,
        LOGIN1_MANAGER,
        "GetSession",
        ("auto",).to_variant(),
        "(o)",
    )
    .and_then(path)
    {
        return Some(found);
    }
    let uid = rustix::process::getuid().as_raw();
    let user = call(
        bus,
        LOGIN1_PATH,
        LOGIN1_MANAGER,
        "GetUser",
        (uid,).to_variant(),
        "(o)",
    )
    .and_then(path)?;
    let display = call(
        bus,
        &user,
        PROPERTIES,
        "Get",
        (LOGIN1_USER, "Display").to_variant(),
        "(v)",
    )?;
    display_session(&display.child_value(0).as_variant()?)
}

/// The session path from a User's `Display` property, `(so)`; `/` means none.
fn display_session(display: &Variant) -> Option<String> {
    let (_, path) = display.get::<(String, glib::variant::ObjectPath)>()?;
    let path = path.as_str().to_owned();
    (path != "/").then_some(path)
}

/// Keyshoal's own inactivity timer, on the boot-time clock.
pub struct Idle {
    last: Cell<Duration>,
    limit: Duration,
}

impl Idle {
    pub fn new(limit: Duration) -> Rc<Self> {
        Rc::new(Self {
            last: Cell::new(crate::clock::boot_now()),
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
        self.last.set(crate::clock::boot_now());
    }

    /// `now` is boot time, so a suspend longer than the limit expires it.
    pub fn expired_at(&self, now: Duration) -> bool {
        now.saturating_sub(self.last.get()) >= self.limit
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
    fn user_display_session() {
        let display = |path: &str| {
            (
                "7",
                glib::variant::ObjectPath::try_from(path.to_owned()).unwrap(),
            )
                .to_variant()
        };
        assert_eq!(
            display_session(&display("/org/freedesktop/login1/session/_7")).as_deref(),
            Some("/org/freedesktop/login1/session/_7")
        );
        assert_eq!(display_session(&display("/")), None);
        assert_eq!(display_session(&"x".to_variant()), None);
    }

    #[test]
    fn idle_timer_counts_suspended_time() {
        let idle = Idle::new(Duration::from_secs(60));
        let start = crate::clock::boot_now();
        assert!(!idle.expired_at(start));
        // A resume after the limit, by the boot-time clock.
        assert!(idle.expired_at(start + Duration::from_secs(61)));
        idle.touch();
        assert!(!idle.expired_at(crate::clock::boot_now() + Duration::from_secs(59)));
    }
}
