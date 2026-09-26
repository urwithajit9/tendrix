//! Zone configuration and runtime state.

use alloc::borrow::ToOwned;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::ids::{ValveId, ZoneId};
use crate::time::{Secs, Ts, HOUR, MINUTE};

/// How much control the user hands to Tendrix for a zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Mode {
    /// Monitor only: notify when the zone needs water.
    Watch,
    /// Propose watering; run it after the user taps "approve".
    Ask,
    /// Water automatically within the zone's limits.
    Auto,
}

/// A daily time window (local time) in which watering may start.
/// `start_hour..end_hour`, end exclusive. Windows may wrap past midnight
/// (e.g. 22..4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct WateringWindow {
    pub start_hour: u8,
    pub end_hour: u8,
}

impl WateringWindow {
    #[must_use]
    pub const fn new(start_hour: u8, end_hour: u8) -> Self {
        Self {
            start_hour,
            end_hour,
        }
    }

    #[must_use]
    pub fn contains(&self, hour: u8) -> bool {
        if self.start_hour <= self.end_hour {
            (self.start_hour..self.end_hour).contains(&hour)
        } else {
            hour >= self.start_hour || hour < self.end_hour
        }
    }
}

/// User-facing configuration of one zone.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ZoneConfig {
    pub id: ZoneId,
    pub name: String,
    /// Almanac profile key, e.g. `"basil"`.
    pub profile_key: String,
    pub valve: ValveId,
    pub mode: Mode,
    /// Outdoor zones get rain skip; indoor zones ignore rain forecasts.
    pub outdoor: bool,
    /// Windows in which a watering cycle may *start*. Empty = any time.
    pub windows: Vec<WateringWindow>,
    /// Length of one watering pulse ("cycle and soak").
    pub pulse_s: Secs,
    /// Pause after each pulse so water spreads before the next reading counts.
    pub soak_s: Secs,
    /// Maximum total watering per local day.
    pub max_daily_s: Secs,
    /// A moisture reading older than this is treated as missing.
    pub stale_after_s: Secs,
    /// Skip starting a cycle if at least this much rain is forecast in 12 h.
    pub rain_skip_mm: f32,
    /// If the 24 h forecast max reaches this temperature, water earlier.
    pub heat_boost_at_c: f32,
    /// How many VWC points to raise the trigger level during a heat boost.
    pub heat_boost_pct: f32,
    /// Auto mode only: keep watering on a capped safe schedule while the
    /// sensor is stale (DEC-011). On by default.
    pub fallback: bool,
}

impl ZoneConfig {
    /// A zone with sensible defaults for a drip-irrigated container or bed.
    #[must_use]
    pub fn new(id: ZoneId, name: &str, profile_key: &str, valve: ValveId) -> Self {
        Self {
            id,
            name: name.to_owned(),
            profile_key: profile_key.to_owned(),
            valve,
            mode: Mode::Auto,
            outdoor: false,
            windows: Vec::new(),
            pulse_s: 4 * MINUTE,
            soak_s: 30 * MINUTE,
            max_daily_s: 30 * MINUTE,
            stale_after_s: 2 * HOUR,
            rain_skip_mm: 4.0,
            heat_boost_at_c: 30.0,
            heat_boost_pct: 5.0,
            fallback: true,
        }
    }

    /// Outdoor defaults: rain skip on, early-morning and evening windows.
    #[must_use]
    pub fn outdoor(mut self) -> Self {
        self.outdoor = true;
        self.windows = vec![WateringWindow::new(5, 9), WateringWindow::new(18, 21)];
        self
    }

    #[must_use]
    pub fn with_mode(mut self, mode: Mode) -> Self {
        self.mode = mode;
        self
    }

    #[must_use]
    pub fn in_window(&self, local_hour: u8) -> bool {
        self.windows.is_empty() || self.windows.iter().any(|w| w.contains(local_hour))
    }
}

/// The latest soil moisture reading for a zone.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct MoistureReading {
    /// Volumetric water content, %.
    pub pct: f32,
    pub at: Ts,
}

/// What Tendrix remembers about a zone between decisions.
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ZoneState {
    pub moisture: Option<MoistureReading>,
    /// A valve for this zone is currently open.
    pub watering_now: bool,
    /// When the last pulse finished.
    pub last_watering_end: Option<Ts>,
    /// A watering cycle is in progress (pulses continue until the target is reached).
    pub in_cycle: bool,
    /// Ask mode: the user approved the current proposal.
    pub approved: bool,
    /// Local day that `watered_today_s` refers to.
    pub day: i64,
    pub watered_today_s: Secs,
    /// When the last stale-sensor fallback pulse was started.
    pub last_fallback: Option<Ts>,
}

impl ZoneState {
    /// Watering time already used on `day` (zero if the counter is from another day).
    #[must_use]
    pub fn watered_on(&self, day: i64) -> Secs {
        if self.day == day {
            self.watered_today_s
        } else {
            0
        }
    }

    /// Adds watering time to the daily counter, resetting it on a new day.
    pub fn add_watering(&mut self, day: i64, secs: Secs) {
        if self.day != day {
            self.day = day;
            self.watered_today_s = 0;
        }
        self.watered_today_s = self.watered_today_s.saturating_add(secs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_handle_wraparound() {
        let w = WateringWindow::new(22, 4);
        assert!(w.contains(23));
        assert!(w.contains(0));
        assert!(w.contains(3));
        assert!(!w.contains(4));
        assert!(!w.contains(12));
        assert!(WateringWindow::new(5, 9).contains(5));
        assert!(!WateringWindow::new(5, 9).contains(9));
    }

    #[test]
    fn daily_counter_resets() {
        let mut s = ZoneState::default();
        s.add_watering(10, 60);
        s.add_watering(10, 60);
        assert_eq!(s.watered_on(10), 120);
        assert_eq!(s.watered_on(11), 0);
        s.add_watering(11, 30);
        assert_eq!(s.watered_on(11), 30);
    }
}
