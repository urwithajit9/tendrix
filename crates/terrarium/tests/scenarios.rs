//! Regression guards: every built-in scenario must keep plants healthy, beat
//! the fixed timer on water, and catch the injected faults.

use tendrix_terrarium::run::{run_baseline, run_tendrix};
use tendrix_terrarium::scenarios;

#[test]
fn tendrix_keeps_every_zone_healthy_and_saves_water() {
    for sc in scenarios::all() {
        let t = run_tendrix(&sc);
        let b = run_baseline(&sc);
        for (bed, stats) in sc.beds.iter().zip(&t.beds) {
            assert_eq!(
                stats.dry_stress_s, 0,
                "{}: {} was too dry",
                sc.key, bed.name
            );
            assert_eq!(
                stats.waterlogged_s, 0,
                "{}: {} was waterlogged",
                sc.key, bed.name
            );
            assert!(
                stats.drained_l < 0.5,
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
