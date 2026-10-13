//! Quiet hours (HUB-025, PRD-017).
//!
//! Routine notifications arriving between 22:00 and 07:00 are held and
//! delivered as one summary when the window ends. **Safety alarms are never
//! held.** The feature exists so a dry basil does not wake someone at 03:00;
//! the moment it also swallows a leak alarm it has turned a courtesy into a
//! hazard, which is why the check is on the notification's kind and not on any
//! configurable severity.
//!
//! Pure: the caller passes `now`, so the whole of a night can be tested in
//! microseconds.

use tendrix_cambium::Notification;
use tendrix_seed::time::Ts;

/// A daily window in local time. `end_hour` is exclusive and the window may
/// wrap past midnight, which the default one does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuietHours {
    pub start_hour: u8,
    pub end_hour: u8,
}

impl QuietHours {
    /// PRD-017's default: 22:00 to 07:00.
    #[must_use]
    pub const fn default_hours() -> Self {
        Self {
            start_hour: 22,
            end_hour: 7,
        }
    }

    /// No quiet hours at all.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            start_hour: 0,
            end_hour: 0,
        }
    }

    #[must_use]
    pub const fn is_enabled(&self) -> bool {
        self.start_hour != self.end_hour
    }

    #[must_use]
    pub fn contains(&self, local_hour: u8) -> bool {
        if !self.is_enabled() {
            return false;
        }
        if self.start_hour <= self.end_hour {
            (self.start_hour..self.end_hour).contains(&local_hour)
        } else {
            local_hour >= self.start_hour || local_hour < self.end_hour
        }
    }
}

impl Default for QuietHours {
    fn default() -> Self {
        Self::default_hours()
    }
}

/// What to send.
#[derive(Debug, Clone, PartialEq)]
pub enum Delivery {
    /// Send this now.
    Now(Notification),
    /// Everything that was held overnight, as one message.
    Summary(Vec<Notification>),
}

/// Holds routine notifications through the night.
#[derive(Debug, Clone)]
pub struct NotificationQueue {
    quiet: QuietHours,
    utc_offset_s: i32,
    held: Vec<Notification>,
}

impl NotificationQueue {
    /// A summary longer than this is not a summary, and an unbounded list lets
    /// a noisy night exhaust memory. Oldest are dropped first.
    pub const MAX_HELD: usize = 50;

    #[must_use]
    pub fn new(quiet: QuietHours, utc_offset_s: i32) -> Self {
        Self {
            quiet,
            utc_offset_s,
            held: Vec::new(),
        }
    }

    fn quiet_now(&self, now: Ts) -> bool {
        self.quiet.contains(now.local_hour(self.utc_offset_s))
    }

    /// Offers a notification. Returns what should be sent immediately.
    #[must_use]
    pub fn offer(&mut self, now: Ts, n: Notification) -> Vec<Delivery> {
        // Safety first, in both senses: an alarm goes out whatever the hour.
        if !self.quiet_now(now) || is_safety(&n) {
            return vec![Delivery::Now(n)];
        }
        if self.held.len() >= Self::MAX_HELD {
            // Drop the oldest: the newest state of the garden is the useful one.
            self.held.remove(0);
        }
        self.held.push(n);
        Vec::new()
    }

    /// Call on every tick. Releases the summary once quiet hours are over.
    ///
    /// The condition is "not quiet and holding something", not "the moment the
    /// window ended". Watching for the transition looks tidier but is fragile:
    /// Cambium's tick delivers its own fresh notifications *before* polling, so
    /// anything that recorded the current hour on the way through would erase
    /// the transition before it was noticed, and the summary would never be
    /// sent. Asking a question about the present state cannot be raced that way.
    #[must_use]
    pub fn poll(&mut self, now: Ts) -> Vec<Delivery> {
        if self.quiet_now(now) || self.held.is_empty() {
            return Vec::new();
        }
        vec![Delivery::Summary(core::mem::take(&mut self.held))]
    }

    /// How many are waiting, for diagnostics.
    #[must_use]
    pub fn held(&self) -> usize {
        self.held.len()
    }
}

/// Whether a notification must never be held.
///
/// Matching on the variant rather than a severity field is deliberate: a new
/// alarm kind should be loud by default, and someone adding one should have to
/// think about it here rather than forget a flag.
fn is_safety(n: &Notification) -> bool {
    matches!(n, Notification::Safety(_))
}
