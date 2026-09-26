//! The watering decision: given a zone, its plant profile, what we know about it
//! and the weather outlook, should it be watered now?
//!
//! This is a pure function. Cambium calls it on every tick; the app calls the
//! same code (via bindings) to preview what a rule change would do.
//!
//! ## Watering strategy: cycle and soak
//! A cycle starts when moisture drops below the *trigger* (the profile's low
//! end, raised during heatwaves). Tendrix then waters in short pulses with a
//! soak pause between them, re-reading the sensor each time, until moisture
//! reaches the profile's *target* (mid-range). Short pulses avoid run-off in
//! containers and let the sensor see the real effect of each pulse, so no
//! per-zone flow calibration is needed.
//!
//! ## Stale-sensor fallback (DEC-011)
//! A zone in **Auto** mode whose sensor has stopped reporting (but reported at
//! least once) does not simply wait: it waters one pulse inside a watering
//! window, no more often than every [`FALLBACK_MIN_INTERVAL_S`], and never more
//! than half of its daily budget in total that day. This keeps plants alive
//! through a sensor outage in a heatwave with little risk of overwatering.
//! Watch and Ask zones only notify.

use crate::almanac::PlantProfile;
use crate::time::{Secs, Ts};
use crate::zone::{Mode, ZoneConfig, ZoneState};

/// Moisture this far above the profile's high end is flagged as waterlogged.
pub const WATERLOGGED_MARGIN: f32 = 15.0;
/// Moisture this far below the profile's low end is critical: water even
/// outside windows or when rain is forecast (the plant may not survive waiting).
pub const CRITICAL_MARGIN: f32 = 10.0;
/// Waiting for forecast rain is allowed only while moisture is at most this
/// far below the profile's low end. Forecasts can be wrong repeatedly; this
/// bounds how dry a plant gets while waiting (found in Terrarium
/// `forecast-wrong`: 79 h of dry stress without the bound, 4 h at 5 points,
/// 0 h at 3 points).
pub const RAIN_SKIP_MAX_DEFICIT: f32 = 3.0;
/// Minimum time between two fallback pulses for a zone with a stale sensor.
/// Six hours allows at most one pulse per default window (05–09, 18–21).
pub const FALLBACK_MIN_INTERVAL_S: Secs = 6 * crate::time::HOUR;

/// Weather information relevant to watering.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct WeatherOutlook {
    /// Forecast rain in the next 12 hours (mm).
    pub rain_next_12h_mm: f32,
    /// Forecast maximum air temperature in the next 24 hours (°C).
    pub max_temp_next_24h_c: Option<f32>,
}

/// Why no watering happens right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum HoldReason {
    MoistEnough,
    WateringNow,
    Soaking,
    NoReading,
    DailyLimit,
    RainExpected,
    OutsideWindow,
}

/// Something about the zone the user should know.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ZoneAlert {
    NoReading,
    SensorStale { last_seen: Ts },
    Waterlogged { pct: f32 },
    DailyLimitReached { pct: f32 },
}

/// The outcome of [`decide_watering`].
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Decision {
    Hold {
        reason: HoldReason,
        alert: Option<ZoneAlert>,
    },
    /// Auto mode (or approved Ask): open the zone valve for `duration_s`.
    Water {
        duration_s: Secs,
        /// Latest moisture reading (for a fallback pulse: the last one seen).
        pct: f32,
        /// Critically dry: windows and rain skip were overridden.
        emergency: bool,
        /// Stale-sensor fallback pulse (DEC-011), not a normal cycle.
        fallback: bool,
    },
    /// Ask mode: propose watering; waits for user approval.
    Suggest { duration_s: Secs, pct: f32 },
    /// Watch mode: tell the user the zone is dry.
    Notify { pct: f32 },
}

impl Decision {
    fn hold(reason: HoldReason) -> Self {
        Decision::Hold {
            reason,
            alert: None,
        }
    }
}

/// Decides whether a zone should be watered at `now`.
#[must_use]
pub fn decide_watering(
    zone: &ZoneConfig,
    profile: &PlantProfile,
    state: &ZoneState,
    weather: &WeatherOutlook,
    now: Ts,
    utc_offset_s: i32,
) -> Decision {
    if state.watering_now {
        return Decision::hold(HoldReason::WateringNow);
    }

    // 1. We need a fresh reading. Without one, never water blind.
    let Some(reading) = state.moisture else {
        return Decision::Hold {
            reason: HoldReason::NoReading,
            alert: Some(ZoneAlert::NoReading),
        };
    };
    if now.since(reading.at) > zone.stale_after_s {
        return stale_fallback(
            zone,
            state,
            weather,
            now,
            utc_offset_s,
            reading.pct,
            reading.at,
        );
    }
    let pct = reading.pct;

    // 2. Too wet?
    if pct > profile.moisture_high + WATERLOGGED_MARGIN {
        return Decision::Hold {
            reason: HoldReason::MoistEnough,
            alert: Some(ZoneAlert::Waterlogged { pct }),
        };
    }

    // 3. Wet enough? Inside a cycle we keep going until the target;
    //    otherwise we only start below the trigger.
    let heat_boost = weather
        .max_temp_next_24h_c
        .is_some_and(|t| t >= zone.heat_boost_at_c);
    let trigger = profile.moisture_low + if heat_boost { zone.heat_boost_pct } else { 0.0 };
    let threshold = if state.in_cycle {
        profile.moisture_target().max(trigger)
    } else {
        trigger
    };
    if pct >= threshold {
        return Decision::hold(HoldReason::MoistEnough);
    }

    // 4. Let the last pulse soak in before judging again.
    if state
        .last_watering_end
        .is_some_and(|end| now.since(end) < zone.soak_s)
    {
        return Decision::hold(HoldReason::Soaking);
    }

    // 5. Daily budget.
    let day = now.local_day(utc_offset_s);
    let remaining = zone.max_daily_s.saturating_sub(state.watered_on(day));
    if remaining == 0 {
        return Decision::Hold {
            reason: HoldReason::DailyLimit,
            alert: Some(ZoneAlert::DailyLimitReached { pct }),
        };
    }

    // 6. Rain and time windows only gate the *start* of a cycle, and never
    //    when the plant is critically dry.
    let critical = pct < profile.moisture_low - CRITICAL_MARGIN;
    if !state.in_cycle && !critical {
        let can_wait_for_rain = pct >= profile.moisture_low - RAIN_SKIP_MAX_DEFICIT;
        if zone.outdoor && weather.rain_next_12h_mm >= zone.rain_skip_mm && can_wait_for_rain {
            return Decision::hold(HoldReason::RainExpected);
        }
        if !zone.in_window(now.local_hour(utc_offset_s)) {
            return Decision::hold(HoldReason::OutsideWindow);
        }
    }

    let duration_s = zone.pulse_s.min(remaining);
    match zone.mode {
        Mode::Auto => Decision::Water {
            duration_s,
            pct,
            emergency: critical,
            fallback: false,
        },
        Mode::Ask if state.approved => Decision::Water {
            fallback: false,
            duration_s,
            pct,
            emergency: critical,
        },
        Mode::Ask => Decision::Suggest { duration_s, pct },
        Mode::Watch => Decision::Notify { pct },
    }
}

/// The decision for a zone whose last reading is stale (DEC-011).
fn stale_fallback(
    zone: &ZoneConfig,
    state: &ZoneState,
    weather: &WeatherOutlook,
    now: Ts,
    utc_offset_s: i32,
    last_pct: f32,
    last_seen: Ts,
) -> Decision {
    let hold = Decision::Hold {
        reason: HoldReason::NoReading,
        alert: Some(ZoneAlert::SensorStale { last_seen }),
    };
    if zone.mode != Mode::Auto || !zone.fallback {
        return hold;
    }
    if !zone.in_window(now.local_hour(utc_offset_s)) {
        return hold;
    }
    if zone.outdoor && weather.rain_next_12h_mm >= zone.rain_skip_mm {
        return hold;
    }
    if state
        .last_fallback
        .is_some_and(|t| now.since(t) < FALLBACK_MIN_INTERVAL_S)
    {
        return hold;
    }
    let day = now.local_day(utc_offset_s);
    let cap = zone.max_daily_s / 2;
    let remaining = cap.saturating_sub(state.watered_on(day));
    let duration_s = zone.pulse_s.min(remaining);
    if duration_s == 0 {
        return hold;
    }
    Decision::Water {
        duration_s,
        pct: last_pct,
        emergency: false,
        fallback: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::almanac::Almanac;
    use crate::ids::{ValveId, ZoneId};
    use crate::time::{HOUR, MINUTE};
    use crate::zone::MoistureReading;

    const SEVEN_AM: Ts = Ts(7 * HOUR);
    const NOON: Ts = Ts(12 * HOUR);

    fn basil_zone() -> (ZoneConfig, PlantProfile) {
        let zone = ZoneConfig::new(ZoneId(1), "Balcony herbs", "basil", ValveId(1)).outdoor();
        let profile = Almanac::builtin().get("basil").unwrap().clone();
        (zone, profile)
    }

    fn state_with(pct: f32, at: Ts) -> ZoneState {
        ZoneState {
            moisture: Some(MoistureReading { pct, at }),
            ..ZoneState::default()
        }
    }

    fn decide(
        z: &ZoneConfig,
        p: &PlantProfile,
        s: &ZoneState,
        w: &WeatherOutlook,
        now: Ts,
    ) -> Decision {
        decide_watering(z, p, s, w, now, 0)
    }

    #[test]
    fn dry_zone_in_window_is_watered() {
        let (z, p) = basil_zone();
        let d = decide(
            &z,
            &p,
            &state_with(25.0, SEVEN_AM),
            &WeatherOutlook::default(),
            SEVEN_AM,
        );
        assert_eq!(
            d,
            Decision::Water {
                duration_s: z.pulse_s,
                pct: 25.0,
                emergency: false,
                fallback: false
            }
        );
    }

    #[test]
    fn never_waters_without_a_fresh_reading() {
        let (z, p) = basil_zone();
        let w = WeatherOutlook::default();
        let none = decide(&z, &p, &ZoneState::default(), &w, SEVEN_AM);
        assert!(matches!(
            none,
            Decision::Hold {
                reason: HoldReason::NoReading,
                ..
            }
        ));

        let old = state_with(10.0, Ts(0));
        let now = Ts(0) + z.stale_after_s + 1;
        let stale = decide(&z, &p, &old, &w, now);
        assert!(matches!(
            stale,
            Decision::Hold {
                reason: HoldReason::NoReading,
                alert: Some(ZoneAlert::SensorStale { .. })
            }
        ));
    }

    #[test]
    fn moist_zone_holds_and_waterlogged_alerts() {
        let (z, p) = basil_zone();
        let w = WeatherOutlook::default();
        assert_eq!(
            decide(&z, &p, &state_with(40.0, SEVEN_AM), &w, SEVEN_AM),
            Decision::Hold {
                reason: HoldReason::MoistEnough,
                alert: None
            }
        );
        assert!(matches!(
            decide(&z, &p, &state_with(70.0, SEVEN_AM), &w, SEVEN_AM),
            Decision::Hold {
                alert: Some(ZoneAlert::Waterlogged { .. }),
                ..
            }
        ));
    }

    #[test]
    fn outside_window_waits_unless_critical() {
        let (z, p) = basil_zone();
        let w = WeatherOutlook::default();
        assert_eq!(
            decide(&z, &p, &state_with(25.0, NOON), &w, NOON),
            Decision::Hold {
                reason: HoldReason::OutsideWindow,
                alert: None
            }
        );
        // 15 % is more than CRITICAL_MARGIN below basil's low end (30 %).
        assert!(matches!(
            decide(&z, &p, &state_with(15.0, NOON), &w, NOON),
            Decision::Water {
                emergency: true,
                ..
            }
        ));
    }

    #[test]
    fn rain_forecast_skips_outdoor_but_not_indoor() {
        let (mut z, p) = basil_zone();
        let rain = WeatherOutlook {
            rain_next_12h_mm: 8.0,
            max_temp_next_24h_c: None,
        };
        let s = state_with(28.0, SEVEN_AM);
        assert_eq!(
            decide(&z, &p, &s, &rain, SEVEN_AM),
            Decision::Hold {
                reason: HoldReason::RainExpected,
                alert: None
            }
        );
        z.outdoor = false;
        assert!(matches!(
            decide(&z, &p, &s, &rain, SEVEN_AM),
            Decision::Water { .. }
        ));
    }

    #[test]
    fn heatwave_raises_trigger() {
        let (z, p) = basil_zone();
        let s = state_with(32.0, SEVEN_AM); // above low (30) but below low + boost (35)
        let mild = WeatherOutlook {
            rain_next_12h_mm: 0.0,
            max_temp_next_24h_c: Some(25.0),
        };
        let hot = WeatherOutlook {
            rain_next_12h_mm: 0.0,
            max_temp_next_24h_c: Some(34.0),
        };
        assert!(matches!(
            decide(&z, &p, &s, &mild, SEVEN_AM),
            Decision::Hold { .. }
        ));
        assert!(matches!(
            decide(&z, &p, &s, &hot, SEVEN_AM),
            Decision::Water { .. }
        ));
    }

    #[test]
    fn cycle_continues_to_target_after_soak() {
        let (z, p) = basil_zone();
        let w = WeatherOutlook::default();
        let mut s = state_with(33.0, SEVEN_AM); // above low, below target (37.5)
        s.in_cycle = true;
        s.last_watering_end = Some(SEVEN_AM - 10 * MINUTE);
        assert_eq!(
            decide(&z, &p, &s, &w, SEVEN_AM),
            Decision::Hold {
                reason: HoldReason::Soaking,
                alert: None
            }
        );
        s.last_watering_end = Some(SEVEN_AM - z.soak_s);
        assert!(matches!(
            decide(&z, &p, &s, &w, SEVEN_AM),
            Decision::Water { .. }
        ));
        // Without an active cycle the same moisture is fine.
        s.in_cycle = false;
        assert!(matches!(
            decide(&z, &p, &s, &w, SEVEN_AM),
            Decision::Hold { .. }
        ));
    }

    #[test]
    fn daily_budget_is_respected() {
        let (z, p) = basil_zone();
        let w = WeatherOutlook::default();
        let mut s = state_with(25.0, SEVEN_AM);
        s.add_watering(0, z.max_daily_s - 60);
        assert_eq!(
            decide(&z, &p, &s, &w, SEVEN_AM),
            Decision::Water {
                duration_s: 60,
                pct: 25.0,
                emergency: false,
                fallback: false
            }
        );
        s.add_watering(0, 60);
        assert!(matches!(
            decide(&z, &p, &s, &w, SEVEN_AM),
            Decision::Hold {
                reason: HoldReason::DailyLimit,
                ..
            }
        ));
    }

    #[test]
    fn modes_change_the_outcome() {
        let (z, p) = basil_zone();
        let w = WeatherOutlook::default();
        let mut s = state_with(25.0, SEVEN_AM);
        let watch = z.clone().with_mode(Mode::Watch);
        let ask = z.clone().with_mode(Mode::Ask);
        assert_eq!(
            decide(&watch, &p, &s, &w, SEVEN_AM),
            Decision::Notify { pct: 25.0 }
        );
        assert!(matches!(
            decide(&ask, &p, &s, &w, SEVEN_AM),
            Decision::Suggest { .. }
        ));
        s.approved = true;
        assert!(matches!(
            decide(&ask, &p, &s, &w, SEVEN_AM),
            Decision::Water { .. }
        ));
    }

    // ---- stale-sensor fallback (DEC-011) -------------------------------------

    fn stale_at(now: Ts) -> ZoneState {
        // Last reading 3 h before `now`: stale (default stale_after is 2 h).
        state_with(20.0, now - 3 * HOUR)
    }

    fn is_fallback(d: Decision) -> bool {
        matches!(d, Decision::Water { fallback: true, .. })
    }

    #[test]
    fn stale_sensor_in_auto_waters_one_capped_pulse_in_window() {
        let (z, p) = basil_zone();
        let w = WeatherOutlook::default();
        let d = decide(&z, &p, &stale_at(SEVEN_AM), &w, SEVEN_AM);
        assert_eq!(
            d,
            Decision::Water {
                duration_s: z.pulse_s,
                pct: 20.0,
                emergency: false,
                fallback: true
            }
        );
        // Outside a window: hold with the stale alert.
        assert!(matches!(
            decide(&z, &p, &stale_at(NOON), &w, NOON),
            Decision::Hold {
                reason: HoldReason::NoReading,
                alert: Some(ZoneAlert::SensorStale { .. })
            }
        ));
    }

    #[test]
    fn fallback_is_spaced_out() {
        let (z, p) = basil_zone();
        let w = WeatherOutlook::default();
        let mut s = stale_at(SEVEN_AM);
        s.last_fallback = Some(SEVEN_AM - HOUR);
        assert!(!is_fallback(decide(&z, &p, &s, &w, SEVEN_AM)));
        // Evening window, more than FALLBACK_MIN_INTERVAL_S later: allowed again.
        let evening = Ts(19 * HOUR);
        let mut s = stale_at(evening);
        s.last_fallback = Some(SEVEN_AM - HOUR);
        assert!(is_fallback(decide(&z, &p, &s, &w, evening)));
    }

    #[test]
    fn fallback_never_exceeds_half_the_daily_budget() {
        let (z, p) = basil_zone();
        let w = WeatherOutlook::default();
        let half = z.max_daily_s / 2;
        let mut s = stale_at(SEVEN_AM);
        s.add_watering(0, half - 60);
        assert_eq!(
            decide(&z, &p, &s, &w, SEVEN_AM),
            Decision::Water {
                duration_s: 60,
                pct: 20.0,
                emergency: false,
                fallback: true
            }
        );
        s.add_watering(0, 60);
        assert!(!is_fallback(decide(&z, &p, &s, &w, SEVEN_AM)));
    }

    #[test]
    fn fallback_only_in_auto_and_only_when_enabled() {
        let (z, p) = basil_zone();
        let w = WeatherOutlook::default();
        let s = stale_at(SEVEN_AM);
        for mode in [Mode::Watch, Mode::Ask] {
            let zm = z.clone().with_mode(mode);
            assert!(!is_fallback(decide(&zm, &p, &s, &w, SEVEN_AM)), "{mode:?}");
        }
        let mut off = z.clone();
        off.fallback = false;
        assert!(!is_fallback(decide(&off, &p, &s, &w, SEVEN_AM)));
        // Never without any past reading.
        assert!(!is_fallback(decide(
            &z,
            &p,
            &ZoneState::default(),
            &w,
            SEVEN_AM
        )));
    }

    #[test]
    fn fallback_respects_rain_skip_outdoors() {
        let (z, p) = basil_zone();
        let rain = WeatherOutlook {
            rain_next_12h_mm: 10.0,
            max_temp_next_24h_c: None,
        };
        assert!(!is_fallback(decide(
            &z,
            &p,
            &stale_at(SEVEN_AM),
            &rain,
            SEVEN_AM
        )));
    }

    #[test]
    fn rain_skip_does_not_let_plants_get_too_dry() {
        let (z, p) = basil_zone();
        let rain = WeatherOutlook {
            rain_next_12h_mm: 8.0,
            max_temp_next_24h_c: None,
        };
        // 28 %: 2 points below basil's low end — waiting for rain is fine.
        assert!(matches!(
            decide(&z, &p, &state_with(28.0, SEVEN_AM), &rain, SEVEN_AM),
            Decision::Hold {
                reason: HoldReason::RainExpected,
                ..
            }
        ));
        // 26 %: more than RAIN_SKIP_MAX_DEFICIT below — water despite the forecast.
        assert!(matches!(
            decide(&z, &p, &state_with(26.0, SEVEN_AM), &rain, SEVEN_AM),
            Decision::Water {
                emergency: false,
                ..
            }
        ));
    }
}
