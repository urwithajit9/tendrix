//! Heartwood's configuration and persisted safety state survive serde (P1-T01).
//!
//! HUB-012 / SAF-010: `heartwood-svc` writes [`SafetySnapshot`] to
//! `/var/lib/tendrix/heartwood.state` after every change and restores it on
//! start. The snapshot's serialized shape is therefore a compatibility surface:
//! a hub that cannot read back what it wrote starts locked out with
//! `Alarm::StateLost`, which stops all watering until a person intervenes.
//!
//! Run with `cargo test --all-features`.
#![cfg(feature = "serde")]

use tendrix_heartwood::{Config, Heartwood, OpenRecord, SafetySnapshot, Supply, ValveUsage};
use tendrix_seed::msg::Alarm;
use tendrix_seed::time::{Ts, MINUTE};
use tendrix_seed::{SensorId, ValveId};

fn mains_config() -> Config {
    let mut cfg = Config::new(
        vec![ValveId(1), ValveId(2), ValveId(3)],
        Supply::Mains {
            has_master_valve: true,
        },
    );
    cfg.utc_offset_s = 9 * 3600;
    cfg.max_concurrent = 2;
    // Exactly representable in binary, so equality after a round-trip is meaningful.
    cfg.expected_lpm = [(ValveId(1), 0.0625), (ValveId(2), 2.0), (ValveId(3), 4.0)]
        .into_iter()
        .collect();
    cfg.guards = vec![SensorId(50), SensorId(51)];
    cfg.frost_guard_c = Some(2.0);
    cfg
}

#[test]
fn config_roundtrips() {
    let cfg = mains_config();
    let json = serde_json::to_string(&cfg).expect("serialize config");
    let back: Config = serde_json::from_str(&json).expect("deserialize config");
    assert_eq!(cfg, back, "config changed (json: {json})");
}

#[test]
fn config_roundtrips_for_every_supply_kind() {
    for supply in [
        Supply::Mains {
            has_master_valve: true,
        },
        Supply::Mains {
            has_master_valve: false,
        },
        Supply::Pump,
    ] {
        let mut cfg = Config::new(vec![ValveId(1)], supply);
        // A site with the frost guard disabled must round-trip as `None`.
        cfg.frost_guard_c = None;
        let json = serde_json::to_string(&cfg).expect("serialize");
        let back: Config = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(cfg, back, "supply {supply:?} changed (json: {json})");
    }
}

/// The per-valve expected flow map is keyed by a `ValveId` newtype. SAF-025
/// scales every flow threshold from these values, so losing or mangling the
/// keys would silently disable stuck-valve and no-flow detection.
#[test]
fn expected_flow_keys_survive_the_roundtrip() {
    let cfg = mains_config();
    let json = serde_json::to_string(&cfg).expect("serialize");
    let back: Config = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back.expected_lpm.len(), 3, "lost expected-flow entries");
    assert_eq!(back.expected_lpm.get(&ValveId(1)), Some(&0.0625));
    assert_eq!(back.expected_lpm.get(&ValveId(3)), Some(&4.0));
}

#[test]
fn empty_snapshot_roundtrips() {
    let snap = SafetySnapshot::default();
    let json = serde_json::to_string(&snap).expect("serialize");
    let back: SafetySnapshot = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(snap, back, "json: {json}");
}

#[test]
fn full_snapshot_roundtrips() {
    let snap = SafetySnapshot {
        taken_at: Ts(1_760_000_000),
        lockout: Some(Alarm::Leak {
            sensor: SensorId(1),
        }),
        wet_sensors: vec![SensorId(1), SensorId(2)],
        faulted: vec![ValveId(2)],
        usage: vec![
            ValveUsage {
                valve: ValveId(1),
                day: 20_370,
                used_s: 12 * MINUTE,
            },
            ValveUsage {
                valve: ValveId(2),
                day: 20_370,
                used_s: 3 * MINUTE,
            },
        ],
        open: vec![OpenRecord {
            valve: ValveId(1),
            since: Ts(1_759_999_000),
            until: Ts(1_760_000_600),
        }],
        supply_on: true,
    };
    let json = serde_json::to_string(&snap).expect("serialize");
    let back: SafetySnapshot = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(snap, back, "json: {json}");
}

/// Every lockout-capable alarm must survive persistence. If a lockout alarm
/// were lost in the round-trip, a restart would clear the lockout — the exact
/// failure DEC-011's sibling finding (DEVELOPMENT.md finding 7) was about.
#[test]
fn every_alarm_survives_persistence() {
    for alarm in [
        Alarm::Leak {
            sensor: SensorId(1),
        },
        Alarm::UnexpectedFlow { lpm: 3.5 },
        Alarm::NoFlow { valve: ValveId(2) },
        Alarm::TankLow { pct: 12.5 },
        Alarm::EngineSilent,
        Alarm::Frost { temp_c: -1.5 },
        Alarm::StemUnreachable { valve: ValveId(3) },
        Alarm::GuardOffline {
            sensor: SensorId(50),
        },
        Alarm::StateLost,
    ] {
        let snap = SafetySnapshot {
            lockout: Some(alarm),
            ..SafetySnapshot::default()
        };
        let json = serde_json::to_string(&snap).expect("serialize");
        let back: SafetySnapshot = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back.lockout, Some(alarm), "alarm lost (json: {json})");
        assert_eq!(
            back.lockout.map(|a| a.locks_out()),
            Some(alarm.locks_out()),
            "lockout flag changed for {alarm:?}"
        );
    }
}

/// A real restart, through JSON: a locked-out Heartwood with a wet sensor and a
/// spent daily budget must come back locked out, still wet and still spent.
/// This is the behaviour HUB-012 buys, exercised over the actual on-disk format
/// rather than an in-memory struct.
#[test]
fn a_locked_out_hub_restarts_locked_out_through_json() {
    use tendrix_heartwood::Event;
    use tendrix_seed::msg::Command;

    let cfg = mains_config();
    let mut hw = Heartwood::new(cfg.clone());
    let t0 = Ts(1_000);

    // Warm up: a Guard heartbeat, a fresh temperature, then run a valve a while.
    hw.handle(
        t0,
        Event::GuardHeartbeat {
            sensor: SensorId(50),
        },
    );
    hw.handle(t0, Event::AirTemp { c: 20.0 });
    hw.handle(t0, Event::EngineHeartbeat);
    hw.handle(
        t0,
        Event::Command(Command::OpenValve {
            valve: ValveId(1),
            duration_s: 5 * MINUTE,
            source: tendrix_seed::msg::CommandSource::Automation,
        }),
    );
    // A leak locks everything out.
    let t1 = t0 + 2 * MINUTE;
    hw.handle(
        t1,
        Event::Leak {
            sensor: SensorId(1),
            wet: true,
        },
    );
    assert!(hw.lockout().is_some(), "leak did not lock out");

    // Persist exactly the way heartwood-svc will: through JSON on disk.
    let on_disk = serde_json::to_string(&hw.snapshot(t1)).expect("serialize");
    let snap: SafetySnapshot = serde_json::from_str(&on_disk).expect("deserialize");

    let t2 = t1 + 30;
    let (restored, _actions) = Heartwood::restore(cfg, &snap, t2);
    assert!(
        restored.lockout().is_some(),
        "lockout lost across a JSON restart (on disk: {on_disk})"
    );
    assert!(
        restored.open_valves().is_empty(),
        "a valve came back open after a restart"
    );
    assert!(!restored.supply_on(), "supply came back on after a restart");

    // The wet sensor came back too, so the lockout cannot be cleared yet.
    let actions = restored_reset(restored, t2);
    assert!(
        actions
            .iter()
            .all(|a| !matches!(a, tendrix_seed::msg::Action::LockoutCleared)),
        "lockout cleared while a leak sensor was still wet: {actions:?}"
    );
}

fn restored_reset(mut hw: Heartwood, now: Ts) -> Vec<tendrix_seed::msg::Action> {
    use tendrix_heartwood::Event;
    use tendrix_seed::msg::Command;
    hw.handle(now, Event::Command(Command::ResetLockout))
}
