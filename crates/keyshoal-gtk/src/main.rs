//! Keyshoal for Ubuntu and other GNOME desktops.

#[cfg(target_os = "linux")]
mod app;
#[cfg(target_os = "linux")]
mod bridge;
#[cfg(target_os = "linux")]
mod chrome;
#[cfg(target_os = "linux")]
mod clipboard;
#[cfg(target_os = "linux")]
mod clock;
#[cfg(target_os = "linux")]
mod dialogs;
#[cfg(target_os = "linux")]
mod kit;
#[cfg(target_os = "linux")]
mod lock_settings;
#[cfg(target_os = "linux")]
mod paths;
#[cfg(target_os = "linux")]
mod qr;
#[cfg(target_os = "linux")]
mod start;
#[cfg(target_os = "linux")]
mod status;
#[cfg(target_os = "linux")]
mod vault;
#[cfg(target_os = "linux")]
mod watch;
#[cfg(target_os = "linux")]
mod widgets;

#[cfg(target_os = "linux")]
pub use app::APP_ID;

#[cfg(target_os = "linux")]
fn main() -> gtk::glib::ExitCode {
    start::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("This is Keyshoal's Linux app. Use the Windows or mobile app on this system.");
    std::process::exit(1);
}
