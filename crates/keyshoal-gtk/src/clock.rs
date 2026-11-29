//! Time that keeps counting while the computer sleeps.
//!
//! `Instant` and GLib timeouts use CLOCK_MONOTONIC, which stops during
//! suspend: a 30-second clipboard clear or a 5-minute idle lock would then
//! wait for 30 seconds or 5 minutes of awake time after resume. Deadlines
//! use CLOCK_BOOTTIME instead and are checked on each tick.

use std::time::Duration;

use rustix::time::{ClockId, clock_gettime};

/// Time since boot, including suspended time.
pub fn boot_now() -> Duration {
    let now = clock_gettime(ClockId::Boottime);
    Duration::new(now.tv_sec as u64, now.tv_nsec as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boottime_advances() {
        let a = boot_now();
        std::thread::sleep(Duration::from_millis(5));
        assert!(boot_now() > a);
    }
}
