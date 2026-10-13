//! `trowel flow-test <zone>` (P1-T13, HUB-071).
//!
//! The installer opens a zone for a minute, watches the meter, and writes what
//! it saw into `heartwood.toml` as `expected_lpm`.
//!
//! **That number is a safety input, not a convenience.** SAF-025 scales
//! Heartwood's flow thresholds by it: `no_flow_lpm` and `unexpected_flow_lpm`
//! are both derived from what a zone is supposed to draw. Write a value that
//! is too high and a genuinely blocked line still looks like it is flowing;
//! too low and every run raises an unexpected-flow alarm. A flow test that
//! returns a confident wrong number is therefore worse than one that returns
//! nothing, and most of what follows is about refusing to guess.

#![allow(clippy::expect_used, clippy::panic)]

use tendrix_seed::time::Ts;
use tendrix_seed::ValveId;
use tendrix_trowel::flow::{self, Inconclusive, Measurement, Sample};

/// Samples one every five seconds, as FW-056 reports while an output is on.
fn series(values: &[f32]) -> Vec<Sample> {
    values
        .iter()
        .enumerate()
        .map(|(i, lpm)| Sample {
            at: Ts(1_000 + (i as u64) * 5),
            lpm: *lpm,
        })
        .collect()
}

const OPENED: Ts = Ts(1_000);

fn lpm(m: &Measurement) -> f32 {
    match m {
        Measurement::Measured { lpm, .. } => *lpm,
        Measurement::Inconclusive(r) => panic!("inconclusive: {r:?}"),
    }
}

// ---------------------------------------------------------------------------
// Measuring
// ---------------------------------------------------------------------------

#[test]
fn a_steady_line_measures_what_it_is_flowing() {
    let m = flow::measure(&series(&[1.6; 14]), OPENED);
    assert!((lpm(&m) - 1.6).abs() < 0.01, "measured {}", lpm(&m));
}

/// The first seconds are the valve opening and the line filling. Including
/// them drags the answer down — here the naive mean is 1.33 against a true
/// 1.6, a 17 % error, which is already outside the ±5 % the task asks for.
#[test]
fn the_fill_period_is_not_part_of_the_measurement() {
    let mut values = vec![0.0, 0.0, 0.4, 1.1];
    values.extend([1.6; 10]);
    let naive: f32 = values.iter().sum::<f32>() / values.len() as f32;
    assert!(
        (naive - 1.6).abs() > 0.16,
        "this test is not testing anything: the naive mean is already {naive}"
    );

    let m = flow::measure(&series(&values), OPENED);
    assert!(
        (lpm(&m) - 1.6).abs() < 0.08,
        "measured {} with the fill period included",
        lpm(&m)
    );
}

/// One bad reading — a meter glitch, a pressure transient — must not move the
/// answer by much. A mean would; the measurement uses the median.
#[test]
fn a_single_spike_does_not_move_the_answer() {
    let mut values = vec![1.6; 14];
    values[7] = 11.0;
    let m = flow::measure(&series(&values), OPENED);
    assert!(
        (lpm(&m) - 1.6).abs() < 0.05,
        "one spike moved the measurement to {}",
        lpm(&m)
    );
}

/// Nothing flowed. The zone is not plumbed, the supply is off, or the valve
/// did not open — and in every one of those cases writing `0.0` would disable
/// no-flow detection for that zone (SAF-024).
#[test]
fn no_flow_is_inconclusive_rather_than_zero() {
    let m = flow::measure(&series(&[0.0; 14]), OPENED);
    assert!(
        matches!(m, Measurement::Inconclusive(Inconclusive::NoFlow { .. })),
        "a dead line measured as {m:?}"
    );
}

/// A reading that swings between 0.4 and 3.0 is not a flow rate; it is a
/// symptom. Averaging it produces a plausible-looking number with no meaning.
#[test]
fn an_unsteady_line_is_inconclusive() {
    let m = flow::measure(
        &series(&[
            0.4, 3.0, 0.5, 2.8, 0.6, 3.1, 0.4, 2.9, 0.5, 3.0, 0.6, 2.7, 0.4, 3.0,
        ]),
        OPENED,
    );
    assert!(
        matches!(
            m,
            Measurement::Inconclusive(Inconclusive::TooVariable { .. })
        ),
        "an unsteady line measured as {m:?}"
    );
}

/// The meter stopped reporting halfway through. Fewer readings than the test
/// is built on means the answer is not the one the test was designed to give.
#[test]
fn too_few_readings_is_inconclusive() {
    let m = flow::measure(&series(&[0.0, 0.0, 1.6]), OPENED);
    assert!(
        matches!(
            m,
            Measurement::Inconclusive(Inconclusive::TooFewSamples { .. })
        ),
        "three readings measured as {m:?}"
    );
}

/// Readings from before the valve opened belong to whatever ran last.
#[test]
fn readings_from_before_the_valve_opened_are_ignored() {
    let mut samples = vec![
        Sample {
            at: Ts(900),
            lpm: 9.0,
        },
        Sample {
            at: Ts(950),
            lpm: 9.0,
        },
    ];
    samples.extend(series(&[1.6; 14]));
    let m = flow::measure(&samples, OPENED);
    assert!(
        (lpm(&m) - 1.6).abs() < 0.05,
        "readings from before the test moved it to {}",
        lpm(&m)
    );
}

// ---------------------------------------------------------------------------
// Writing it back
// ---------------------------------------------------------------------------

const CONFIG: &str = r#"# The balcony hub. Hand-edited; mind the comments.
supply = "mains_master"
max_run_s = 1200

# Basil, by the window.
[[valve]]
id = 1
stem = "stem-a"
output = 1

[[valve]]
id = 2
stem = "stem-a"
output = 2
expected_lpm = 9.9   # measured badly in June

[master]
stem = "stem-a"
output = 5
"#;

#[test]
fn the_measurement_is_written_to_the_right_valve() {
    let out = flow::set_expected_lpm(CONFIG, ValveId(1), 1.62).expect("write");
    let parsed = tendrix_hub_common::config::parse_heartwood(&out).expect("still valid");
    assert_eq!(
        parsed.config.expected_lpm.get(&ValveId(1)).copied(),
        Some(1.62)
    );
    // And the other valve is untouched.
    assert_eq!(
        parsed.config.expected_lpm.get(&ValveId(2)).copied(),
        Some(9.9)
    );
}

#[test]
fn an_existing_value_is_replaced() {
    let out = flow::set_expected_lpm(CONFIG, ValveId(2), 2.4).expect("write");
    let parsed = tendrix_hub_common::config::parse_heartwood(&out).expect("still valid");
    assert_eq!(
        parsed.config.expected_lpm.get(&ValveId(2)).copied(),
        Some(2.4)
    );
}

/// Someone wrote those comments while standing in their garden working out
/// which valve was which. Rewriting the file through a serializer would throw
/// them away, and they would not be reconstructable.
#[test]
fn comments_and_layout_survive() {
    let out = flow::set_expected_lpm(CONFIG, ValveId(1), 1.62).expect("write");
    for kept in [
        "# The balcony hub. Hand-edited; mind the comments.",
        "# Basil, by the window.",
    ] {
        assert!(out.contains(kept), "{kept:?} was lost:\n{out}");
    }
}

#[test]
fn a_valve_that_is_not_in_the_file_is_an_error() {
    assert!(
        flow::set_expected_lpm(CONFIG, ValveId(99), 1.6).is_err(),
        "a measurement was written for a valve that does not exist"
    );
}

/// `expected_lpm` must stay something `config::parse_heartwood` accepts —
/// it rejects a non-positive or non-finite rate, and a file the hub refuses
/// to load would stop watering at the next restart.
#[test]
fn a_rate_the_hub_would_reject_is_never_written() {
    for bad in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        assert!(
            flow::set_expected_lpm(CONFIG, ValveId(1), bad).is_err(),
            "{bad} was written as a flow rate"
        );
    }
}
