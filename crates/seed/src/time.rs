//! Time primitives.
//!
//! Tendrix components never read a clock directly. The caller passes `now`,
//! which keeps every decision reproducible.

use core::fmt;
use core::ops::{Add, Sub};

/// A duration in whole seconds.
pub type Secs = u64;

pub const MINUTE: Secs = 60;
pub const HOUR: Secs = 60 * MINUTE;
pub const DAY: Secs = 24 * HOUR;

/// A point in time: seconds since the Unix epoch (UTC).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Ts(pub u64);

impl Ts {
    /// Seconds elapsed since `earlier`, or zero if `earlier` is in the future.
    #[must_use]
    pub fn since(self, earlier: Ts) -> Secs {
        self.0.saturating_sub(earlier.0)
    }

    /// Local hour of day (0–23) for a site with the given UTC offset.
    #[must_use]
    pub fn local_hour(self, utc_offset_s: i32) -> u8 {
        let local = self.local_seconds(utc_offset_s);
        // Result is always < 24, so the narrowing cast cannot truncate.
        u8::try_from((local.rem_euclid(DAY as i64)) / HOUR as i64).unwrap_or(0)
    }

    /// Local calendar day number (days since the epoch, in local time).
    /// Used for "per day" budgets that must reset at local midnight.
    #[must_use]
    pub fn local_day(self, utc_offset_s: i32) -> i64 {
        self.local_seconds(utc_offset_s).div_euclid(DAY as i64)
    }

    fn local_seconds(self, utc_offset_s: i32) -> i64 {
        i64::try_from(self.0).unwrap_or(i64::MAX) + i64::from(utc_offset_s)
    }
}

impl Add<Secs> for Ts {
    type Output = Ts;
    fn add(self, rhs: Secs) -> Ts {
        Ts(self.0.saturating_add(rhs))
    }
}

impl Sub<Secs> for Ts {
    type Output = Ts;
    fn sub(self, rhs: Secs) -> Ts {
        Ts(self.0.saturating_sub(rhs))
    }
}

impl fmt::Display for Ts {
    /// Formats as `d<day> hh:mm` relative to the epoch (UTC). Good enough for
    /// logs and simulation output; real UIs format with the site's time zone.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let d = self.0 / DAY;
        let h = (self.0 % DAY) / HOUR;
        let m = (self.0 % HOUR) / MINUTE;
        write!(f, "d{d} {h:02}:{m:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_hour_applies_offset() {
        // 00:30 UTC is 09:30 in Tokyo (UTC+9).
        let t = Ts(30 * MINUTE);
        assert_eq!(t.local_hour(0), 0);
        assert_eq!(t.local_hour(9 * 3600), 9);
        // Negative offsets wrap to the previous day.
        assert_eq!(t.local_hour(-5 * 3600), 19);
        assert_eq!(t.local_day(-5 * 3600), -1);
    }

    #[test]
    fn since_saturates() {
        assert_eq!(Ts(10).since(Ts(20)), 0);
        assert_eq!(Ts(20).since(Ts(10)), 10);
    }
}
