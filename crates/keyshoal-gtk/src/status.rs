//! The words the header bar and the Devices dialog use for sync.

use keyshoal_ffi::{SyncMode, SyncStatus};

fn devices(n: u32) -> String {
    if n == 1 {
        "1 device".to_owned()
    } else {
        format!("{n} devices")
    }
}

/// The short status under "Logins" in the header bar.
pub fn headline(status: &SyncStatus, paused: bool, conflicts: usize) -> String {
    let mut text = if paused {
        "Sync paused".to_owned()
    } else {
        match status.mode {
            SyncMode::Paused => "Locked".to_owned(),
            SyncMode::Unavailable => "Sync unavailable".to_owned(),
            SyncMode::Offline => "Offline".to_owned(),
            SyncMode::Synced => format!("Synced · {}", devices(status.peers)),
            SyncMode::Pending => format!("Syncing · {}", devices(status.peers)),
        }
    };
    match conflicts {
        0 => {}
        1 => text.push_str(" · 1 conflict"),
        n => text.push_str(&format!(" · {n} conflicts")),
    }
    text
}

/// A longer explanation for the Devices dialog.
pub fn detail(status: &SyncStatus, paused: bool) -> String {
    if paused {
        return "Paused. Changes stay on this computer until you resume sync.".to_owned();
    }
    match status.mode {
        SyncMode::Paused => "The vault is locked; nothing syncs.".to_owned(),
        SyncMode::Unavailable => {
            "Nearby sync could not start on this network. Check that the firewall allows local network traffic.".to_owned()
        }
        SyncMode::Offline if status.lan_neighbors > 0 => format!(
            "Found {} on this network; waiting for an exchange.",
            devices(status.lan_neighbors)
        ),
        SyncMode::Offline => "No other device of this vault is reachable on this network.".to_owned(),
        SyncMode::Synced => format!(
            "Up to date with {} on this network.",
            devices(status.peers)
        ),
        SyncMode::Pending => format!(
            "Exchanging changes with {} ({} up to date).",
            devices(status.peers),
            status.matched
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(mode: SyncMode, peers: u32) -> SyncStatus {
        SyncStatus {
            mode,
            peers,
            matched: peers,
            last_sync_ms: None,
            revision: 0,
            lan_running: true,
            lan_neighbors: peers,
        }
    }

    #[test]
    fn headlines() {
        assert_eq!(
            headline(&status(SyncMode::Synced, 2), false, 0),
            "Synced · 2 devices"
        );
        assert_eq!(
            headline(&status(SyncMode::Synced, 1), false, 0),
            "Synced · 1 device"
        );
        assert_eq!(
            headline(&status(SyncMode::Pending, 1), false, 0),
            "Syncing · 1 device"
        );
        assert_eq!(
            headline(&status(SyncMode::Offline, 0), false, 1),
            "Offline · 1 conflict"
        );
        assert_eq!(
            headline(&status(SyncMode::Synced, 2), true, 2),
            "Sync paused · 2 conflicts"
        );
        assert_eq!(
            headline(&status(SyncMode::Unavailable, 0), false, 0),
            "Sync unavailable"
        );
    }

    #[test]
    fn details() {
        assert!(detail(&status(SyncMode::Offline, 0), true).starts_with("Paused."));
        assert!(detail(&status(SyncMode::Offline, 0), false).contains("No other device"));
        assert!(detail(&status(SyncMode::Offline, 2), false).contains("Found 2 devices"));
        assert!(detail(&status(SyncMode::Synced, 1), false).contains("1 device"));
    }
}
