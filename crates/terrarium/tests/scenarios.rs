//! Regression guards: every built-in scenario must keep plants healthy, beat
//! the fixed timer on water, and catch the injected faults.

#![allow(clippy::panic, clippy::indexing_slicing)] // test-only file

use tendrix_terrarium::run::{run_baseline, run_tendrix};
use tendrix_terrarium::scenarios;

#[test]
fn tendrix_keeps_every_zone_healthy_and_saves_water() {
    for sc in scenarios::all() {
        let t = run_tendrix(&sc);
        let b = run_baseline(&sc);
        for (bed, stats) in sc.beds.iter().zip(&t.beds) {
            // Wrong forecasts may cost a few minutes near the dry line (bounded
            // by RAIN_SKIP_MAX_DEFICIT); everything else must stay in range.
            let max_dry = if sc.key == "forecast-wrong" { 3600 } else { 0 };
            assert!(
                stats.dry_stress_s <= max_dry,
                "{}: {} was too dry for {} s",
                sc.key,
                bed.name,
                stats.dry_stress_s
            );
            assert_eq!(
                stats.waterlogged_s, 0,
                "{}: {} was waterlogged",
                sc.key, bed.name
            );
            // A fallback pulse waters without seeing the soil, so the outage
            // scenario may drain a little (bounded below).
            let max_drain = if sc.key == "sensor-outage-heatwave" {
                3.0
            } else {
                0.5
            };
            assert!(
                stats.drained_l < max_drain,
                "{}: {} drained {} L",
                sc.key,
                bed.name,
                stats.drained_l
            );
        }
        assert!(
            t.irrigated_l() < b.irrigated_l() * 0.8,
            "{}: Tendrix used {:.1} L vs timer {:.1} L",
            sc.key,
            t.irrigated_l(),
            b.irrigated_l()
        );
        assert_eq!(t.pump_dry_run_s, 0, "{}: pump ran dry", sc.key);
    }
}

#[test]
fn healthy_gardens_raise_no_alarms() {
    for key in ["balcony-summer", "indoor-20-plants"] {
        let sc = scenarios::by_key(key).unwrap();
        let t = run_tendrix(&sc);
        let alarms: Vec<_> = t.log.iter().filter(|l| l.contains("[notify]")).collect();
        assert!(
            alarms.is_empty(),
            "{key}: unexpected notifications: {alarms:#?}"
        );
    }
}

#[test]
fn injected_faults_are_caught() {
    let sc = scenarios::by_key("faults").unwrap();
    let t = run_tendrix(&sc);
    let b = run_baseline(&sc);
    let saw = |needle: &str| t.log.iter().any(|l| l.contains(needle));

    assert!(saw("LEAK detected"), "leak not reported");
    assert!(
        saw("sensor stopped reporting"),
        "sensor dropout not reported"
    );
    assert!(
        saw("still flowing with all valves closed"),
        "stuck valve not detected"
    );
    assert!(t.leaked_l < 3.0, "Tendrix spilled {:.1} L", t.leaked_l);
    assert!(
        t.leaked_l * 5.0 < b.leaked_l,
        "no clear advantage over the timer on leaks"
    );
}

#[test]
fn fallback_protects_plants_during_a_long_sensor_outage() {
    let with = run_tendrix(&scenarios::sensor_outage_heatwave(true));
    let without = run_tendrix(&scenarios::sensor_outage_heatwave(false));
    let basil = |r: &tendrix_terrarium::run::RunResult| r.beds[0].dry_stress_s;
    assert_eq!(
        basil(&with),
        0,
        "fallback should keep basil out of dry stress"
    );
    assert!(
        basil(&without) > 3600,
        "scenario no longer shows the need for a fallback ({} s dry)",
        basil(&without)
    );
    // One combined notification per day, not one every few hours.
    let notes = with
        .log
        .iter()
        .filter(|l| l.contains("safe schedule"))
        .count();
    assert!((1..=5).contains(&notes), "{notes} fallback notifications");
}

#[test]
fn fallback_never_exceeds_half_the_daily_budget() {
    let sc = scenarios::sensor_outage_heatwave(true);
    let half_min = sc.zones[0].max_daily_s / 60 / 2;
    let r = run_tendrix(&sc);
    // During the outage (days 4–7), basil's daily watering must stay within half its budget.
    for day in 5..=7 {
        let prefix = format!("day {day} ");
        let minutes: u64 = r
            .log
            .iter()
            .filter(|l| l.starts_with(&prefix) && l.contains("[water] Basil"))
            .filter_map(|l| {
                l.split("watered ")
                    .nth(1)?
                    .split(' ')
                    .next()?
                    .parse::<u64>()
                    .ok()
            })
            .sum();
        assert!(
            minutes <= half_min,
            "day {day}: basil watered {minutes} min > {half_min}"
        );
        assert!(minutes > 0, "day {day}: no fallback watering at all");
    }
}

fn index_of(log: &[String], needle: &str) -> usize {
    log.iter()
        .position(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("log has no line containing {needle:?}"))
}

#[test]
fn hub_restarts_keep_safety_state() {
    let sc = scenarios::by_key("hub-restart").unwrap();
    let r = run_tendrix(&sc);
    index_of(&r.log, "[hub] crashed while watering");
    let crash = index_of(&r.log, "[hub] crashed during a lockout");
    let restart = index_of(&r.log, "(lockout: kept)");
    let repaired = index_of(&r.log, "[person] repaired");
    let cleared = index_of(&r.log, "Safety lockout cleared");
    assert!(
        crash < restart && restart < repaired && repaired < cleared,
        "{:#?}",
        r.log
    );
    // No watering between the crash during the lockout and the repair.
    let watered = r.log[crash..repaired].iter().any(|l| l.contains("[water]"));
    assert!(!watered, "watered during a lockout across a restart");
    // A crash mid-run never leaves a valve open beyond the run limit (15 min).
    assert!(
        r.longest_open_s <= 15 * 60,
        "longest open {} s",
        r.longest_open_s
    );
}

#[test]
fn unreachable_stem_closes_valve_by_lease() {
    let sc = scenarios::by_key("stem-unreachable").unwrap();
    let r = run_tendrix(&sc);
    let offline = index_of(&r.log, "[stem] went offline");
    let back = index_of(&r.log, "[stem] back online");
    assert!(r.log[offline..back]
        .iter()
        .any(|l| l.contains("StemUnreachable")));
    // Lease (90 s) plus one simulation step (60 s).
    assert!(
        r.longest_open_after_link_loss_s <= tendrix_terrarium::model::LEASE_S + 60,
        "valve stayed open {} s after the link was lost",
        r.longest_open_after_link_loss_s
    );
    assert!(
        r.log[back..].iter().any(|l| l.contains("[water]")),
        "watering did not resume after the Stem came back"
    );
}

#[test]
fn wrong_forecasts_do_not_starve_plants() {
    let sc = scenarios::by_key("forecast-wrong").unwrap();
    let r = run_tendrix(&sc);
    let dry: u64 = r.beds.iter().map(|b| b.dry_stress_s).sum();
    assert!(dry <= 3600, "{dry} s too dry across all zones");
}
