//! Runs a scenario twice: once with Tendrix (Cambium + Heartwood) and once
//! with a conventional fixed timer, on identical virtual gardens.

use std::fmt::Write as _;

use tendrix_cambium::{Cambium, Notification, SiteConfig};
use tendrix_heartwood::{Config as SafetyConfig, Event, Heartwood, SafetySnapshot, Supply};
use tendrix_seed::msg::{Action, Alarm, Command, RejectReason};
use tendrix_seed::time::{Secs, Ts, DAY, HOUR, MINUTE};
use tendrix_seed::{Almanac, ValveId};

use crate::model::{BedStats, Fault, SupplyKind, World};
use crate::scenarios::Scenario;

pub const STEP_S: Secs = MINUTE;
const SENSOR_EVERY_S: Secs = 10 * MINUTE;
/// The person checks on the garden every 3 days at 18:00, with or without Tendrix.
const ROUTINE_CHECK_EVERY_DAYS: u64 = 3;
const ROUTINE_CHECK_HOUR: u64 = 18;
/// With Tendrix, the person also reacts to alerts.
const LEAK_RESPONSE_S: Secs = 4 * HOUR;
const TANK_RESPONSE_S: Secs = 12 * HOUR;

#[derive(Debug, Clone)]
pub struct RunResult {
    pub controller: &'static str,
    pub beds: Vec<BedStats>,
    pub leaked_l: f32,
    pub pump_dry_run_s: Secs,
    pub tank_refills: u32,
    pub log: Vec<String>,
    /// Hourly moisture per bed.
    pub hourly: Vec<(Ts, Vec<f32>)>,
    pub alerts: usize,
    /// Longest continuous physical valve opening.
    pub longest_open_s: Secs,
    /// Longest time an output stayed on after the Stem lost its link.
    pub longest_open_after_link_loss_s: Secs,
}

impl RunResult {
    pub fn irrigated_l(&self) -> f32 {
        self.beds.iter().map(|b| b.irrigated_l).sum()
    }
    pub fn drained_l(&self) -> f32 {
        self.beds.iter().map(|b| b.drained_l).sum()
    }
}

/// Deterministic sensor noise (xorshift), ±1 VWC point.
#[derive(Debug)]
struct Noise(u64);
impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 % 2001) as f32 / 1000.0) - 1.0
    }
}

fn routine_check_due(now: Ts) -> bool {
    let day = now.0 / DAY;
    now.0 % DAY == ROUTINE_CHECK_HOUR * HOUR
        && day % ROUTINE_CHECK_EVERY_DAYS == ROUTINE_CHECK_EVERY_DAYS - 1
}

fn fmt_ts(t: Ts) -> String {
    format!(
        "day {} {:02}:{:02}",
        t.0 / DAY,
        (t.0 % DAY) / HOUR,
        (t.0 % HOUR) / MINUTE
    )
}

// ---- Tendrix ---------------------------------------------------------------------

pub fn run_tendrix(sc: &Scenario) -> RunResult {
    let mut world = World::new(
        sc.beds.clone(),
        sc.weather.clone(),
        sc.supply,
        sc.faults.clone(),
    );
    let site = SiteConfig::default();
    let mut cambium =
        Cambium::new(site, Almanac::builtin(), sc.zones.clone()).expect("scenario zones are valid");

    let valves: Vec<ValveId> = sc.zones.iter().map(|z| z.valve).collect();
    let supply = match sc.supply {
        SupplyKind::MainsWithMaster => Supply::Mains {
            has_master_valve: true,
        },
        SupplyKind::MainsNoMaster => Supply::Mains {
            has_master_valve: false,
        },
        SupplyKind::Pump { .. } => Supply::Pump,
    };
    let mut safety_cfg = SafetyConfig::new(valves.clone(), supply);
    safety_cfg.frost_guard_c = sc.frost_guard_c;
    // Set at install time (Trowel) from the number and rating of emitters.
    safety_cfg.expected_lpm = valves
        .iter()
        .zip(&sc.beds)
        .map(|(v, b)| (*v, b.drip_lpm))
        .collect();
    let mut heartwood = Heartwood::new(safety_cfg.clone());

    let bed_of = |v: ValveId| valves.iter().position(|x| *x == v);
    let mut noise = Noise(0x5eed_1234_abcd_ef01);
    let mut leak_wet = vec![false; sc.beds.len()];
    let mut log = Vec::new();
    let mut hourly = Vec::new();
    let mut alerts = 0;
    let mut tank_refills = 0;
    let mut repair_at: Option<Ts> = None;
    let mut refill_at: Option<Ts> = None;

    // Hub crashes and Stem outages.
    let mut fired = vec![false; sc.faults.len()];
    let mut hub_down_until: Option<Ts> = None;
    let mut snapshot = SafetySnapshot::default();
    let mut stem_offline_until: Option<Ts> = None;
    let mut lockout_since: Option<Ts> = None;

    let end = Ts(sc.days * DAY);
    let mut now = Ts(0);
    while now < end {
        world.step(now, STEP_S);
        if now.0.is_multiple_of(HOUR) {
            hourly.push((now, world.moisture.clone()));
        }

        // --- hub down: nothing runs on the hub; the Stem lease does its job ---
        if let Some(until) = hub_down_until {
            if now < until {
                now = now + STEP_S;
                continue;
            }
            let (restored, acts) = Heartwood::restore(safety_cfg.clone(), &snapshot, now);
            heartwood = restored;
            hub_down_until = None;
            if stem_offline_until.is_none() {
                world.restore_link();
            }
            log.push(format!(
                "{}  [hub] restarted (lockout: {})",
                fmt_ts(now),
                if heartwood.lockout().is_some() {
                    "kept"
                } else {
                    "none"
                }
            ));
            let mut notes = Vec::new();
            apply(
                &mut world,
                &mut cambium,
                &bed_of,
                now,
                &acts,
                &mut notes,
                &mut log,
            );
        }

        let mut link_events = Vec::new();
        if heartwood.lockout().is_some() {
            lockout_since.get_or_insert(now);
        }
        let mut crash = None;
        for (k, f) in sc.faults.iter().enumerate() {
            if fired[k] {
                continue;
            }
            match *f {
                Fault::HubRestart { at, down_s } if now >= at => crash = Some((k, down_s, "")),
                Fault::HubRestartWhileWatering { after, down_s }
                    if now >= after && world.any_valve_open() =>
                {
                    crash = Some((k, down_s, " while watering"));
                }
                Fault::HubRestartDuringLockout { delay_s, down_s }
                    if lockout_since.is_some_and(|t| now >= t + delay_s) =>
                {
                    crash = Some((k, down_s, " during a lockout"));
                }
                Fault::StemOfflineWhileWatering { after, duration_s }
                    if now >= after && world.any_valve_open() =>
                {
                    fired[k] = true;
                    stem_offline_until = Some(now + duration_s);
                    world.lose_link(now);
                    log.push(format!("{}  [stem] went offline", fmt_ts(now)));
                    // The service notices missing ACKs within seconds (HUB-007).
                    for v in &valves {
                        link_events.push(Event::ValveLink {
                            valve: *v,
                            reachable: false,
                        });
                    }
                }
                _ => {}
            }
        }
        if let Some((k, down_s, why)) = crash {
            fired[k] = true;
            snapshot = heartwood.snapshot(now);
            world.lose_link(now);
            hub_down_until = Some(now + down_s);
            log.push(format!("{}  [hub] crashed{why}", fmt_ts(now)));
            now = now + STEP_S;
            continue;
        }
        if stem_offline_until.is_some_and(|t| now >= t) {
            stem_offline_until = None;
            world.restore_link();
            log.push(format!("{}  [stem] back online", fmt_ts(now)));
            for v in &valves {
                link_events.push(Event::ValveLink {
                    valve: *v,
                    reachable: true,
                });
            }
        }

        // --- sensors -> Cambium / Heartwood ---
        let mut events = link_events;
        events.push(Event::Flow {
            lpm: world.flow_lpm(),
        });
        if now.0.is_multiple_of(SENSOR_EVERY_S) {
            for (i, z) in sc.zones.iter().enumerate() {
                if world.sensor_online(i, now) {
                    let reading = (world.moisture[i] + noise.next()).max(0.0);
                    cambium.record_moisture(z.id, reading, now);
                }
            }
            if let SupplyKind::Pump { .. } = sc.supply {
                events.push(Event::TankLevel {
                    pct: world.tank_pct(),
                });
            }
            events.push(Event::AirTemp {
                c: world.weather.temp_c(now),
            });
        }
        for (i, b) in sc.beds.iter().enumerate() {
            let wet = world.leak_sensor_wet(i);
            if wet != leak_wet[i] {
                leak_wet[i] = wet;
                events.push(Event::Leak {
                    sensor: b.leak_sensor,
                    wet,
                });
            }
        }
        events.push(Event::EngineHeartbeat);

        // --- the person ---
        let mut user_cmds = Vec::new();
        if repair_at.is_some_and(|t| now >= t)
            || (routine_check_due(now) && world.has_visible_fault())
        {
            if world.has_visible_fault() || heartwood.lockout().is_some() {
                world.repair(now);
                log.push(format!("{}  [person] repaired the fault", fmt_ts(now)));
            }
            repair_at = None;
        }
        // Reset the lockout on the step after repairing (leak sensors have dried).
        if heartwood.lockout().is_some()
            && !world.has_visible_fault()
            && leak_wet.iter().all(|w| !w)
            && repair_at.is_none()
        {
            user_cmds.push(Command::ResetLockout);
        }
        let tank_check = routine_check_due(now) && world.tank_pct() < 25.0;
        if refill_at.is_some_and(|t| now >= t) || tank_check {
            if let SupplyKind::Pump { .. } = sc.supply {
                world.refill_tank();
                tank_refills += 1;
                log.push(format!("{}  [person] refilled the tank", fmt_ts(now)));
            }
            refill_at = None;
        }

        // --- Heartwood events, then Cambium's decisions ---
        let mut actions = Vec::new();
        for e in events {
            actions.extend(heartwood.handle(now, e));
        }
        for c in user_cmds {
            actions.extend(heartwood.handle(now, Event::Command(c)));
        }
        let weather = world.weather.outlook(now);
        let mut notes = Vec::new();
        apply(
            &mut world,
            &mut cambium,
            &bed_of,
            now,
            &actions,
            &mut notes,
            &mut log,
        );
        let tick = cambium.tick(now, &weather);
        notes.extend(tick.notifications);
        for c in tick.commands {
            let acts = heartwood.handle(now, Event::Command(c));
            apply(
                &mut world,
                &mut cambium,
                &bed_of,
                now,
                &acts,
                &mut notes,
                &mut log,
            );
        }

        // --- notifications the person receives ---
        for n in notes {
            alerts += 1;
            log.push(format!("{}  [notify] {}", fmt_ts(now), describe(&n, sc)));
            match n {
                Notification::Safety(Alarm::Leak { .. } | Alarm::UnexpectedFlow { .. }) => {
                    repair_at.get_or_insert(now + LEAK_RESPONSE_S);
                }
                Notification::Safety(Alarm::TankLow { .. })
                | Notification::WateringBlocked {
                    reason: RejectReason::TankLow | RejectReason::TankUnknown,
                    ..
                } => {
                    refill_at.get_or_insert(now + TANK_RESPONSE_S);
                }
                _ => {}
            }
        }

        now = now + STEP_S;
    }

    RunResult {
        controller: "Tendrix",
        longest_open_s: world.longest_open_s,
        longest_open_after_link_loss_s: world.longest_open_after_link_loss_s,
        beds: world.stats.clone(),
        leaked_l: world.leaked_l,
        pump_dry_run_s: world.pump_dry_run_s,
        tank_refills,
        log,
        hourly,
        alerts,
    }
}

fn apply(
    world: &mut World,
    cambium: &mut Cambium,
    bed_of: &dyn Fn(ValveId) -> Option<usize>,
    now: Ts,
    actions: &[Action],
    notes: &mut Vec<Notification>,
    log: &mut Vec<String>,
) {
    for a in actions {
        match *a {
            Action::SupplyOn => world.set_supply(true),
            Action::SupplyOff => world.set_supply(false),
            Action::OpenValve { valve, .. } => {
                if let Some(i) = bed_of(valve) {
                    world.set_valve(i, true);
                }
            }
            Action::CloseValve {
                valve,
                reason,
                ran_s,
            } => {
                if let Some(i) = bed_of(valve) {
                    world.set_valve(i, false);
                    log.push(format!(
                        "{}  [water] {} watered {} min ({:?})",
                        fmt_ts(now),
                        world.beds[i].name,
                        ran_s / MINUTE,
                        reason
                    ));
                }
            }
            Action::Alarm(_) | Action::LockoutCleared | Action::Rejected { .. } => {}
        }
        notes.extend(cambium.on_action(now, a));
    }
}

fn describe(n: &Notification, sc: &Scenario) -> String {
    let name = |z: tendrix_seed::ZoneId| {
        sc.zones
            .iter()
            .find(|c| c.id == z)
            .map_or("?", |c| c.name.as_str())
            .to_owned()
    };
    match *n {
        Notification::ZoneDry { zone, pct } => format!("{} is dry ({pct:.0}%)", name(zone)),
        Notification::WateringSuggested {
            zone,
            duration_s,
            pct,
        } => {
            format!(
                "{} at {pct:.0}%: water {} min?",
                name(zone),
                duration_s / MINUTE
            )
        }
        Notification::NoReading { zone } => format!("{}: no sensor reading", name(zone)),
        Notification::SensorStale { zone, .. } => {
            format!("{}: sensor stopped reporting, watering paused", name(zone))
        }
        Notification::Waterlogged { zone, pct } => {
            format!("{} is waterlogged ({pct:.0}%)", name(zone))
        }
        Notification::DailyLimitReached { zone, pct } => {
            format!("{}: daily watering limit reached at {pct:.0}%", name(zone))
        }
        Notification::WateringBlocked { zone, reason } => {
            format!("{}: watering blocked ({reason:?})", name(zone))
        }
        Notification::Safety(Alarm::Leak { .. }) => "LEAK detected: water shut off".to_owned(),
        Notification::Safety(Alarm::UnexpectedFlow { lpm }) => {
            format!(
                "Water still flowing with all valves closed ({lpm:.1} L/min): master valve shut"
            )
        }
        Notification::Safety(Alarm::NoFlow { valve }) => {
            format!("No water reaching {valve}: check the supply and filter")
        }
        Notification::Safety(a) => format!("Safety: {a:?}"),
        Notification::LockoutCleared => "Safety lockout cleared".to_owned(),
        Notification::FallbackWatering { zone, .. } => format!(
            "{}: sensor stopped reporting, watering on a safe schedule",
            name(zone)
        ),
    }
}

// ---- fixed-timer baseline ----------------------------------------------------------

/// A conventional irrigation timer: every day at the same hour, each zone in
/// turn for a fixed number of minutes. No sensors, no weather, no safety.
pub fn run_baseline(sc: &Scenario) -> RunResult {
    let mut world = World::new(
        sc.beds.clone(),
        sc.weather.clone(),
        sc.supply,
        sc.faults.clone(),
    );
    let mut log = Vec::new();
    let mut hourly = Vec::new();
    let mut tank_refills = 0;
    let end = Ts(sc.days * DAY);
    let mut now = Ts(0);

    while now < end {
        world.step(now, STEP_S);

        // Which zone should run right now?
        let offset = (now.0 % DAY).checked_sub(sc.baseline_hour * HOUR);
        let mut active = None;
        if let Some(mut off) = offset {
            for (i, b) in sc.beds.iter().enumerate() {
                let len = b.baseline_min * MINUTE;
                if off < len {
                    active = Some(i);
                    break;
                }
                off -= len;
            }
        }
        for i in 0..sc.beds.len() {
            world.set_valve(i, active == Some(i));
        }
        world.set_supply(active.is_some());

        if routine_check_due(now) {
            if world.has_visible_fault() {
                world.repair(now);
                log.push(format!(
                    "{}  [person] noticed and repaired a fault",
                    fmt_ts(now)
                ));
            }
            if matches!(sc.supply, SupplyKind::Pump { .. }) && world.tank_pct() < 25.0 {
                world.refill_tank();
                tank_refills += 1;
                log.push(format!("{}  [person] refilled the tank", fmt_ts(now)));
            }
        }
        if now.0.is_multiple_of(HOUR) {
            hourly.push((now, world.moisture.clone()));
        }
        now = now + STEP_S;
    }

    RunResult {
        controller: "Fixed timer",
        longest_open_s: world.longest_open_s,
        longest_open_after_link_loss_s: 0,
        beds: world.stats.clone(),
        leaked_l: world.leaked_l,
        pump_dry_run_s: world.pump_dry_run_s,
        tank_refills,
        log,
        hourly,
        alerts: 0,
    }
}

// ---- report ------------------------------------------------------------------------

fn hours(s: Secs) -> String {
    let h = s as f32 / HOUR as f32;
    if h < 0.05 {
        "0".to_owned()
    } else {
        format!("{h:.1}")
    }
}

pub fn report(sc: &Scenario, t: &RunResult, b: &RunResult) -> String {
    let mut r = String::new();
    let _ = writeln!(r, "## {}\n", sc.title);
    let _ = writeln!(r, "{}\n", sc.description);
    let _ = writeln!(
        r,
        "| Zone | Target VWC | Water used (L) Tendrix / timer | Drained as waste (L) | Hours too dry | Hours waterlogged |"
    );
    let _ = writeln!(r, "|---|---|---|---|---|---|");
    for (i, bed) in sc.beds.iter().enumerate() {
        let (tb, bb) = (&t.beds[i], &b.beds[i]);
        let _ = writeln!(
            r,
            "| {} | {:.0}–{:.0}% | {:.1} / {:.1} | {:.1} / {:.1} | {} / {} | {} / {} |",
            bed.name,
            bed.profile.moisture_low,
            bed.profile.moisture_high,
            tb.irrigated_l,
            bb.irrigated_l,
            tb.drained_l,
            bb.drained_l,
            hours(tb.dry_stress_s),
            hours(bb.dry_stress_s),
            hours(tb.waterlogged_s),
            hours(bb.waterlogged_s),
        );
    }
    let dry = |x: &RunResult| x.beds.iter().map(|s| s.dry_stress_s).sum::<Secs>();
    let wet = |x: &RunResult| x.beds.iter().map(|s| s.waterlogged_s).sum::<Secs>();
    let _ = writeln!(
        r,
        "| **Total** | | **{:.1} / {:.1}** | **{:.1} / {:.1}** | **{} / {}** | **{} / {}** |\n",
        t.irrigated_l(),
        b.irrigated_l(),
        t.drained_l(),
        b.drained_l(),
        hours(dry(t)),
        hours(dry(b)),
        hours(wet(t)),
        hours(wet(b)),
    );
    let saving = if b.irrigated_l() > 0.0 {
        (1.0 - t.irrigated_l() / b.irrigated_l()) * 100.0
    } else {
        0.0
    };
    let _ = writeln!(
        r,
        "- Water used: **{saving:.0}% {}** than the timer.",
        if saving >= 0.0 { "less" } else { "more" }
    );
    if t.leaked_l > 0.0 || b.leaked_l > 0.0 {
        let _ = writeln!(
            r,
            "- Water spilled by faults: Tendrix **{:.1} L**, timer **{:.1} L**.",
            t.leaked_l, b.leaked_l
        );
    }
    if matches!(sc.supply, SupplyKind::Pump { .. }) {
        let _ = writeln!(
            r,
            "- Pump running dry: Tendrix **{} min**, timer **{} min**. Tank refills: {} / {}.",
            t.pump_dry_run_s / MINUTE,
            b.pump_dry_run_s / MINUTE,
            t.tank_refills,
            b.tank_refills
        );
    }
    let _ = writeln!(r, "- Notifications sent by Tendrix: {}.", t.alerts);
    let key: Vec<&String> = t
        .log
        .iter()
        .filter(|l| l.contains("[notify]") || l.contains("[person]"))
        .take(14)
        .collect();
    if !key.is_empty() {
        let _ = writeln!(r, "\nKey events (Tendrix run):\n\n```");
        for l in key {
            let _ = writeln!(r, "{l}");
        }
        let _ = writeln!(r, "```");
    }
    r
}

pub fn hourly_csv(sc: &Scenario, t: &RunResult, b: &RunResult) -> String {
    let mut s = String::from("hour");
    for bed in &sc.beds {
        let _ = write!(s, ",{} (Tendrix),{} (timer)", bed.name, bed.name);
    }
    s.push('\n');
    for ((ts, tm), (_, bm)) in t.hourly.iter().zip(&b.hourly) {
        let _ = write!(s, "{}", ts.0 / HOUR);
        for (x, y) in tm.iter().zip(bm) {
            let _ = write!(s, ",{x:.2},{y:.2}");
        }
        s.push('\n');
    }
    s
}
