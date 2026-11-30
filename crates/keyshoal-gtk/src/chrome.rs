//! Connecting Chrome: what the package registered, whether Chrome has
//! reached the bridge, and per-user registrations left from before the
//! extension had a fixed ID.
//!
//! The extension's manifest holds a public key (`"key"`), so its ID is the
//! same wherever it is loaded from. The package installs the relay's host
//! manifest for that ID in Chrome's system-wide folders
//! (`scripts/package-gtk-deb.sh`), so nobody registers the relay by hand.
//! What is left for the user is loading the extension once per Chrome
//! profile: Developer mode, then Load unpacked. The Chrome dialog
//! (`dialogs::chrome`) walks them through it.

use std::fs;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::paths;

/// The native-messaging host name the extension asks for.
pub const HOST_NAME: &str = "com.keyshoal.desktop";
/// The packaged relay that the host manifests name.
pub const RELAY: &str = "/usr/lib/keyshoal/chrome/keyshoal-chrome-host";
/// The packaged extension, for Load unpacked.
pub const EXTENSION_DIR: &str = "/usr/lib/keyshoal/chrome/extension";
/// The browsers the package registers the relay with, and their system-wide
/// host folders. The package also registers Chrome for Testing
/// (`/etc/opt/chrome_for_testing`), which the tests use; the dialog does not
/// mention it.
pub const BROWSERS: [(&str, &str); 2] = [
    ("Google Chrome", "/etc/opt/chrome/native-messaging-hosts"),
    ("Chromium", "/etc/chromium/native-messaging-hosts"),
];
/// The per-user profile folders that the removed `install-chrome-host.sh`
/// wrote to, under `${CHROME_CONFIG_HOME:-${XDG_CONFIG_HOME:-~/.config}}`.
const USER_FAMILIES: [&str; 3] = ["google-chrome", "chromium", "google-chrome-for-testing"];

/// When Chrome last reached the bridge in this run of the app. The bridge's
/// threads mark it; the UI reads it.
#[derive(Default)]
pub struct Activity(AtomicU64);

impl Activity {
    /// Records a request from Chrome now.
    pub fn mark(&self) {
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(1, |d| d.as_millis() as u64);
        self.0.store(ms.max(1), Ordering::Relaxed);
    }

    /// The Unix time in milliseconds of the last request, if there was one.
    pub fn last_ms(&self) -> Option<u64> {
        match self.0.load(Ordering::Relaxed) {
            0 => None,
            ms => Some(ms),
        }
    }
}

/// The Chrome side of the running app.
pub struct Chrome {
    /// Why the bridge is not running, or None when it is.
    pub bridge_error: Option<String>,
    pub activity: std::sync::Arc<Activity>,
}

/// `path` inside `root` (`/` for the real system, a temporary folder in
/// tests).
fn under(root: &Path, path: &str) -> PathBuf {
    root.join(path.trim_start_matches('/'))
}

/// The browsers whose system-wide folder has Keyshoal's host manifest while
/// the relay it names is installed. Empty for a build that did not come from
/// the package.
pub fn registered_browsers(root: &Path) -> Vec<&'static str> {
    if !under(root, RELAY).is_file() {
        return Vec::new();
    }
    BROWSERS
        .iter()
        .filter(|(_, dir)| under(root, dir).join(format!("{HOST_NAME}.json")).is_file())
        .map(|(name, _)| *name)
        .collect()
}

/// The folder that holds the per-user Chrome profile folders.
pub fn user_config_home() -> Option<PathBuf> {
    let absolute = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    absolute("CHROME_CONFIG_HOME")
        .or_else(|| absolute("XDG_CONFIG_HOME"))
        .or_else(|| absolute("HOME").map(|home| home.join(".config")))
}

/// Removes per-user host manifests that the removed `install-chrome-host.sh`
/// wrote for a packaged relay (this package's, or the Electron app's in
/// `/opt/keyshoal`), and returns the files it removed.
///
/// Chrome reads a per-user manifest before the system-wide one, and those
/// name the extension's old, path-based ID, so one left over would keep
/// Chrome from reaching Keyshoal after the upgrade. A manifest that names
/// any other relay, such as a developer's own build, stays. So does
/// anything that is not a small regular file of this user's.
pub fn retire_old_registrations(config_home: &Path) -> Vec<PathBuf> {
    let mut removed = Vec::new();
    for family in USER_FAMILIES {
        let file = config_home
            .join(family)
            .join("NativeMessagingHosts")
            .join(format!("{HOST_NAME}.json"));
        if is_old_registration(&file) && fs::remove_file(&file).is_ok() {
            removed.push(file);
        }
    }
    removed
}

fn is_old_registration(file: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(file) else {
        return false;
    };
    if !meta.is_file() || meta.uid() != paths::current_uid() || meta.len() > 4096 {
        return false;
    }
    let mut text = String::new();
    if fs::File::open(file)
        .and_then(|mut f| f.read_to_string(&mut text))
        .is_err()
    {
        return false;
    }
    let Ok(manifest) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    let relay = manifest.get("path").and_then(|p| p.as_str());
    manifest.get("name").and_then(|n| n.as_str()) == Some(HOST_NAME)
        && relay.is_some_and(|relay| relay == RELAY || relay.starts_with("/opt/keyshoal/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(relay: &str) -> String {
        format!(
            r#"{{"name": "{HOST_NAME}", "description": "Keyshoal local vault bridge", "path": "{relay}", "type": "stdio", "allowed_origins": ["chrome-extension://abcdefghijklmnopabcdefghijklmnop/"]}}"#
        )
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn finds_the_packaged_registrations() {
        let root = tempfile::tempdir().unwrap();
        assert!(registered_browsers(root.path()).is_empty());
        for (_, dir) in BROWSERS {
            write(
                &under(root.path(), dir).join("com.keyshoal.desktop.json"),
                &manifest(RELAY),
            );
        }
        // Without the relay, the manifests point at nothing.
        assert!(registered_browsers(root.path()).is_empty());
        write(&under(root.path(), RELAY), "");
        assert_eq!(
            registered_browsers(root.path()),
            ["Google Chrome", "Chromium"]
        );
        fs::remove_file(under(root.path(), BROWSERS[1].1).join("com.keyshoal.desktop.json"))
            .unwrap();
        assert_eq!(registered_browsers(root.path()), ["Google Chrome"]);
    }

    #[test]
    fn retires_only_the_old_script_registrations() {
        let config = tempfile::tempdir().unwrap();
        let file = |family: &str| {
            config
                .path()
                .join(family)
                .join("NativeMessagingHosts")
                .join("com.keyshoal.desktop.json")
        };
        // What install-chrome-host.sh wrote for the GTK and Electron packages.
        write(&file("google-chrome"), &manifest(RELAY));
        write(
            &file("chromium"),
            &manifest("/opt/keyshoal/chrome/keyshoal-native-host"),
        );
        // A developer's own relay stays.
        write(
            &file("google-chrome-for-testing"),
            &manifest("/home/dev/keyshoal/target/debug/keyshoal-chrome-host"),
        );
        let removed = retire_old_registrations(config.path());
        assert_eq!(removed, [file("google-chrome"), file("chromium")]);
        assert!(!file("google-chrome").exists());
        assert!(!file("chromium").exists());
        assert!(file("google-chrome-for-testing").exists());
        // Another host's name, broken JSON and a symlink stay too.
        write(
            &file("google-chrome"),
            &manifest(RELAY).replace(HOST_NAME, "com.example.other"),
        );
        write(&file("chromium"), "{not json");
        fs::remove_file(file("google-chrome-for-testing")).unwrap();
        let target = config.path().join("elsewhere.json");
        write(&target, &manifest(RELAY));
        std::os::unix::fs::symlink(&target, file("google-chrome-for-testing")).unwrap();
        assert!(retire_old_registrations(config.path()).is_empty());
        assert!(target.exists());
    }

    #[test]
    fn activity_records_the_last_request() {
        let activity = Activity::default();
        assert_eq!(activity.last_ms(), None);
        activity.mark();
        assert!(activity.last_ms().is_some_and(|ms| ms > 1_700_000_000_000));
    }
}
