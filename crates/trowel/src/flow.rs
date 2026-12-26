//! `trowel flow-test <zone>` — measuring what a zone really flows (HUB-071).
//!
//! The installer opens one zone for a minute, watches the meter, and writes
//! the result into `heartwood.toml` as `expected_lpm`.
//!
//! **That number is a safety input.** SAF-025 scales Heartwood's flow
//! thresholds by it: both `no_flow_lpm` and `unexpected_flow_lpm` are derived
//! from what a zone is supposed to draw. Write a value that is too high and a
//! blocked line still looks like it is flowing, so SAF-024's no-flow latch
//! never fires; too low and every ordinary run raises an unexpected-flow
//! alarm and locks the hub out.
//!
//! So a flow test that returns a confident wrong number is worse than one
//! that returns nothing, and most of this module is about refusing to guess:
//! the fill period is excluded, the median is used rather than the mean, and
//! a line that is dead or unsteady is reported as inconclusive rather than
//! averaged into something plausible.

use tendrix_seed::time::{Secs, Ts};
use tendrix_seed::ValveId;

/// One flow reading while the valve was open.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub at: Ts,
    pub lpm: f32,
}

/// How long after opening before readings count. A solenoid takes a moment to
/// open and the line takes longer to fill; including that drags the answer
/// down by more than the ±5 % the measurement is held to.
pub const SETTLE_S: Secs = 15;

/// HUB-071: the valve is held open this long.
pub const RUN_S: Secs = 60;

/// Below this, nothing is flowing.
pub const MIN_FLOW_LPM: f32 = 0.05;

/// Fewest readings the answer may rest on. At FW-056's 5 s cadence a 60 s run
/// gives about nine after the fill period, so this is a floor for a meter
/// that stopped reporting rather than a tight bound.
pub const MIN_SAMPLES: usize = 6;

/// How much the middle half of the readings may spread, as a fraction of the
/// median, before the line is called unsteady.
pub const MAX_SPREAD: f32 = 0.25;

/// Why no number could be given.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Inconclusive {
    TooFewSamples {
        got: usize,
        need: usize,
    },
    /// Nothing flowed: the zone is not plumbed, the supply is off, or the
    /// valve did not open. Writing `0.0` would disable no-flow detection for
    /// this zone (SAF-024), so nothing is written.
    NoFlow {
        median: f32,
    },
    /// The readings swing too much to mean anything. Averaging them would
    /// produce a plausible-looking number with nothing behind it.
    TooVariable {
        median: f32,
        spread: f32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Measurement {
    Measured { lpm: f32, samples: usize },
    Inconclusive(Inconclusive),
}

impl core::fmt::Display for Measurement {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Measured { lpm, samples } => {
                write!(f, "{lpm:.2} L/min over {samples} readings")
            }
            Self::Inconclusive(Inconclusive::TooFewSamples { got, need }) => write!(
                f,
                "only {got} usable readings, need {need}: is the flow meter reporting?"
            ),
            Self::Inconclusive(Inconclusive::NoFlow { .. }) => write!(
                f,
                "no flow: check the supply, the master valve and this zone's plumbing"
            ),
            Self::Inconclusive(Inconclusive::TooVariable { median, spread }) => write!(
                f,
                "flow is unsteady ({:.0} % swing around {median:.2} L/min): check for air or a partial blockage",
                spread * 100.0
            ),
        }
    }
}

/// Works out a zone's flow rate from what the meter reported.
#[must_use]
pub fn measure(samples: &[Sample], opened_at: Ts) -> Measurement {
    let from = Ts(opened_at.0.saturating_add(SETTLE_S));
    let mut usable: Vec<f32> = samples
        .iter()
        .filter(|s| s.at >= from && s.lpm.is_finite())
        .map(|s| s.lpm)
        .collect();

    if usable.len() < MIN_SAMPLES {
        return Measurement::Inconclusive(Inconclusive::TooFewSamples {
            got: usable.len(),
            need: MIN_SAMPLES,
        });
    }

    usable.sort_by(f32::total_cmp);
    let median = percentile(&usable, 50);

    if median < MIN_FLOW_LPM {
        return Measurement::Inconclusive(Inconclusive::NoFlow { median });
    }

    // The interquartile range, not the full range: one meter glitch must not
    // condemn an otherwise steady line, which is also why the answer is the
    // median rather than the mean.
    let spread = (percentile(&usable, 75) - percentile(&usable, 25)) / median;
    if spread > MAX_SPREAD {
        return Measurement::Inconclusive(Inconclusive::TooVariable { median, spread });
    }

    Measurement::Measured {
        lpm: median,
        samples: usable.len(),
    }
}

/// `sorted` must be sorted. Nearest-rank, which needs no interpolation and
/// cannot invent a value that was never measured.
fn percentile(sorted: &[f32], p: usize) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = (sorted.len() * p / 100).min(sorted.len() - 1);
    sorted.get(index).copied().unwrap_or(0.0)
}

#[derive(Debug, thiserror::Error)]
pub enum FlowError {
    #[error("{0} is not a flow rate the hub would accept")]
    NotARate(f32),
    #[error("heartwood.toml has no [[valve]] with id = {0}")]
    UnknownValve(u16),
    #[error("heartwood.toml is not valid TOML: {0}")]
    Syntax(#[from] toml_edit::TomlError),
}

/// Writes `lpm` into the `[[valve]]` block for `valve`, returning the new file.
///
/// Edited in place rather than re-serialized. `heartwood.toml` is a file a
/// person edits by hand — the comments in it say which valve is which bed, and
/// a serializer round-trip would throw them away with no way to get them back.
///
/// # Errors
/// If the rate is one the hub would refuse, the file does not parse, or it has
/// no valve with that id.
pub fn set_expected_lpm(config: &str, valve: ValveId, lpm: f32) -> Result<String, FlowError> {
    // The same check `config::parse_heartwood` applies. Writing a value the
    // hub rejects would leave a file that stops it starting, and the symptom
    // would appear at the next restart rather than now.
    if !lpm.is_finite() || lpm <= 0.0 {
        return Err(FlowError::NotARate(lpm));
    }

    let mut doc: toml_edit::DocumentMut = config.parse()?;
    let mut written = false;
    {
        let valves = doc
            .get_mut("valve")
            .and_then(toml_edit::Item::as_array_of_tables_mut)
            .ok_or(FlowError::UnknownValve(valve.0))?;
        for table in valves.iter_mut() {
            if table.get("id").and_then(|i| i.as_integer()) == Some(i64::from(valve.0)) {
                // Three decimals: enough for the smallest drip line worth
                // measuring, and short enough that the file stays readable
                // rather than acquiring a seventeen-digit float.
                let rounded = (f64::from(lpm) * 1000.0).round() / 1000.0;
                table["expected_lpm"] = toml_edit::value(rounded);
                written = true;
                break;
            }
        }
    }
    if written {
        Ok(doc.to_string())
    } else {
        Err(FlowError::UnknownValve(valve.0))
    }
}

/// Pulls a flow reading out of a telemetry message, if it is one.
///
/// Shared with the orchestration loop and with the devsim end-to-end test, so
/// the test measures what the command measures rather than a parallel
/// decoding nobody uses.
#[must_use]
pub fn sample_from(
    topics: &tendrix_hub_common::Topics,
    msg: &tendrix_hub_common::bus::Incoming,
    at: Ts,
) -> Option<Sample> {
    use prost::Message as _;
    use tendrix_genome::v1;

    topics.device_in(&msg.topic)?;
    if msg.topic.ends_with("/ack") || msg.topic.ends_with("/info") {
        return None;
    }
    let t = v1::Telemetry::decode(msg.payload.as_slice()).ok()?;
    match t.reading? {
        v1::telemetry::Reading::Flow(f) => Some(Sample {
            // The frame's own timestamp when it has one: a reading queued
            // behind a slow broker still belongs to the moment it was taken.
            at: if t.at == 0 { at } else { Ts(t.at) },
            lpm: f.lpm,
        }),
        _ => None,
    }
}

/// The request that starts a flow test: a manual run of one zone, asked of
/// Cambium.
///
/// Trowel does not open the valve. It asks for a watering run exactly as the
/// app does, and Heartwood applies every limit to it (SAF-033) — a diagnostic
/// tool that could drive a valve directly would be a hole in SAF-001 with a
/// friendly name on it.
#[must_use]
pub fn water_request(zone: tendrix_seed::ZoneId, now: Ts, run_s: Secs) -> Vec<u8> {
    use prost::Message as _;
    use tendrix_genome::v1;

    v1::CambiumCommand {
        at: now.0,
        command_id: String::new(),
        kind: Some(v1::cambium_command::Kind::WaterNow(
            v1::cambium_command::WaterNow {
                zone: Some(v1::ZoneId {
                    value: u32::from(zone.0),
                }),
                duration_s: run_s,
            },
        )),
    }
    .encode_to_vec()
}
