//! systemd readiness and the watchdog (spec 02 §2.5).
//!
//! Each hub service is `Type=notify` with an `sd_notify` watchdog. The interval
//! matters: Heartwood's is 5 s and it also has a hardware watchdog behind it, so
//! a hung Heartwood is restarted rather than left holding a valve open.
//!
//! All of this is a no-op when not run under systemd, so the same binary runs on
//! a laptop.

use std::time::Duration;

use tracing::{debug, warn};

/// Tells systemd the service is up and ready to serve.
pub fn ready() {
    if let Err(e) = sd_notify::notify(false, &[sd_notify::NotifyState::Ready]) {
        debug!(error = %e, "not running under systemd; ignoring readiness notify");
    }
}

/// The watchdog interval systemd expects, if any. `WatchdogSec` in the unit.
#[must_use]
pub fn interval() -> Option<Duration> {
    let mut usec = 0_u64;
    if sd_notify::watchdog_enabled(false, &mut usec) {
        // Ping at half the deadline so one missed tick is survivable.
        Some(Duration::from_micros(usec) / 2)
    } else {
        None
    }
}

/// Sends one watchdog ping.
pub fn ping() {
    if let Err(e) = sd_notify::notify(false, &[sd_notify::NotifyState::Watchdog]) {
        warn!(error = %e, "watchdog ping failed");
    }
}

/// Pings the watchdog forever at the interval systemd asked for.
///
/// Returns immediately when there is no watchdog configured, so a caller can
/// `tokio::spawn` this unconditionally.
pub async fn run() {
    let Some(every) = interval() else {
        debug!("no systemd watchdog configured");
        return;
    };
    debug!(?every, "watchdog started");
    let mut tick = tokio::time::interval(every);
    loop {
        tick.tick().await;
        ping();
    }
}
