//! # Cambium — the Tendrix rules and scheduling engine
//!
//! Cambium decides *what should happen* in the garden; Heartwood decides
//! *whether it is safe*. On every tick Cambium:
//!
//! 1. runs Seed's [`decide_watering`] for each zone,
//! 2. turns the decisions into [`Command`]s for Heartwood and
//!    [`Notification`]s for the user (deduplicated, so nobody gets spammed),
//! 3. keeps its view of each zone in sync from Heartwood's [`Action`]s.
//!
//! Cambium never talks to hardware. Like Seed and Heartwood it is a pure state
//! machine driven by the caller's clock, so the same code runs on the Grove Hub,
//! in Terrarium simulations, and in tests.

#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use tendrix_seed::decide::{decide_watering, Decision, HoldReason, WeatherOutlook, ZoneAlert};
use tendrix_seed::msg::{Action, Alarm, Command, CommandSource, RejectReason};
use tendrix_seed::time::{Secs, Ts, DAY, HOUR};

/// How long to wait for Heartwood to answer a command before re-evaluating.
pub const HEARTWOOD_REPLY_TIMEOUT_S: Secs = 60;
use tendrix_seed::{
    Almanac, Mode, MoistureReading, PlantProfile, ValveId, ZoneConfig, ZoneId, ZoneState,
};

/// Site-wide settings.
#[derive(Debug, Clone, PartialEq)]
pub struct SiteConfig {
    pub utc_offset_s: i32,
    /// Minimum time between repeats of the same notification for a zone.
    pub notify_repeat_s: Secs,
}

impl Default for SiteConfig {
    fn default() -> Self {
        Self {
            utc_offset_s: 0,
            notify_repeat_s: 6 * HOUR,
        }
    }
}

/// Something to tell the user (push notification, app inbox, Console log).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Notification {
    /// Watch mode: the zone needs water.
    ZoneDry {
        zone: ZoneId,
        pct: f32,
    },
    /// Ask mode: tap to approve watering.
    WateringSuggested {
        zone: ZoneId,
        duration_s: Secs,
        pct: f32,
    },
    NoReading {
        zone: ZoneId,
    },
    SensorStale {
        zone: ZoneId,
        last_seen: Ts,
    },
    Waterlogged {
        zone: ZoneId,
        pct: f32,
    },
    DailyLimitReached {
        zone: ZoneId,
        pct: f32,
    },
    /// Heartwood refused to water this zone for a reason the user can act on.
    WateringBlocked {
        zone: ZoneId,
        reason: RejectReason,
    },
    /// A safety alarm from Heartwood.
    Safety(Alarm),
    LockoutCleared,
    /// The zone's sensor is stale; Tendrix is watering on a capped safe
    /// schedule until it reports again (DEC-011).
    FallbackWatering {
        zone: ZoneId,
        last_seen: Ts,
    },
}

impl Notification {
    fn kind(&self) -> u8 {
        match self {
            Notification::ZoneDry { .. } => 0,
            Notification::WateringSuggested { .. } => 1,
            Notification::NoReading { .. } => 2,
            Notification::SensorStale { .. } => 3,
            Notification::Waterlogged { .. } => 4,
            Notification::DailyLimitReached { .. } => 5,
            Notification::WateringBlocked { .. } => 6,
            Notification::Safety(_) => 7,
            Notification::LockoutCleared => 8,
            Notification::FallbackWatering { .. } => 9,
        }
    }
}

/// Result of one [`Cambium::tick`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TickOutput {
    pub commands: Vec<Command>,
    pub notifications: Vec<Notification>,
    /// What each zone decided this tick (for logs, the app, and Terrarium).
    pub decisions: Vec<(ZoneId, Decision)>,
}

#[derive(Debug, Clone)]
struct Zone {
    cfg: ZoneConfig,
    state: ZoneState,
    /// A command was sent at this time and Heartwood has not answered yet.
    awaiting_heartwood: Option<Ts>,
    /// The pending command is a stale-sensor fallback pulse.
    pending_fallback: bool,
    last_notified: BTreeMap<u8, Ts>,
}

impl Zone {
    fn new(cfg: ZoneConfig) -> Self {
        Self {
            cfg,
            state: ZoneState::default(),
            awaiting_heartwood: None,
            pending_fallback: false,
            last_notified: BTreeMap::new(),
        }
    }
}

/// What one zone's config must satisfy on its own.
fn check_zone(almanac: &Almanac, z: &ZoneConfig) -> Result<(), String> {
    if almanac.get(&z.profile_key).is_none() {
        return Err(format!(
            "{}: unknown plant profile '{}'",
            z.id, z.profile_key
        ));
    }
    if z.pulse_s == 0 || z.max_daily_s == 0 {
        return Err(format!(
            "{}: pulse and daily limit must be above zero",
            z.id
        ));
    }
    Ok(())
}

/// The rules engine for one site.
#[derive(Debug, Clone)]
pub struct Cambium {
    site: SiteConfig,
    almanac: Almanac,
    zones: Vec<Zone>,
}

impl Cambium {
    /// Creates the engine after validating the zone setup.
    ///
    /// # Errors
    /// Unknown plant profiles, duplicate zone ids or valves, and zero pulse
    /// lengths are rejected with a description of the problem.
    pub fn new(site: SiteConfig, almanac: Almanac, zones: Vec<ZoneConfig>) -> Result<Self, String> {
        let mut seen_zones = BTreeSet::new();
        let mut seen_valves = BTreeSet::new();
        for z in &zones {
            check_zone(&almanac, z)?;
            if !seen_zones.insert(z.id) {
                return Err(format!("{}: duplicate zone id", z.id));
            }
            if !seen_valves.insert(z.valve) {
                return Err(format!(
                    "{}: {} is already used by another zone",
                    z.id, z.valve
                ));
            }
        }
        let zones = zones.into_iter().map(Zone::new).collect();
        Ok(Self {
            site,
            almanac,
            zones,
        })
    }

    /// Replaces a zone's configuration, or adds the zone, while running
    /// (HUB-023). Checked as [`Cambium::new`] checks it; a refused config
    /// changes nothing. The zone keeps its readings and today's usage, but
    /// an approval was given for the old settings and is withdrawn.
    ///
    /// # Errors
    /// The same problems [`Cambium::new`] rejects.
    pub fn set_zone_config(&mut self, cfg: ZoneConfig) -> Result<(), String> {
        check_zone(&self.almanac, &cfg)?;
        if self
            .zones
            .iter()
            .any(|z| z.cfg.valve == cfg.valve && z.cfg.id != cfg.id)
        {
            return Err(format!(
                "{}: {} is already used by another zone",
                cfg.id, cfg.valve
            ));
        }
        match self.zone_mut(cfg.id) {
            Some(z) => {
                z.cfg = cfg;
                z.state.approved = false;
            }
            None => self.zones.push(Zone::new(cfg)),
        }
        Ok(())
    }

    /// Uses a site's own version of a plant profile from now on (PRD-016).
    /// An approval was given for the old range, so the zones that grow this
    /// plant lose theirs, as in [`Cambium::set_zone_config`].
    ///
    /// # Errors
    /// A profile that fails `PlantProfile::validate` changes nothing.
    pub fn set_profile(&mut self, profile: PlantProfile) -> Result<(), String> {
        let key = profile.key.clone();
        self.almanac.upsert(profile)?;
        for z in self.zones.iter_mut().filter(|z| z.cfg.profile_key == key) {
            z.state.approved = false;
        }
        Ok(())
    }

    /// Records a soil moisture reading (VWC %) for a zone.
    pub fn record_moisture(&mut self, zone: ZoneId, pct: f32, at: Ts) {
        if let Some(z) = self.zone_mut(zone) {
            z.state.moisture = Some(MoistureReading { pct, at });
        }
    }

    /// Ask mode: the user approved watering for this zone. The approval lasts
    /// until the cycle finishes.
    pub fn approve(&mut self, zone: ZoneId) {
        if let Some(z) = self.zone_mut(zone) {
            z.state.approved = true;
        }
    }

    /// Changes a zone's mode (from the app).
    pub fn set_mode(&mut self, zone: ZoneId, mode: Mode) {
        if let Some(z) = self.zone_mut(zone) {
            z.cfg.mode = mode;
            z.state.approved = false;
        }
    }

    #[must_use]
    pub fn zone_state(&self, zone: ZoneId) -> Option<&ZoneState> {
        self.zones
            .iter()
            .find(|z| z.cfg.id == zone)
            .map(|z| &z.state)
    }

    pub fn zone_configs(&self) -> impl Iterator<Item = &ZoneConfig> {
        self.zones.iter().map(|z| &z.cfg)
    }

    /// Evaluates every zone.
    pub fn tick(&mut self, now: Ts, weather: &WeatherOutlook) -> TickOutput {
        let mut out = TickOutput::default();
        let offset = self.site.utc_offset_s;
        let repeat = self.site.notify_repeat_s;

        for z in &mut self.zones {
            let Some(profile) = self.almanac.get(&z.cfg.profile_key) else {
                continue;
            };
            // Wait for Heartwood's answer, but never forever: a lost message
            // must not freeze the zone.
            if z.awaiting_heartwood
                .is_some_and(|t| now.since(t) < HEARTWOOD_REPLY_TIMEOUT_S)
            {
                continue;
            }
            z.awaiting_heartwood = None;
            let decision = decide_watering(&z.cfg, profile, &z.state, weather, now, offset);
            out.decisions.push((z.cfg.id, decision));
            let id = z.cfg.id;

            match decision {
                Decision::Water {
                    duration_s,
                    fallback,
                    ..
                } => {
                    z.pending_fallback = fallback;
                    if fallback {
                        // A single safe pulse, not a cycle to target. It is
                        // recorded as done only once Heartwood opens the valve.
                        let last_seen = z.state.moisture.map_or(now, |m| m.at);
                        z.notify(
                            now,
                            repeat,
                            Notification::FallbackWatering {
                                zone: id,
                                last_seen,
                            },
                            &mut out,
                        );
                    } else {
                        z.state.in_cycle = true;
                    }
                    z.awaiting_heartwood = Some(now);
                    out.commands.push(Command::OpenValve {
                        valve: z.cfg.valve,
                        duration_s,
                        source: if z.cfg.mode == Mode::Auto {
                            CommandSource::Automation
                        } else {
                            CommandSource::User
                        },
                    });
                }
                Decision::Suggest { duration_s, pct } => {
                    z.notify(
                        now,
                        repeat,
                        Notification::WateringSuggested {
                            zone: id,
                            duration_s,
                            pct,
                        },
                        &mut out,
                    );
                }
                Decision::Notify { pct } => {
                    z.notify(
                        now,
                        repeat,
                        Notification::ZoneDry { zone: id, pct },
                        &mut out,
                    );
                }
                Decision::Hold { reason, alert } => {
                    if reason == HoldReason::MoistEnough {
                        // Cycle complete (or never needed).
                        z.state.in_cycle = false;
                        z.state.approved = false;
                    }
                    if let Some(alert) = alert {
                        let n = match alert {
                            ZoneAlert::NoReading => Notification::NoReading { zone: id },
                            // Auto zones with fallback get one combined
                            // message instead of "stale" plus "fallback".
                            ZoneAlert::SensorStale { last_seen }
                                if z.cfg.mode == Mode::Auto && z.cfg.fallback =>
                            {
                                Notification::FallbackWatering {
                                    zone: id,
                                    last_seen,
                                }
                            }
                            ZoneAlert::SensorStale { last_seen } => Notification::SensorStale {
                                zone: id,
                                last_seen,
                            },
                            ZoneAlert::Waterlogged { pct } => {
                                Notification::Waterlogged { zone: id, pct }
                            }
                            ZoneAlert::DailyLimitReached { pct } => {
                                Notification::DailyLimitReached { zone: id, pct }
                            }
                        };
                        z.notify(now, repeat, n, &mut out);
                    }
                }
            }
        }
        out
    }

    /// Updates Cambium's view from what Heartwood actually did. Returns
    /// notifications the user should see.
    pub fn on_action(&mut self, now: Ts, action: &Action) -> Vec<Notification> {
        let mut out = TickOutput::default();
        let day = now.local_day(self.site.utc_offset_s);
        let repeat = self.site.notify_repeat_s;

        match *action {
            Action::OpenValve { valve, .. } => {
                if let Some(z) = self.zone_by_valve(valve) {
                    z.state.watering_now = true;
                    z.awaiting_heartwood = None;
                    if core::mem::take(&mut z.pending_fallback) {
                        z.state.last_fallback = Some(now);
                    }
                }
            }
            Action::CloseValve { valve, ran_s, .. } => {
                if let Some(z) = self.zone_by_valve(valve) {
                    z.state.watering_now = false;
                    z.state.last_watering_end = Some(now);
                    z.state.add_watering(day, ran_s);
                    z.awaiting_heartwood = None;
                }
            }
            Action::Rejected {
                valve: Some(valve),
                reason,
            } => {
                if let Some(z) = self.zone_by_valve(valve) {
                    z.awaiting_heartwood = None;
                    z.pending_fallback = false;
                    // Busy: another zone is watering; retry next tick silently.
                    // Lockout: the alarm itself was already reported.
                    if !matches!(reason, RejectReason::Busy | RejectReason::Lockout) {
                        let id = z.cfg.id;
                        z.notify(
                            now,
                            repeat,
                            Notification::WateringBlocked { zone: id, reason },
                            &mut out,
                        );
                    }
                }
            }
            Action::Alarm(alarm) => out.notifications.push(Notification::Safety(alarm)),
            Action::LockoutCleared => out.notifications.push(Notification::LockoutCleared),
            Action::Rejected { valve: None, .. } | Action::SupplyOn | Action::SupplyOff => {}
        }
        out.notifications
    }

    fn zone_mut(&mut self, zone: ZoneId) -> Option<&mut Zone> {
        self.zones.iter_mut().find(|z| z.cfg.id == zone)
    }

    fn zone_by_valve(&mut self, valve: ValveId) -> Option<&mut Zone> {
        self.zones.iter_mut().find(|z| z.cfg.valve == valve)
    }
}

impl Zone {
    fn notify(&mut self, now: Ts, repeat: Secs, n: Notification, out: &mut TickOutput) {
        // An ongoing fallback is reported once a day: nothing to do but wait
        // for the sensor, so repeating it every few hours is just noise.
        let repeat = if matches!(n, Notification::FallbackWatering { .. }) {
            repeat.max(DAY)
        } else {
            repeat
        };
        let kind = n.kind();
        if self
            .last_notified
            .get(&kind)
            .is_some_and(|t| now.since(*t) < repeat)
        {
            return;
        }
        self.last_notified.insert(kind, now);
        out.notifications.push(n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tendrix_seed::msg::CloseReason;
    use tendrix_seed::time::MINUTE;

    const Z1: ZoneId = ZoneId(1);
    const Z2: ZoneId = ZoneId(2);
    const V1: ValveId = ValveId(1);
    const V2: ValveId = ValveId(2);

    fn engine(mode: Mode) -> Cambium {
        let zones = vec![
            ZoneConfig::new(Z1, "Herbs", "basil", V1).with_mode(mode),
            ZoneConfig::new(Z2, "Ferns", "boston_fern", V2).with_mode(mode),
        ];
        Cambium::new(SiteConfig::default(), Almanac::builtin(), zones).unwrap()
    }

    #[test]
    fn rejects_bad_setup() {
        let bad = vec![ZoneConfig::new(Z1, "x", "no_such_plant", V1)];
        assert!(Cambium::new(SiteConfig::default(), Almanac::builtin(), bad).is_err());
        let dup_valve = vec![
            ZoneConfig::new(Z1, "a", "basil", V1),
            ZoneConfig::new(Z2, "b", "basil", V1),
        ];
        assert!(Cambium::new(SiteConfig::default(), Almanac::builtin(), dup_valve).is_err());
    }

    fn first_pulse(c: &mut Cambium, zone: ZoneId, at: Ts) -> Secs {
        c.record_moisture(zone, 10.0, at);
        let out = c.tick(at, &WeatherOutlook::default());
        match out.commands.as_slice() {
            [Command::OpenValve { duration_s, .. }] => *duration_s,
            other => panic!("expected one open, got {other:?}"),
        }
    }

    // HUB-023: a config sent to the running hub is the one it decides with,
    // not only the one it loads after a restart.
    #[test]
    fn a_changed_zone_config_takes_effect_without_a_restart() {
        let mut c = engine(Mode::Auto);
        let mut cfg = c.zone_configs().find(|z| z.id == Z1).unwrap().clone();
        cfg.pulse_s += 60;
        c.set_zone_config(cfg.clone()).unwrap();
        assert_eq!(first_pulse(&mut c, Z1, Ts(HOUR)), cfg.pulse_s);
    }

    #[test]
    fn a_new_zone_can_be_added_while_running() {
        let mut c = engine(Mode::Auto);
        let z3 = ZoneConfig::new(ZoneId(3), "Aloe", "basil", ValveId(3)).with_mode(Mode::Auto);
        c.set_zone_config(z3.clone()).unwrap();
        assert_eq!(first_pulse(&mut c, ZoneId(3), Ts(HOUR)), z3.pulse_s);
    }

    // A config the engine would refuse at startup must not be half-applied
    // either: the old one keeps deciding.
    #[test]
    fn an_invalid_zone_config_is_refused_and_the_old_one_kept() {
        let mut c = engine(Mode::Auto);
        let before = c.zone_configs().find(|z| z.id == Z1).unwrap().clone();
        let mut zero = before.clone();
        zero.pulse_s = 0;
        let mut no_daily = before.clone();
        no_daily.max_daily_s = 0;
        let mut unknown = before.clone();
        unknown.profile_key = "no_such_plant".into();
        let mut taken = before.clone();
        taken.valve = V2;
        for bad in [zero, no_daily, unknown, taken] {
            assert!(c.set_zone_config(bad.clone()).is_err(), "accepted {bad:?}");
            assert_eq!(c.zone_configs().find(|z| z.id == Z1), Some(&before));
        }
    }

    #[test]
    fn a_zone_keeps_its_own_valve_when_reconfigured() {
        let mut c = engine(Mode::Auto);
        let mut cfg = c.zone_configs().find(|z| z.id == Z1).unwrap().clone();
        cfg.name = "Renamed".into();
        assert!(
            c.set_zone_config(cfg).is_ok(),
            "its own valve counted as taken"
        );
    }

    // An approval was given for the old settings; fail closed and ask again.
    #[test]
    fn a_config_change_withdraws_an_approval() {
        let mut c = engine(Mode::Ask);
        c.approve(Z1);
        let cfg = c.zone_configs().find(|z| z.id == Z1).unwrap().clone();
        c.set_zone_config(cfg).unwrap();
        assert!(!c.zone_state(Z1).unwrap().approved);
    }

    #[test]
    fn auto_mode_runs_a_full_cycle() {
        let mut c = engine(Mode::Auto);
        let w = WeatherOutlook::default();
        let t0 = Ts(HOUR);
        c.record_moisture(Z1, 25.0, t0);
        c.record_moisture(Z2, 50.0, t0);

        let out = c.tick(t0, &w);
        assert_eq!(out.commands.len(), 1, "only the dry zone waters");
        let Command::OpenValve {
            valve, duration_s, ..
        } = out.commands[0]
        else {
            panic!()
        };
        assert_eq!(valve, V1);

        // While Heartwood hasn't answered, no duplicate command...
        assert!(c.tick(t0 + 1, &w).commands.is_empty());
        // ...but a lost answer does not freeze the zone.
        assert_eq!(c.tick(t0 + HEARTWOOD_REPLY_TIMEOUT_S, &w).commands.len(), 1);

        c.on_action(
            t0 + 1,
            &Action::OpenValve {
                valve: V1,
                until: t0 + 1 + duration_s,
            },
        );
        assert!(c.zone_state(Z1).unwrap().watering_now);
        let end = t0 + 1 + duration_s;
        c.on_action(
            end,
            &Action::CloseValve {
                valve: V1,
                reason: CloseReason::Completed,
                ran_s: duration_s,
            },
        );

        // Moisture rose but is still under target (37.5): soak, then another pulse.
        c.record_moisture(Z1, 33.0, end + MINUTE);
        assert!(c.tick(end + MINUTE, &w).commands.is_empty(), "soaking");
        let after_soak = end + 31 * MINUTE;
        c.record_moisture(Z1, 33.0, after_soak);
        assert_eq!(c.tick(after_soak, &w).commands.len(), 1, "second pulse");
        c.on_action(
            after_soak,
            &Action::Rejected {
                valve: Some(V1),
                reason: RejectReason::Busy,
            },
        );

        // Target reached: cycle ends.
        c.record_moisture(Z1, 39.0, after_soak + HOUR);
        assert!(c.tick(after_soak + HOUR, &w).commands.is_empty());
        assert!(!c.zone_state(Z1).unwrap().in_cycle);
        assert_eq!(c.zone_state(Z1).unwrap().watered_on(0), duration_s);
    }

    #[test]
    fn ask_mode_waits_for_approval_and_does_not_spam() {
        let mut c = engine(Mode::Ask);
        let w = WeatherOutlook::default();
        c.record_moisture(Z1, 25.0, Ts(0));
        c.record_moisture(Z2, 50.0, Ts(0));

        let out = c.tick(Ts(0), &w);
        assert!(out.commands.is_empty());
        assert!(matches!(
            out.notifications[..],
            [Notification::WateringSuggested { zone: Z1, .. }]
        ));
        // Same suggestion is not repeated within the repeat window.
        assert!(c.tick(Ts(MINUTE), &w).notifications.is_empty());

        c.approve(Z1);
        assert_eq!(c.tick(Ts(2 * MINUTE), &w).commands.len(), 1);
    }

    #[test]
    fn watch_mode_only_notifies() {
        let mut c = engine(Mode::Watch);
        c.record_moisture(Z1, 25.0, Ts(0));
        c.record_moisture(Z2, 50.0, Ts(0));
        let out = c.tick(Ts(0), &WeatherOutlook::default());
        assert!(out.commands.is_empty());
        assert_eq!(
            out.notifications,
            vec![Notification::ZoneDry {
                zone: Z1,
                pct: 25.0
            }]
        );
    }

    #[test]
    fn missing_sensor_is_reported_once_per_window() {
        let mut c = engine(Mode::Auto);
        let w = WeatherOutlook::default();
        let n1 = c.tick(Ts(0), &w).notifications;
        assert_eq!(
            n1,
            vec![
                Notification::NoReading { zone: Z1 },
                Notification::NoReading { zone: Z2 }
            ]
        );
        assert!(c.tick(Ts(HOUR), &w).notifications.is_empty());
        assert_eq!(c.tick(Ts(7 * HOUR), &w).notifications.len(), 2);
    }

    #[test]
    fn heartwood_rejections_and_alarms_reach_the_user() {
        let mut c = engine(Mode::Auto);
        let busy = c.on_action(
            Ts(0),
            &Action::Rejected {
                valve: Some(V1),
                reason: RejectReason::Busy,
            },
        );
        assert!(busy.is_empty());
        let tank = c.on_action(
            Ts(0),
            &Action::Rejected {
                valve: Some(V1),
                reason: RejectReason::TankLow,
            },
        );
        assert_eq!(
            tank,
            vec![Notification::WateringBlocked {
                zone: Z1,
                reason: RejectReason::TankLow
            }]
        );
        let alarm = c.on_action(Ts(0), &Action::Alarm(Alarm::EngineSilent));
        assert_eq!(alarm, vec![Notification::Safety(Alarm::EngineSilent)]);
    }

    #[test]
    fn stale_sensor_fallback_waters_and_notifies_once() {
        let mut c = engine(Mode::Auto);
        let w = WeatherOutlook::default();
        c.record_moisture(Z1, 25.0, Ts(0));
        c.record_moisture(Z2, 50.0, Ts(0));
        let later = Ts(3 * HOUR); // readings now stale; zones have no windows
        let out = c.tick(later, &w);
        assert_eq!(
            out.commands.len(),
            2,
            "both stale zones get one fallback pulse"
        );
        assert_eq!(
            out.notifications
                .iter()
                .filter(|n| matches!(n, Notification::FallbackWatering { .. }))
                .count(),
            2
        );
        assert!(!c.zone_state(Z1).unwrap().in_cycle);

        // Zone 1 opens; zone 2 is rejected as Busy (only one valve at a time).
        c.on_action(
            later,
            &Action::OpenValve {
                valve: V1,
                until: later + 240,
            },
        );
        c.on_action(
            later,
            &Action::Rejected {
                valve: Some(V2),
                reason: RejectReason::Busy,
            },
        );
        assert_eq!(c.zone_state(Z1).unwrap().last_fallback, Some(later));
        assert_eq!(c.zone_state(Z2).unwrap().last_fallback, None);
        let end = later + 240;
        c.on_action(
            end,
            &Action::CloseValve {
                valve: V1,
                reason: CloseReason::Completed,
                ran_s: 240,
            },
        );

        // Zone 2 retries right away; zone 1 waits for the fallback interval.
        let retry = c.tick(end + 60, &w);
        assert_eq!(retry.commands.len(), 1);
        assert!(matches!(
            retry.commands[0],
            Command::OpenValve { valve: V2, .. }
        ));
        assert!(retry.notifications.is_empty(), "no repeat notification");
    }

    #[test]
    fn a_new_profile_withdraws_the_approval_given_for_the_old_one() {
        let mut c = engine(Mode::Ask);
        c.approve(ZoneId(1));
        let key = c.zone_configs().next().unwrap().profile_key.clone();
        let mut p = Almanac::builtin().get(&key).unwrap().clone();
        p.moisture_high += 1.0;
        c.set_profile(p).unwrap();
        assert!(!c.zone_state(ZoneId(1)).unwrap().approved);
    }
}
