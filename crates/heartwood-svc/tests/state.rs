//! Persisting Heartwood's safety state (P1-T08, HUB-012, SAF-010).
//!
//! The rule this file exists for: **if the saved state cannot be read, the hub
//! starts locked out.** Not "starts fresh" — a hub that forgets a leak lockout
//! and resumes watering is the worst outcome in the system, and an unreadable
//! file is exactly the situation where you do not know whether there was one.

// Test-harness helpers: `allow-expect-in-tests` and friends only cover `#[test]`
// functions, not the helpers they call.
#![allow(clippy::expect_used, clippy::panic)]

use tendrix_heartwood::{Config, SafetySnapshot, Supply, ValveUsage};
use tendrix_heartwood_svc::state::{Restored, StateFile};
use tendrix_seed::msg::Alarm;
use tendrix_seed::time::{Ts, MINUTE};
use tendrix_seed::{SensorId, ValveId};

fn config() -> Config {
    Config::new(
        vec![ValveId(1), ValveId(2)],
        Supply::Mains {
            has_master_valve: true,
        },
    )
}

fn locked_snapshot() -> SafetySnapshot {
    SafetySnapshot {
        taken_at: Ts(1_000),
        lockout: Some(Alarm::Leak {
            sensor: SensorId(1),
        }),
        wet_sensors: vec![SensorId(1)],
        faulted: vec![ValveId(2)],
        usage: vec![ValveUsage {
            valve: ValveId(1),
            day: 20_370,
            used_s: 12 * MINUTE,
        }],
        open: vec![],
        supply_on: false,
    }
}

#[test]
fn a_saved_snapshot_is_restored() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = StateFile::at(dir.path().join("heartwood.state"));
    let snap = locked_snapshot();
    file.save(&snap).expect("save");

    match file.restore(config(), Ts(2_000)).expect("restore") {
        Restored::Resumed { heartwood, .. } => {
            assert!(heartwood.lockout().is_some(), "the lockout was lost");
            assert!(heartwood.open_valves().is_empty());
            assert!(!heartwood.supply_on());
        }
        other => panic!("expected a resumed hub, got {other:?}"),
    }
}

/// First boot: no file yet. That is not an error and must not lock the hub out,
/// or a new hub would arrive unusable.
#[test]
fn a_missing_file_starts_normally() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = StateFile::at(dir.path().join("heartwood.state"));
    match file.restore(config(), Ts(0)).expect("restore") {
        Restored::Fresh { heartwood } => assert!(heartwood.lockout().is_none()),
        other => panic!("expected a fresh start, got {other:?}"),
    }
}

/// HUB-012: an unreadable state file starts the hub **locked out** with
/// `StateLost`. The file is corrupt precisely when we cannot tell whether there
/// was a leak, so the only safe assumption is that there was.
#[test]
fn a_corrupt_file_starts_locked_out() {
    for rubbish in [
        "".to_owned(),
        "not json".to_owned(),
        "{".to_owned(),
        "{\"taken_at\":".to_owned(),
        "[]".to_owned(),
        "\u{0}\u{1}\u{2}".to_owned(),
        // Valid JSON, wrong shape.
        "{\"something\":\"else\"}".to_owned(),
    ] {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("heartwood.state");
        std::fs::write(&path, &rubbish).expect("write");
        let file = StateFile::at(path);

        match file
            .restore(config(), Ts(0))
            .expect("restore must not fail")
        {
            Restored::LockedOut { heartwood, actions } => {
                assert_eq!(
                    heartwood.lockout(),
                    Some(Alarm::StateLost),
                    "for {rubbish:?}"
                );
                assert!(
                    actions
                        .iter()
                        .any(|a| matches!(a, tendrix_seed::msg::Action::Alarm(Alarm::StateLost))),
                    "the person is not told why: {actions:?}"
                );
            }
            other => panic!("corrupt state {rubbish:?} gave {other:?}"),
        }
    }
}

/// A half-written file is the realistic corruption: power cut mid-save.
#[test]
fn a_truncated_snapshot_starts_locked_out() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("heartwood.state");
    let full = serde_json::to_string(&locked_snapshot()).expect("serialize");
    std::fs::write(&path, &full[..full.len() / 2]).expect("write half");

    match StateFile::at(path)
        .restore(config(), Ts(0))
        .expect("restore")
    {
        Restored::LockedOut { heartwood, .. } => {
            assert_eq!(heartwood.lockout(), Some(Alarm::StateLost));
        }
        other => panic!("expected a lockout, got {other:?}"),
    }
}

/// Saving must be atomic: a crash during a save must leave either the old
/// snapshot or the new one, never a mixture. Writing in place would make the
/// previous test's scenario routine rather than rare.
#[test]
fn saving_leaves_no_partial_file_behind() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("heartwood.state");
    let file = StateFile::at(path.clone());

    file.save(&locked_snapshot()).expect("first save");
    for n in 0..20 {
        let mut snap = locked_snapshot();
        snap.taken_at = Ts(n);
        file.save(&snap).expect("save");
        // After every save the file must parse: no window where it is partial.
        let text = std::fs::read_to_string(&path).expect("read");
        serde_json::from_str::<SafetySnapshot>(&text)
            .unwrap_or_else(|e| panic!("save {n} left an unparseable file: {e}"));
    }

    // And no temporary files are left lying around for the next start to find.
    let strays: Vec<_> = std::fs::read_dir(dir.path())
        .expect("read dir")
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n != "heartwood.state")
        .collect();
    assert!(strays.is_empty(), "left behind: {strays:?}");
}

/// The daily budget has to survive a restart, or a hub that restarts twice a
/// day waters three times its allowance (SAF-003).
#[test]
fn the_daily_budget_survives_a_restart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let file = StateFile::at(dir.path().join("heartwood.state"));
    let mut snap = locked_snapshot();
    snap.lockout = None;
    snap.wet_sensors.clear();
    snap.usage = vec![ValveUsage {
        valve: ValveId(1),
        day: 20_370,
        used_s: 50 * MINUTE,
    }];
    file.save(&snap).expect("save");

    let Restored::Resumed { heartwood, .. } = file
        .restore(config(), Ts(20_370 * 86_400 + 1_000))
        .expect("restore")
    else {
        panic!("expected a resumed hub");
    };
    // Budget is 60 min by default and 50 are already spent, so a 15-minute run
    // must be cut short rather than granted in full.
    let snap2 = heartwood.snapshot(Ts(20_370 * 86_400 + 1_000));
    let used = snap2
        .usage
        .iter()
        .find(|u| u.valve == ValveId(1))
        .map(|u| u.used_s)
        .unwrap_or(0);
    assert_eq!(used, 50 * MINUTE, "the spent budget was forgotten");
}
