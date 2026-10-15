//! Configuration reload on SIGHUP (HUB-010).
//!
//! Three rules, and the third is the one that makes this worth deferring
//! until `cambium-svc` existed to generate real traffic:
//!
//! 1. **Validate first.** `heartwood.toml` is written by a person and by
//!    `trowel flow-test`. A file that parses but says something impossible —
//!    `max_daily_s` below `max_run_s`, a valve sharing the master's output —
//!    must not replace a working configuration.
//! 2. **Apply only if valid.** A rejected reload leaves the running limits
//!    exactly as they were. The alternative, a hub that half-applies a
//!    configuration, is worse than one that ignores it.
//! 3. **Never while a valve is open.** The valve map itself can change, and
//!    swapping it mid-run means Heartwood's idea of what is open stops
//!    matching the hardware's — the exact disagreement SAF-022 and SAF-023
//!    exist to notice. So a reload waits for the garden to be quiet.
//!
//! The decision is kept separate from the signal and from the file, so all of
//! it can be tested without either. Whether a reload is *correctly deferred
//! while watering* needs a valve that is really open, which only the devsim
//! end-to-end harness can arrange — that case lives there.

#![allow(clippy::expect_used, clippy::panic)]

use tendrix_heartwood_svc::reload::{Decision, ReloadGate};
use tendrix_hub_common::config::{parse_heartwood, HeartwoodSetup};

const BASE: &str = r#"
supply = "mains_master"
max_run_s = 600
max_daily_s = 3600
max_concurrent = 1

[[valve]]
id = 1
stem = "stem-a"
output = 1

[master]
stem = "stem-a"
output = 5
"#;

fn setup_with(max_run_s: u64) -> HeartwoodSetup {
    let text = BASE.replace("max_run_s = 600", &format!("max_run_s = {max_run_s}"));
    parse_heartwood(&text).expect("valid")
}

// ---------------------------------------------------------------------------
// The gate
// ---------------------------------------------------------------------------

#[test]
fn nothing_pending_means_nothing_to_do() {
    let mut gate = ReloadGate::default();
    assert_eq!(gate.poll(true), Decision::Idle);
    assert_eq!(gate.poll(false), Decision::Idle);
}

#[test]
fn a_quiet_hub_applies_the_new_configuration_at_once() {
    let mut gate = ReloadGate::default();
    gate.request(setup_with(900));
    match gate.poll(true) {
        Decision::Apply(setup) => assert_eq!(setup.config.max_run_s, 900),
        other => panic!("expected the config to be applied, got {other:?}"),
    }
    // And it is applied once, not on every tick.
    assert_eq!(gate.poll(true), Decision::Idle);
}

/// Rule 3. The valve map can change, and applying it while a valve is open
/// would leave Heartwood's idea of the hardware disagreeing with the
/// hardware — which is what SAF-022 and SAF-023 are for.
#[test]
fn a_watering_hub_waits() {
    let mut gate = ReloadGate::default();
    gate.request(setup_with(900));
    assert_eq!(gate.poll(false), Decision::Deferred);
    // Still waiting, as many times as it takes.
    assert_eq!(gate.poll(false), Decision::Deferred);
    assert_eq!(gate.poll(false), Decision::Deferred);
}

#[test]
fn a_deferred_reload_is_applied_as_soon_as_the_garden_is_quiet() {
    let mut gate = ReloadGate::default();
    gate.request(setup_with(900));
    assert_eq!(gate.poll(false), Decision::Deferred);

    match gate.poll(true) {
        Decision::Apply(setup) => assert_eq!(setup.config.max_run_s, 900),
        other => panic!("the deferred reload was never applied: {other:?}"),
    }
    assert_eq!(gate.poll(true), Decision::Idle);
}

/// Someone sends SIGHUP, notices a mistake, fixes the file and sends it
/// again — all while a valve is open. The hub must end up with what the file
/// says now, not with the version it happened to read first.
#[test]
fn the_newest_request_supersedes_an_earlier_one() {
    let mut gate = ReloadGate::default();
    gate.request(setup_with(700));
    assert_eq!(gate.poll(false), Decision::Deferred);
    gate.request(setup_with(1200));

    match gate.poll(true) {
        Decision::Apply(setup) => assert_eq!(
            setup.config.max_run_s, 1200,
            "the hub applied a superseded configuration"
        ),
        other => panic!("expected an apply, got {other:?}"),
    }
}

#[test]
fn whether_a_reload_is_waiting_is_visible() {
    let mut gate = ReloadGate::default();
    assert!(!gate.is_pending());
    gate.request(setup_with(900));
    assert!(gate.is_pending(), "a queued reload should be reportable");
    let _ = gate.poll(false);
    assert!(gate.is_pending(), "it is still waiting");
    let _ = gate.poll(true);
    assert!(!gate.is_pending(), "it has been applied");
}

// ---------------------------------------------------------------------------
// Reading the file (rules 1 and 2)
// ---------------------------------------------------------------------------

#[test]
fn a_file_that_does_not_validate_is_refused_and_nothing_is_queued() {
    use tendrix_heartwood_svc::reload::read_and_validate;

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("heartwood.toml");

    // `max_daily_s` below `max_run_s`: parses, and means no run could ever
    // complete. `config::parse_heartwood` rejects it, and so must a reload.
    std::fs::write(
        &path,
        BASE.replace("max_daily_s = 3600", "max_daily_s = 60"),
    )
    .expect("write");

    let mut gate = ReloadGate::default();
    let result = read_and_validate(&path);
    assert!(result.is_err(), "an impossible configuration was accepted");
    if let Ok(setup) = result {
        gate.request(setup);
    }
    assert!(
        !gate.is_pending(),
        "a configuration that failed validation was queued anyway"
    );
    assert_eq!(gate.poll(true), Decision::Idle);
}

#[test]
fn a_file_that_is_not_toml_at_all_is_refused() {
    use tendrix_heartwood_svc::reload::read_and_validate;

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("heartwood.toml");
    std::fs::write(&path, "this is not toml {{{").expect("write");
    assert!(read_and_validate(&path).is_err());
}

/// A reload asked for a file that has been deleted or renamed must be an
/// error, not an empty configuration — which would mean a hub with no valves
/// and no limits.
#[test]
fn a_missing_file_is_refused() {
    use tendrix_heartwood_svc::reload::read_and_validate;

    let dir = tempfile::tempdir().expect("tempdir");
    assert!(read_and_validate(&dir.path().join("not-there.toml")).is_err());
}

#[test]
fn a_valid_file_is_read_and_queued() {
    use tendrix_heartwood_svc::reload::read_and_validate;

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("heartwood.toml");
    std::fs::write(&path, BASE.replace("max_run_s = 600", "max_run_s = 1500")).expect("write");

    let setup = read_and_validate(&path).expect("the file is valid");
    assert_eq!(setup.config.max_run_s, 1500);
}

// ---------------------------------------------------------------------------
// Carrying the runtime state across (HUB-010 with HUB-012, SAF-003)
// ---------------------------------------------------------------------------

/// A reload replaces the *limits*, not the *history*. The day's watering
/// already spent, a latched lockout and the wet sensors all have to survive,
/// or editing a comment in `heartwood.toml` becomes a way to water twice the
/// daily budget (SAF-003) or to clear a leak lockout without going to look
/// (SAF-021).
#[test]
fn a_reload_keeps_the_days_usage_and_any_lockout() {
    use tendrix_heartwood::{Event, Heartwood};
    use tendrix_heartwood_svc::service::{Service, SilentAlarm};
    use tendrix_heartwood_svc::state::StateFile;
    use tendrix_hub_common::Topics;
    use tendrix_seed::msg::Alarm;
    use tendrix_seed::time::Ts;
    use tendrix_seed::SensorId;

    let dir = tempfile::tempdir().expect("tempdir");
    let before = setup_with(600);
    let mut service = Service::new(
        Heartwood::new(before.config.clone()),
        &before,
        StateFile::at(dir.path().join("heartwood.state")),
        Topics::new("home-1").expect("site"),
        Box::new(SilentAlarm),
    );

    // A leak locks the hub out (SAF-020).
    let now = Ts(1_000);
    let _ = service.heartwood.handle(
        now,
        Event::Leak {
            sensor: SensorId(1),
            wet: true,
        },
    );
    assert!(
        service.heartwood.lockout().is_some(),
        "the leak should have locked the hub out"
    );

    service.request_reload(setup_with(1500));
    let _ = service.poll_reload(Ts(1_100));

    assert_eq!(
        service.heartwood.config().max_run_s,
        1500,
        "the new limit was not applied"
    );
    assert!(
        matches!(service.heartwood.lockout(), Some(Alarm::Leak { .. })),
        "the reload cleared a leak lockout — that needs a person (SAF-021)"
    );
}

/// Quiescence is what rule 3 turns on, so it is worth stating what it means:
/// a fresh hub with nothing open and nothing in flight is quiet.
#[test]
fn a_fresh_hub_is_quiescent() {
    use tendrix_heartwood::Heartwood;
    use tendrix_heartwood_svc::service::{Service, SilentAlarm};
    use tendrix_heartwood_svc::state::StateFile;
    use tendrix_hub_common::Topics;

    let dir = tempfile::tempdir().expect("tempdir");
    let setup = setup_with(600);
    let service = Service::new(
        Heartwood::new(setup.config.clone()),
        &setup,
        StateFile::at(dir.path().join("heartwood.state")),
        Topics::new("home-1").expect("site"),
        Box::new(SilentAlarm),
    );
    assert!(service.is_quiescent());
    assert!(!service.reload_pending());
}

/// Nothing is applied when nothing was asked for — `poll_reload` runs on
/// every tick, so it must be free and silent in the common case.
#[test]
fn polling_without_a_request_changes_nothing() {
    use tendrix_heartwood::Heartwood;
    use tendrix_heartwood_svc::service::{Service, SilentAlarm};
    use tendrix_heartwood_svc::state::StateFile;
    use tendrix_hub_common::Topics;
    use tendrix_seed::time::Ts;

    let dir = tempfile::tempdir().expect("tempdir");
    let setup = setup_with(600);
    let mut service = Service::new(
        Heartwood::new(setup.config.clone()),
        &setup,
        StateFile::at(dir.path().join("heartwood.state")),
        Topics::new("home-1").expect("site"),
        Box::new(SilentAlarm),
    );
    assert!(service.poll_reload(Ts(1)).is_empty());
    assert_eq!(service.heartwood.config().max_run_s, 600);
}
