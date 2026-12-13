//! Reading the hub's backlog out of Rings and onto the wire (HUB-052).
//!
//! The one piece of Pollen's uplink that cannot be pure: it owns the
//! promise that a reading is uploaded exactly once across a crash, and
//! that promise lives in the database.
//!
//! The rule it exists to keep is that **the cursor moves after the
//! broker takes the batch, never before**. Advancing when a batch is
//! read, or when it is handed to the session, would lose a day of
//! history to one badly-timed restart — and no test of the happy path
//! can tell the two apart, which is why [`Replay::sent`] is a separate
//! call rather than something [`Replay::top_up`] does for you.

use std::collections::VecDeque;

use tendrix_genome::v1 as pb;
use tendrix_rings::{Reading, ReadingCursor, ReadingKind, Rings, RingsError};

use crate::uplink::{Uplink, MAX_READINGS};

/// How a backlog batch is matched to the position it covers.
///
/// A counter rather than the cursor itself: [`Uplink`] stays a pure
/// module that has never heard of Rings, and this is the only thing that
/// has to know both.
#[derive(Debug)]
pub struct Replay {
    stream: String,
    /// Batches queued with the uplink and not yet confirmed sent, oldest
    /// first. Short — the uplink is topped up as it drains.
    in_flight: VecDeque<(u64, ReadingCursor)>,
    next_mark: u64,
}

impl Replay {
    #[must_use]
    pub fn new(stream: &str) -> Self {
        Self {
            stream: stream.to_owned(),
            in_flight: VecDeque::new(),
            next_mark: 0,
        }
    }

    /// Queues the next batch of the backlog with `up`, and returns how
    /// many readings that was.
    ///
    /// Zero means the stream is drained — everything Rings holds for it
    /// has been confirmed sent.
    ///
    /// # Errors
    /// If Rings cannot be read.
    pub async fn top_up(&mut self, rings: &Rings, up: &mut Uplink) -> Result<usize, RingsError> {
        // One unconfirmed batch at a time. Reading further ahead would
        // mean a second batch of the *same* readings, because nothing
        // has moved the cursor past the first yet.
        if !self.in_flight.is_empty() {
            return Ok(0);
        }
        let pending = rings.pending_readings(&self.stream, batch_limit()).await?;
        let readings = whole_frames(&pending);
        let Some(last) = readings.last() else {
            return Ok(0);
        };

        let mark = self.next_mark;
        self.next_mark = self.next_mark.wrapping_add(1);
        self.in_flight.push_back((mark, ReadingCursor::of(last)));

        let queued = readings.len();
        up.batch(frames(readings), Some(mark));
        Ok(queued)
    }

    /// Records that the message carrying `mark` reached the broker.
    ///
    /// `None` — a live telemetry batch or an event — moves nothing. So
    /// does a mark this replay did not issue.
    ///
    /// # Errors
    /// If the cursor cannot be written.
    pub async fn sent(&mut self, rings: &Rings, mark: Option<u64>) -> Result<(), RingsError> {
        let Some(mark) = mark else { return Ok(()) };
        let Some(at) = self.take(mark) else {
            return Ok(());
        };
        rings.set_reading_cursor(&self.stream, at).await
    }

    /// Whether anything is queued and unconfirmed.
    #[must_use]
    pub fn is_waiting(&self) -> bool {
        !self.in_flight.is_empty()
    }

    /// Forgets every unconfirmed batch, so the next [`Replay::top_up`]
    /// reads them again.
    ///
    /// For a dropped connection: the batches were handed to a session
    /// that no longer exists, and the cursor never moved, so Rings still
    /// has them. Without this the replay would wait for a confirmation
    /// that can no longer arrive.
    pub fn connection_lost(&mut self) {
        self.in_flight.clear();
    }

    fn take(&mut self, mark: u64) -> Option<ReadingCursor> {
        let at = self.in_flight.iter().position(|(m, _)| *m == mark)?;
        self.in_flight.remove(at).map(|(_, cursor)| cursor)
    }
}

/// Rings' batch size for a replay.
///
/// The same two hundred HUB-051 uses for live telemetry, so one message
/// means the same thing whether the hub is catching up or keeping up.
const fn batch_limit() -> u32 {
    MAX_READINGS as u32
}

/// A full page without the frame it may have cut in half; the next page
/// starts with that frame. A page that is one single frame is kept whole.
fn whole_frames(page: &[Reading]) -> &[Reading] {
    let Some(last) = page.last().filter(|_| page.len() >= MAX_READINGS) else {
        return page;
    };
    match page.iter().rposition(|r| !same_frame(r, last)) {
        Some(end) => page.get(..=end).unwrap_or(page),
        None => page,
    }
}

fn same_frame(a: &Reading, b: &Reading) -> bool {
    (a.at, a.sensor) == (b.at, b.sensor)
}

/// The frames these rows came from.
///
/// Rings stores one row per value. Sent one per row, the fields a row does
/// not have go out as NaN, and Canopy refuses a frame with a NaN in it: it
/// would drop every temperature, humidity, light and CO2 value.
fn frames(readings: &[Reading]) -> Vec<pb::Telemetry> {
    let mut out: Vec<pb::Telemetry> = Vec::new();
    let mut previous: Option<&Reading> = None;
    for r in readings {
        let joined = previous.is_some_and(|p| same_frame(p, r))
            && out.last_mut().is_some_and(|frame| join(frame, r));
        if !joined {
            out.push(telemetry_of(r));
        }
        previous = Some(r);
    }
    out
}

/// Puts `r` into `frame` if that is the kind of frame it belongs to. Rows
/// arrive ordered by kind, so a frame's own rows are next to each other.
fn join(frame: &mut pb::Telemetry, r: &Reading) -> bool {
    match (&mut frame.reading, r.kind) {
        (Some(pb::telemetry::Reading::Soil(s)), ReadingKind::SoilTemp) => {
            s.soil_temp_c = Some(r.value);
        }
        (Some(pb::telemetry::Reading::Climate(c)), ReadingKind::Humidity) => {
            c.humidity_pct = r.value;
        }
        (Some(pb::telemetry::Reading::Climate(c)), ReadingKind::Lux) => {
            c.light_lux = Some(r.value);
        }
        (Some(pb::telemetry::Reading::Climate(c)), ReadingKind::Co2) => {
            c.co2_ppm = Some(r.value);
        }
        _ => return false,
    }
    true
}

/// A stored reading as the telemetry Canopy expects.
///
/// Rings keeps `(sensor, kind, value)`; the wire wants the reading in
/// the field that names what it measures. The device id is not stored
/// per reading — Rings is indexed by sensor — so it is left empty rather
/// than invented.
fn telemetry_of(r: &Reading) -> pb::Telemetry {
    let sensor = Some(pb::SensorId {
        value: u32::from(r.sensor.0),
    });
    let reading = match r.kind {
        ReadingKind::Moisture => pb::telemetry::Reading::Soil(pb::SoilReading {
            sensor,
            moisture_pct: r.value,
            soil_temp_c: None,
            ec_ms_cm: None,
        }),
        ReadingKind::SoilTemp => pb::telemetry::Reading::Soil(pb::SoilReading {
            sensor,
            moisture_pct: f32::NAN,
            soil_temp_c: Some(r.value),
            ec_ms_cm: None,
        }),
        ReadingKind::AirTemp => pb::telemetry::Reading::Climate(pb::ClimateReading {
            sensor,
            air_temp_c: r.value,
            humidity_pct: f32::NAN,
            light_lux: None,
            co2_ppm: None,
        }),
        ReadingKind::Humidity => pb::telemetry::Reading::Climate(pb::ClimateReading {
            sensor,
            air_temp_c: f32::NAN,
            humidity_pct: r.value,
            light_lux: None,
            co2_ppm: None,
        }),
        ReadingKind::Lux => pb::telemetry::Reading::Climate(pb::ClimateReading {
            sensor,
            air_temp_c: f32::NAN,
            humidity_pct: f32::NAN,
            light_lux: Some(r.value),
            co2_ppm: None,
        }),
        ReadingKind::Co2 => pb::telemetry::Reading::Climate(pb::ClimateReading {
            sensor,
            air_temp_c: f32::NAN,
            humidity_pct: f32::NAN,
            light_lux: None,
            co2_ppm: Some(r.value),
        }),
        ReadingKind::Flow => pb::telemetry::Reading::Flow(pb::FlowReading {
            lpm: r.value,
            total_l: 0.0,
        }),
        ReadingKind::TankLevel => {
            pb::telemetry::Reading::Tank(pb::TankReading { level_pct: r.value })
        }
        ReadingKind::Leak => pb::telemetry::Reading::Leak(pb::LeakReading {
            sensor,
            wet: r.value != 0.0,
        }),
        // Battery and RSSI are properties of the device that reported,
        // not measurements of the garden; they ride on the envelope.
        ReadingKind::Battery | ReadingKind::Rssi => {
            return pb::Telemetry {
                at: r.at.0,
                battery_mv: battery_mv(r),
                rssi_dbm: rssi_dbm(r),
                ..pb::Telemetry::default()
            }
        }
    };
    pb::Telemetry {
        at: r.at.0,
        reading: Some(reading),
        ..pb::Telemetry::default()
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn battery_mv(r: &Reading) -> u32 {
    match r.kind {
        ReadingKind::Battery if r.value >= 0.0 => r.value as u32,
        _ => 0,
    }
}

#[allow(clippy::cast_possible_truncation)]
fn rssi_dbm(r: &Reading) -> i32 {
    match r.kind {
        ReadingKind::Rssi => r.value as i32,
        _ => 0,
    }
}
