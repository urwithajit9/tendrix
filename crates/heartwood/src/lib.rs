//! # Heartwood — the Tendrix safety supervisor
//!
//! Heartwood has the final say over every valve and the water supply. Cambium
//! (the rules engine), the app, and schedules can only *ask*; Heartwood decides.
//! It runs as its own process with a hardware watchdog, so a crash or bug in
//! Cambium can never leave water running.
//!
//! ## Guarantees
//! These are enforced after every event and checked by the randomized
//! invariant tests at the bottom of this file:
//!
//! 1. **Bounded run time** — no valve stays open longer than `max_run_s`.
//! 2. **Daily budget** — no valve exceeds `max_daily_s` per local day.
//! 3. **Supply capacity** — at most `max_concurrent` zone valves are open.
//! 4. **Leak lockout** — a wet leak sensor closes everything, and nothing opens
//!    again until every leak sensor is dry *and* the user resets the lockout.
//! 5. **Unexpected flow** — water flowing with every valve closed (stuck valve,
//!    burst line) shuts the supply and locks out.
//! 6. **No flow** — valves open but no water moving (supply off, clogged
//!    filter) closes the valves, raises an alarm, and marks the valves faulted
//!    until the user confirms the fix (no alarm storm from retries).
//!
//! Flow thresholds scale with each zone's *expected* flow when it is known
//! (`expected_lpm`, set at install time from the emitter count), because home
//! drip zones can run below 0.1 L/min.
//! 7. **Dry-run protection** — pump-fed sites never run without a recent tank
//!    reading above the minimum.
//! 8. **Frost guard** — no watering below the configured air temperature.
//! 9. **Engine watchdog** — if Cambium goes silent, open valves are closed.
//! 10. **Supply ordering** — the supply turns on before the first valve opens
//!     and off after the last one closes.
//! 12. **Restart safety** — [`Heartwood::snapshot`] / [`Heartwood::restore`]
//!     carry lockouts, valve faults and daily usage across restarts; a valve
//!     that was open is charged and reported closed. If the saved state is
//!     lost, [`Heartwood::start_locked`] starts in a `StateLost` lockout.
//! 13. **Leak sensing required** — if every configured Guard misses its
//!     heartbeats, new watering is refused.
//! 14. **Unreachable Stems** — a valve whose Stem stops answering is closed for
//!     accounting (its lease closes it physically) and refused until reachable.
//!
//! 11. **Close verification** — with a master valve and flow meter, after a
//!     normal close the master stays open for up to `close_verify_s` to confirm
//!     the flow stops. If it doesn't, a zone valve is stuck open: Heartwood
//!     raises `UnexpectedFlow`, locks out, and shuts the master. Safety closes
//!     (leak, frost, …) shut the supply immediately.
//!
//! Heartwood is a pure state machine: `handle(now, event) -> actions`. It never
//! reads a clock or touches hardware, which makes every rule testable.

#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec;
use alloc::vec::Vec;

use tendrix_seed::msg::{Action, Alarm, CloseReason, Command, RejectReason};
use tendrix_seed::time::{Secs, Ts, HOUR, MINUTE};
use tendrix_seed::{SensorId, ValveId};

/// With a frost guard, an air temperature older than this counts as unknown.
pub const AIR_TEMP_STALE_S: Secs = HOUR;

/// How water reaches the zone valves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Supply {
    /// Mains water. `master_valve` is recommended: it lets Heartwood stop a
    /// stuck zone valve or a burst line.
    Mains { has_master_valve: bool },
    /// A pump drawing from a tank (indoor setups, rainwater barrels).
    Pump,
}

/// Safety limits for one site. Values are *limits*, not targets: Cambium's
/// per-zone settings must stay inside them.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Config {
    pub valves: Vec<ValveId>,
    pub supply: Supply,
    pub has_flow_meter: bool,
    pub utc_offset_s: i32,
    /// Longest a valve may stay open in one go.
    pub max_run_s: Secs,
    /// Longest a valve may be open in total per local day.
    pub max_daily_s: Secs,
    /// Maximum zone valves open together (limited by water pressure / pump).
    pub max_concurrent: usize,
    /// Close everything if Cambium is silent for this long while water runs.
    pub engine_timeout_s: Secs,
    /// Flow above this with every valve closed is unexpected (L/min). Lowered
    /// automatically to half the smallest expected zone flow.
    pub unexpected_flow_lpm: f32,
    /// Flow below this with valves open means no water is arriving (L/min).
    /// Used only when a valve's expected flow is unknown.
    pub no_flow_lpm: f32,
    /// Expected flow per zone valve (L/min), from the installed emitters.
    pub expected_lpm: BTreeMap<ValveId, f32>,
    /// Smallest flow the meter can measure reliably (L/min). Flow checks are
    /// skipped for zones below it.
    pub meter_min_lpm: f32,
    /// How long a flow condition must persist before it counts. Covers pipes
    /// draining after a close and filling after an open.
    pub flow_grace_s: Secs,
    /// After a normal close, keep the master valve open this long to confirm
    /// the flow stops (detects stuck zone valves). Mains + master + flow meter only.
    pub close_verify_s: Secs,
    /// Pump sites: minimum tank level to run (%).
    pub tank_min_pct: f32,
    /// Pump sites: a tank reading older than this is treated as unknown.
    pub tank_stale_s: Secs,
    /// No watering below this air temperature (°C). `None` disables the guard.
    pub frost_guard_c: Option<f32>,
    /// The site's leak sensors (Guards). Empty = leak sensing not required.
    pub guards: Vec<SensorId>,
    /// A Guard not heard from for this long is offline (3 missed hourly
    /// heartbeats plus margin).
    pub guard_timeout_s: Secs,
}

impl Config {
    /// Conservative defaults for a home site.
    #[must_use]
    pub fn new(valves: Vec<ValveId>, supply: Supply) -> Self {
        Self {
            valves,
            supply,
            has_flow_meter: true,
            utc_offset_s: 0,
            max_run_s: 15 * MINUTE,
            max_daily_s: 60 * MINUTE,
            max_concurrent: 1,
            engine_timeout_s: 5 * MINUTE,
            unexpected_flow_lpm: 0.3,
            no_flow_lpm: 0.1,
            expected_lpm: BTreeMap::new(),
            meter_min_lpm: 0.03,
            flow_grace_s: 2 * MINUTE,
            close_verify_s: MINUTE,
            tank_min_pct: 10.0,
            tank_stale_s: HOUR,
            frost_guard_c: None,
            guards: Vec::new(),
            guard_timeout_s: 3 * HOUR + 10 * MINUTE,
        }
    }
}

/// Everything Heartwood listens to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// Periodic tick (the hub sends one at least every few seconds).
    Tick,
    /// A request from Cambium, the app, or a schedule.
    Command(Command),
    /// Cambium is alive.
    EngineHeartbeat,
    Leak {
        sensor: SensorId,
        wet: bool,
    },
    /// Total flow through the supply line (L/min).
    Flow {
        lpm: f32,
    },
    TankLevel {
        pct: f32,
    },
    AirTemp {
        c: f32,
    },
    /// A Guard reported in (heartbeat). Leak events also count.
    GuardHeartbeat {
        sensor: SensorId,
    },
    /// The driver's view of whether the Stem behind a valve answers.
    ValveLink {
        valve: ValveId,
        reachable: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct ValveState {
    /// Set while open: (opened at, scheduled close, reason if the close time was clamped).
    open: Option<OpenSpan>,
    /// Local day the `used_s` counter refers to.
    day: i64,
    used_s: Secs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OpenSpan {
    since: Ts,
    until: Ts,
    clamp: Option<CloseReason>,
}

impl ValveState {
    fn used_on(&self, day: i64) -> Secs {
        if self.day == day {
            self.used_s
        } else {
            0
        }
    }
}

/// Heartwood's persistent safety state (guarantee 12). The hub service writes
/// it to disk atomically after every change and restores it on start.
#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SafetySnapshot {
    pub taken_at: Ts,
    pub lockout: Option<Alarm>,
    /// Leak sensors last reported wet. Persisted so a lockout cannot be
    /// cleared after a restart while a sensor is still wet.
    pub wet_sensors: Vec<SensorId>,
    pub faulted: Vec<ValveId>,
    pub usage: Vec<ValveUsage>,
    /// Valves open when the snapshot was taken.
    pub open: Vec<OpenRecord>,
    pub supply_on: bool,
}

/// Watering time already used by a valve on a local day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ValveUsage {
    pub valve: ValveId,
    pub day: i64,
    pub used_s: Secs,
}

/// A valve that was open at snapshot time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct OpenRecord {
    pub valve: ValveId,
    pub since: Ts,
    pub until: Ts,
}

/// The safety supervisor. See the crate docs for its guarantees.
#[derive(Debug, Clone)]
pub struct Heartwood {
    cfg: Config,
    valves: BTreeMap<ValveId, ValveState>,
    supply_on: bool,
    lockout: Option<Alarm>,
    wet_sensors: BTreeSet<SensorId>,
    last_heartbeat: Option<Ts>,
    flow_lpm: Option<f32>,
    flow_at: Option<Ts>,
    last_close_at: Option<Ts>,
    /// Set after a normal close: verify the flow stops before the supply goes off.
    verify_from: Option<Ts>,
    /// Set after a safety close: supply goes off without verification.
    force_supply_off: bool,
    unexpected_flow_since: Option<Ts>,
    no_flow_since: Option<Ts>,
    tank: Option<(f32, Ts)>,
    air_temp: Option<(f32, Ts)>,
    /// Valves latched by a no-flow alarm.
    faulted: BTreeSet<ValveId>,
    /// Valves whose Stem is not answering.
    unreachable: BTreeSet<ValveId>,
    /// First event time since start (grace period for Guards).
    started_at: Option<Ts>,
    guard_seen: BTreeMap<SensorId, Ts>,
    guards_alarmed: BTreeSet<SensorId>,
    // Alarms that are raised once per occurrence.
    engine_alarmed: bool,
    frost_alarmed: bool,
    tank_alarmed: bool,
}

impl Heartwood {
    #[must_use]
    pub fn new(cfg: Config) -> Self {
        let valves = cfg
            .valves
            .iter()
            .map(|v| (*v, ValveState::default()))
            .collect();
        Self {
            cfg,
            valves,
            supply_on: false,
            lockout: None,
            wet_sensors: BTreeSet::new(),
            last_heartbeat: None,
            flow_lpm: None,
            flow_at: None,
            last_close_at: None,
            verify_from: None,
            force_supply_off: false,
            unexpected_flow_since: None,
            no_flow_since: None,
            tank: None,
            air_temp: None,
            faulted: BTreeSet::new(),
            unreachable: BTreeSet::new(),
            started_at: None,
            guard_seen: BTreeMap::new(),
            guards_alarmed: BTreeSet::new(),
            engine_alarmed: false,
            frost_alarmed: false,
            tank_alarmed: false,
        }
    }

    /// Starts with a `StateLost` lockout, for when the saved safety state
    /// cannot be read. Returns the alarm to publish.
    #[must_use]
    pub fn start_locked(cfg: Config) -> (Self, Vec<Action>) {
        let mut h = Self::new(cfg);
        h.lockout = Some(Alarm::StateLost);
        (h, vec![Action::Alarm(Alarm::StateLost)])
    }

    /// Captures everything that must survive a restart.
    #[must_use]
    pub fn snapshot(&self, now: Ts) -> SafetySnapshot {
        SafetySnapshot {
            taken_at: now,
            lockout: self.lockout,
            wet_sensors: self.wet_sensors.iter().copied().collect(),
            faulted: self.faulted.iter().copied().collect(),
            usage: self
                .valves
                .iter()
                .filter(|(_, s)| s.used_s > 0)
                .map(|(v, s)| ValveUsage {
                    valve: *v,
                    day: s.day,
                    used_s: s.used_s,
                })
                .collect(),
            open: self
                .valves
                .iter()
                .filter_map(|(v, s)| {
                    s.open.map(|o| OpenRecord {
                        valve: *v,
                        since: o.since,
                        until: o.until,
                    })
                })
                .collect(),
            supply_on: self.supply_on,
        }
    }

    /// Rebuilds Heartwood after a restart at `now`.
    ///
    /// Nothing is reopened. Valves that were open are charged up to
    /// `min(now, until)` (their Stem lease closed them physically) and reported
    /// closed with [`CloseReason::Restart`]; the supply is reported off. The
    /// returned actions must be applied like any others. Entries for valves no
    /// longer in `cfg` are ignored.
    #[must_use]
    pub fn restore(cfg: Config, snap: &SafetySnapshot, now: Ts) -> (Self, Vec<Action>) {
        let mut h = Self::new(cfg);
        let mut out = Vec::new();
        h.lockout = snap.lockout;
        h.wet_sensors = snap.wet_sensors.iter().copied().collect();
        h.faulted = snap
            .faulted
            .iter()
            .copied()
            .filter(|v| h.valves.contains_key(v))
            .collect();
        for u in &snap.usage {
            if let Some(s) = h.valves.get_mut(&u.valve) {
                s.day = u.day;
                s.used_s = u.used_s;
            }
        }
        for o in &snap.open {
            let offset = h.cfg.utc_offset_s;
            if let Some(s) = h.valves.get_mut(&o.valve) {
                let ran_s = now.min(o.until).since(o.since);
                let day = o.since.local_day(offset);
                if s.day != day {
                    s.day = day;
                    s.used_s = 0;
                }
                s.used_s = s.used_s.saturating_add(ran_s);
                out.push(Action::CloseValve {
                    valve: o.valve,
                    reason: CloseReason::Restart,
                    ran_s,
                });
            }
        }
        if snap.supply_on || !snap.open.is_empty() {
            out.push(Action::SupplyOff);
        }
        (h, out)
    }

    #[must_use]
    pub fn config(&self) -> &Config {
        &self.cfg
    }

    /// The active lockout, if any.
    #[must_use]
    pub fn lockout(&self) -> Option<Alarm> {
        self.lockout
    }

    #[must_use]
    pub fn is_open(&self, valve: ValveId) -> bool {
        self.valves.get(&valve).is_some_and(|v| v.open.is_some())
    }

    #[must_use]
    pub fn open_valves(&self) -> Vec<ValveId> {
        self.valves
            .iter()
            .filter(|(_, s)| s.open.is_some())
            .map(|(v, _)| *v)
            .collect()
    }

    #[must_use]
    pub fn supply_on(&self) -> bool {
        self.supply_on
    }

    /// Processes one event and returns the actions to apply, in order.
    pub fn handle(&mut self, now: Ts, event: Event) -> Vec<Action> {
        let mut out = Vec::new();
        self.started_at.get_or_insert(now);
        match event {
            Event::Tick => {}
            Event::EngineHeartbeat => self.heartbeat(now),
            Event::Command(cmd) => {
                self.heartbeat(now);
                self.command(now, cmd, &mut out);
            }
            Event::Leak { sensor, wet } => {
                self.guard_seen.insert(sensor, now);
                if wet {
                    self.wet_sensors.insert(sensor);
                    self.trip_lockout(now, Alarm::Leak { sensor }, &mut out);
                } else {
                    self.wet_sensors.remove(&sensor);
                }
            }
            Event::Flow { lpm } => {
                self.flow_lpm = Some(lpm.max(0.0));
                self.flow_at = Some(now);
            }
            Event::TankLevel { pct } => self.tank = Some((pct, now)),
            Event::AirTemp { c } => self.air_temp = Some((c, now)),
            Event::GuardHeartbeat { sensor } => {
                self.guard_seen.insert(sensor, now);
            }
            Event::ValveLink { valve, reachable } if self.valves.contains_key(&valve) => {
                if reachable {
                    self.unreachable.remove(&valve);
                } else if self.unreachable.insert(valve) {
                    out.push(Action::Alarm(Alarm::StemUnreachable { valve }));
                    self.close(now, valve, CloseReason::Unreachable, &mut out);
                }
            }
            Event::ValveLink { .. } => {}
        }
        self.enforce(now, &mut out);
        out
    }

    fn heartbeat(&mut self, now: Ts) {
        self.last_heartbeat = Some(now);
        self.engine_alarmed = false;
    }

    // ---- commands ---------------------------------------------------------

    fn command(&mut self, now: Ts, cmd: Command, out: &mut Vec<Action>) {
        match cmd {
            Command::OpenValve {
                valve, duration_s, ..
            } => {
                if let Err(reason) = self.try_open(now, valve, duration_s, out) {
                    out.push(Action::Rejected {
                        valve: Some(valve),
                        reason,
                    });
                }
            }
            Command::CloseValve { valve } => self.close(now, valve, CloseReason::Requested, out),
            Command::CloseAll => self.close_all(now, CloseReason::Requested, out),
            Command::ResetLockout => {
                self.faulted.clear();
                if self.lockout.is_none() {
                    return;
                }
                if self.wet_sensors.is_empty() {
                    self.lockout = None;
                    self.unexpected_flow_since = None;
                    out.push(Action::LockoutCleared);
                } else {
                    out.push(Action::Rejected {
                        valve: None,
                        reason: RejectReason::Lockout,
                    });
                }
            }
        }
    }

    fn try_open(
        &mut self,
        now: Ts,
        valve: ValveId,
        duration_s: Secs,
        out: &mut Vec<Action>,
    ) -> Result<(), RejectReason> {
        let day = now.local_day(self.cfg.utc_offset_s);
        let open_count = self.open_valves().len();
        let state = self.valves.get(&valve).ok_or(RejectReason::UnknownValve)?;

        if duration_s == 0 {
            return Err(RejectReason::ZeroDuration);
        }
        if self.lockout.is_some() {
            return Err(RejectReason::Lockout);
        }
        if state.open.is_some() {
            return Err(RejectReason::AlreadyOpen);
        }
        if self.faulted.contains(&valve) {
            return Err(RejectReason::ValveFault);
        }
        if self.unreachable.contains(&valve) {
            return Err(RejectReason::ValveUnreachable);
        }
        if self.all_guards_offline(now) {
            return Err(RejectReason::LeakSensingOffline);
        }
        if self.frost_blocks(now) {
            return Err(RejectReason::Frost);
        }
        self.tank_ok(now)?;
        if open_count >= self.cfg.max_concurrent {
            return Err(RejectReason::Busy);
        }
        let remaining_today = self.cfg.max_daily_s.saturating_sub(state.used_on(day));
        if remaining_today == 0 {
            return Err(RejectReason::DailyLimit);
        }

        // Clamp the run to the tightest limit and remember which one applied.
        let mut run = duration_s;
        let mut clamp = None;
        if run > self.cfg.max_run_s {
            run = self.cfg.max_run_s;
            clamp = Some(CloseReason::MaxRunTime);
        }
        if run > remaining_today {
            run = remaining_today;
            clamp = Some(CloseReason::DailyLimit);
        }

        if !self.supply_on {
            self.supply_on = true;
            out.push(Action::SupplyOn);
        }
        let until = now + run;
        if let Some(s) = self.valves.get_mut(&valve) {
            if s.day != day {
                s.day = day;
                s.used_s = 0;
            }
            s.open = Some(OpenSpan {
                since: now,
                until,
                clamp,
            });
        }
        // Opening a valve starts a fresh "is water arriving?" check and ends
        // any pending close verification.
        self.no_flow_since = None;
        self.verify_from = None;
        out.push(Action::OpenValve { valve, until });
        Ok(())
    }

    // ---- closing ----------------------------------------------------------

    fn close(&mut self, now: Ts, valve: ValveId, reason: CloseReason, out: &mut Vec<Action>) {
        let Some(s) = self.valves.get_mut(&valve) else {
            return;
        };
        let Some(span) = s.open.take() else { return };
        // Never count past the scheduled close, even if the tick arrives late.
        let ran_s = now.min(span.until).since(span.since);
        // A run is charged to the day it started on.
        s.used_s = s.used_s.saturating_add(ran_s);
        self.last_close_at = Some(now);
        match reason {
            CloseReason::Completed
            | CloseReason::Requested
            | CloseReason::MaxRunTime
            | CloseReason::DailyLimit => {
                self.verify_from = Some(now);
            }
            CloseReason::Lockout
            | CloseReason::NoFlow
            | CloseReason::TankLow
            | CloseReason::EngineSilent
            | CloseReason::Frost
            | CloseReason::Unreachable
            | CloseReason::Restart => self.force_supply_off = true,
        }
        out.push(Action::CloseValve {
            valve,
            reason,
            ran_s,
        });
    }

    fn close_all(&mut self, now: Ts, reason: CloseReason, out: &mut Vec<Action>) {
        for v in self.open_valves() {
            self.close(now, v, reason, out);
        }
    }

    fn trip_lockout(&mut self, now: Ts, alarm: Alarm, out: &mut Vec<Action>) {
        if self.lockout.is_none() {
            self.lockout = Some(alarm);
            out.push(Action::Alarm(alarm));
        }
        self.close_all(now, CloseReason::Lockout, out);
        // Shut the supply without close verification, even if no zone valve
        // was open (e.g. a leak during a verification window). The supply is
        // shut in `enforce`, after the zone valves.
        self.force_supply_off = true;
    }

    // ---- continuous enforcement -------------------------------------------

    fn enforce(&mut self, now: Ts, out: &mut Vec<Action>) {
        // 1–2. Scheduled closes (duration done, max run, daily limit).
        let due: Vec<_> = self
            .valves
            .iter()
            .filter_map(|(v, s)| s.open.filter(|o| now >= o.until).map(|o| (*v, o.clamp)))
            .collect();
        for (v, clamp) in due {
            self.close(now, v, clamp.unwrap_or(CloseReason::Completed), out);
        }

        let any_open = !self.open_valves().is_empty();

        // 9. Engine watchdog.
        if any_open {
            let silent = self
                .last_heartbeat
                .map_or(true, |t| now.since(t) > self.cfg.engine_timeout_s);
            if silent {
                if !self.engine_alarmed {
                    self.engine_alarmed = true;
                    out.push(Action::Alarm(Alarm::EngineSilent));
                }
                self.close_all(now, CloseReason::EngineSilent, out);
            }
        }

        // 8. Frost guard: close on a known frost reading.
        if self.frost_known(now) {
            if !self.frost_alarmed && any_open {
                self.frost_alarmed = true;
                out.push(Action::Alarm(Alarm::Frost {
                    temp_c: self.air_temp.map_or(0.0, |(c, _)| c),
                }));
            }
            self.close_all(now, CloseReason::Frost, out);
        } else {
            self.frost_alarmed = false;
        }

        // 7. Dry-run protection.
        if self.cfg.supply == Supply::Pump {
            match self.tank_ok(now) {
                Ok(()) => self.tank_alarmed = false,
                Err(_) if self.open_valves().is_empty() => {}
                Err(_) => {
                    if !self.tank_alarmed {
                        self.tank_alarmed = true;
                        let pct = self.tank.map_or(0.0, |(p, _)| p);
                        out.push(Action::Alarm(Alarm::TankLow { pct }));
                    }
                    self.close_all(now, CloseReason::TankLow, out);
                }
            }
        }

        // 13. Guards going offline (alarm once per outage).
        for g in self.cfg.guards.clone() {
            if self.guard_offline(g, now) {
                if self.guards_alarmed.insert(g) {
                    out.push(Action::Alarm(Alarm::GuardOffline { sensor: g }));
                }
            } else {
                self.guards_alarmed.remove(&g);
            }
        }

        // 5–6. Flow checks.
        if self.cfg.has_flow_meter {
            self.check_flow(now, out);
        }

        // 10–11. Supply follows the valves; off only after the last valve
        // closed, and (when possible) only once the flow is seen to stop.
        if self.supply_on && self.open_valves().is_empty() {
            self.settle_supply(now, out);
        }
    }

    fn settle_supply(&mut self, now: Ts, out: &mut Vec<Action>) {
        let can_verify = self.cfg.has_flow_meter
            && self.cfg.supply
                == Supply::Mains {
                    has_master_valve: true,
                }
            && self.cfg.close_verify_s > 0;
        if let (true, false, Some(from)) = (can_verify, self.force_supply_off, self.verify_from) {
            let fresh = self.flow_at.is_some_and(|t| t > from);
            let lpm = self.flow_lpm.unwrap_or(0.0);
            if fresh && lpm <= self.unexpected_threshold() {
                // Flow stopped: all valves really closed.
            } else if now.since(from) < self.cfg.close_verify_s {
                return; // keep watching
            } else if fresh {
                // Still flowing with every valve closed: a zone valve is stuck.
                self.trip_lockout(now, Alarm::UnexpectedFlow { lpm }, out);
            }
        }
        self.supply_on = false;
        self.verify_from = None;
        self.force_supply_off = false;
        out.push(Action::SupplyOff);
    }

    fn check_flow(&mut self, now: Ts, out: &mut Vec<Action>) {
        let Some(lpm) = self.flow_lpm else { return };
        let any_open = !self.open_valves().is_empty();

        // Unexpected flow: water moving with every zone valve closed, measured
        // after the last close (older readings are from while water ran).
        // While the supply is on, close verification handles this faster.
        let fresh = match (self.flow_at, self.last_close_at) {
            (Some(f), Some(c)) => f > c,
            (Some(_), None) => true,
            (None, _) => false,
        };
        let unexpected = self.unexpected_threshold();
        if !any_open && !self.supply_on && fresh && lpm > unexpected {
            let since = *self.unexpected_flow_since.get_or_insert(now);
            if now.since(since) >= self.cfg.flow_grace_s {
                self.trip_lockout(now, Alarm::UnexpectedFlow { lpm }, out);
                // Force the supply off even if it was already off, so the
                // driver re-asserts the master valve / pump state.
                self.supply_on = false;
                out.push(Action::SupplyOff);
                self.unexpected_flow_since = None;
            }
        } else {
            self.unexpected_flow_since = None;
        }

        // No flow: valves open but nothing arriving.
        let no_flow = self.no_flow_threshold();
        if any_open && no_flow.is_some_and(|t| lpm < t) {
            let since = *self.no_flow_since.get_or_insert(now);
            if now.since(since) >= self.cfg.flow_grace_s {
                for v in self.open_valves() {
                    out.push(Action::Alarm(Alarm::NoFlow { valve: v }));
                    self.faulted.insert(v);
                }
                self.close_all(now, CloseReason::NoFlow, out);
                self.no_flow_since = None;
            }
        } else {
            self.no_flow_since = None;
        }
    }

    // ---- helpers -----------------------------------------------------------

    fn guard_offline(&self, g: SensorId, now: Ts) -> bool {
        // Never heard from since start: offline only after the grace period.
        let last = self.guard_seen.get(&g).copied().or(self.started_at);
        last.map_or(true, |t| now.since(t) > self.cfg.guard_timeout_s)
    }

    fn all_guards_offline(&self, now: Ts) -> bool {
        !self.cfg.guards.is_empty() && self.cfg.guards.iter().all(|g| self.guard_offline(*g, now))
    }

    /// Flow (L/min) above which water is moving that shouldn't be.
    fn unexpected_threshold(&self) -> f32 {
        let smallest = self
            .cfg
            .expected_lpm
            .values()
            .copied()
            .fold(f32::INFINITY, f32::min);
        if smallest.is_finite() {
            (smallest * 0.5).clamp(self.cfg.meter_min_lpm, self.cfg.unexpected_flow_lpm)
        } else {
            self.cfg.unexpected_flow_lpm
        }
    }

    /// Flow (L/min) below which the open valves are not getting water, or
    /// `None` if the expected flow is too small for the meter to judge.
    fn no_flow_threshold(&self) -> Option<f32> {
        let open = self.open_valves();
        let expected: Option<f32> = open
            .iter()
            .map(|v| self.cfg.expected_lpm.get(v).copied())
            .sum();
        match expected {
            Some(e) if e < self.cfg.meter_min_lpm => None,
            Some(e) => Some(e * 0.3),
            None => Some(self.cfg.no_flow_lpm),
        }
    }

    /// A fresh air temperature reading is below the frost guard.
    fn frost_known(&self, now: Ts) -> bool {
        match (self.cfg.frost_guard_c, self.air_temp) {
            (Some(g), Some((t, at))) => now.since(at) <= AIR_TEMP_STALE_S && t < g,
            _ => false,
        }
    }

    /// New watering is blocked by frost, or by an unknown/stale temperature
    /// when the frost guard is on (e.g. just after a restart).
    fn frost_blocks(&self, now: Ts) -> bool {
        match (self.cfg.frost_guard_c, self.air_temp) {
            (None, _) => false,
            (Some(_), None) => true,
            (Some(g), Some((t, at))) => now.since(at) > AIR_TEMP_STALE_S || t < g,
        }
    }

    fn tank_ok(&self, now: Ts) -> Result<(), RejectReason> {
        if self.cfg.supply != Supply::Pump {
            return Ok(());
        }
        match self.tank {
            None => Err(RejectReason::TankUnknown),
            Some((_, at)) if now.since(at) > self.cfg.tank_stale_s => {
                Err(RejectReason::TankUnknown)
            }
            Some((pct, _)) if pct < self.cfg.tank_min_pct => Err(RejectReason::TankLow),
            Some(_) => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests;
