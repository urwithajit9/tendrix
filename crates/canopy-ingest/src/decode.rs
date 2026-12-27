//! What a hub published, turned into rows (spec 06 §6.7, 07 §7.1).
//!
//! Pure: bytes and a topic in, rows out, no database and no clock of its
//! own. That is what lets the awkward cases — a NaN, a device whose clock
//! never got set, a batch of a thousand readings — be tested exhaustively
//! and cheaply, which matters because they are the cases that reach a
//! deployment.
//!
//! The rule running through the refusals: a row that cannot be *read back*
//! usefully is worse than a row that was never written. `avg()` over a
//! column containing NaN is NaN, so one bad float poisons a sensor's hourly
//! aggregate for the life of the site; a reading dated 1970 lands in a
//! chunk the retention policy drops on sight. Both are quiet, and neither
//! shows up anywhere except as a gap somebody notices months later.

use prost::Message as _;
use serde_json::{json, Value};
use tendrix_genome::v1 as pb;
use time::OffsetDateTime;
use uuid::Uuid;

/// Generous: a thousand soil readings is about 40 kB. Beyond this is not a
/// backlog, it is somebody occupying the ingest path.
pub const MAX_PAYLOAD: usize = 1 << 20;

/// Readings older than this are a device whose clock was never set.
/// 2024-01-01, comfortably before Tendrix existed.
const EARLIEST: i64 = 1_704_067_200;
/// How far ahead of Canopy's clock a device may be. A minute absorbs drift;
/// a day is a broken clock, and the reading would sit at the right-hand
/// edge of every chart until real time caught up.
const FUTURE_TOLERANCE: i64 = 300;

/// Which of the three upward topics this is (spec 06 §6.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Telemetry,
    Event,
    State,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DecodeError {
    #[error("the payload is not the message this topic carries")]
    Malformed,
    #[error("the payload is larger than {MAX_PAYLOAD} bytes")]
    TooLarge,
    #[error("there is nothing in it")]
    Empty,
    #[error("a value is not a finite number")]
    NotANumber,
    #[error("the timestamp is not plausible")]
    Timestamp,
}

impl DecodeError {
    /// A short, stable name for the counter this refusal increments.
    #[must_use]
    pub fn reason(self) -> &'static str {
        match self {
            Self::Malformed => "malformed",
            Self::TooLarge => "too_large",
            Self::Empty => "empty",
            Self::NotANumber => "not_a_number",
            Self::Timestamp => "timestamp",
        }
    }
}

/// One measurement, ready for `reading`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    pub at: OffsetDateTime,
    pub sensor_id: i32,
    pub kind: i16,
    pub value: f64,
}

/// What a message said about the device that sent it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceUpdate {
    pub battery_mv: Option<i32>,
    pub rssi: Option<i16>,
}

/// One row for `event`.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub at: OffsetDateTime,
    pub kind: String,
    pub body: Value,
}

/// What a hub says became of a command Canopy sent (P3-T07, CLD-031).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub command_id: String,
    pub at: OffsetDateTime,
    pub ok: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Decoded {
    pub readings: Vec<Reading>,
    pub events: Vec<Event>,
    pub outcomes: Vec<Outcome>,
    pub device: Option<DeviceUpdate>,
    /// Whether `events` holds something a person is to be told, rather than
    /// a record of what happened. Their kinds overlap: a cleared lockout is
    /// both, and must reach a phone once.
    pub notify: bool,
    /// Items dropped individually, for the counter. Always 0 from
    /// [`decode`], which refuses the whole message instead.
    pub rejected: u64,
}

/// `canopy/<site>/up/<stream>` and nothing else.
///
/// EMQX forwards only `canopy/+/up/#`, so anything else arriving means the
/// rule's filter and this function disagree — worth refusing rather than
/// guessing at.
#[must_use]
pub fn route(topic: &str) -> Option<(Uuid, Stream)> {
    let mut parts = topic.split('/');
    let (Some("canopy"), Some(site), Some("up"), Some(stream), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return None;
    };
    let site: Uuid = site.parse().ok()?;
    let stream = match stream {
        "telemetry" => Stream::Telemetry,
        "event" => Stream::Event,
        "state" => Stream::State,
        _ => return None,
    };
    Some((site, stream))
}

/// Decode, refusing the whole message if any part of it is wrong.
///
/// # Errors
/// See [`DecodeError`].
pub fn decode(stream: Stream, payload: &[u8], now: OffsetDateTime) -> Result<Decoded, DecodeError> {
    decode_inner(stream, payload, now, false)
}

/// Decode, dropping individual bad readings and counting them.
///
/// For `up/telemetry` only, and for one reason: a hub's backlog is the
/// message where a single corrupt reading is most likely and losing the
/// other nine hundred and ninety-nine costs the most. Anything structural
/// — unparseable bytes, an empty batch — still refuses the whole message.
///
/// # Errors
/// See [`DecodeError`].
pub fn decode_lenient(
    stream: Stream,
    payload: &[u8],
    now: OffsetDateTime,
) -> Result<Decoded, DecodeError> {
    decode_inner(stream, payload, now, true)
}

fn decode_inner(
    stream: Stream,
    payload: &[u8],
    now: OffsetDateTime,
    lenient: bool,
) -> Result<Decoded, DecodeError> {
    if payload.len() > MAX_PAYLOAD {
        return Err(DecodeError::TooLarge);
    }
    match stream {
        Stream::Telemetry => telemetry(payload, now, lenient),
        Stream::Event => event(payload),
        Stream::State => state(payload, now),
    }
}

fn telemetry(payload: &[u8], now: OffsetDateTime, lenient: bool) -> Result<Decoded, DecodeError> {
    let batch = pb::TelemetryBatch::decode(payload).map_err(|_| DecodeError::Malformed)?;
    if batch.items.is_empty() {
        return Err(DecodeError::Empty);
    }

    let mut out = Decoded::default();
    for item in batch.items {
        match one_telemetry(&item, now) {
            Ok((readings, device)) => {
                out.readings.extend(readings);
                // The last one wins: within a batch these are successive
                // reports from the same device, and the newest is the
                // state worth recording.
                if device.battery_mv.is_some() || device.rssi.is_some() {
                    out.device = Some(device);
                }
            }
            Err(e) => {
                if lenient {
                    out.rejected += 1;
                } else {
                    return Err(e);
                }
            }
        }
    }
    if out.readings.is_empty() {
        return Err(DecodeError::Empty);
    }
    Ok(out)
}

fn one_telemetry(
    item: &pb::Telemetry,
    now: OffsetDateTime,
) -> Result<(Vec<Reading>, DeviceUpdate), DecodeError> {
    let at = timestamp(item.at, now)?;
    let Some(reading) = item.reading.as_ref() else {
        return Err(DecodeError::Empty);
    };

    let mut rows = Vec::new();
    let mut push = |sensor: i32, kind: i16, value: f32| -> Result<(), DecodeError> {
        if !value.is_finite() {
            return Err(DecodeError::NotANumber);
        }
        rows.push(Reading {
            at,
            sensor_id: sensor,
            kind,
            value: f64::from(value),
        });
        Ok(())
    };

    // `HUB_SENSOR = 0` is reserved for hub-wide flow and tank, as Rings
    // reserves it on the hub side.
    match reading {
        pb::telemetry::Reading::Soil(r) => {
            let sensor = sensor_id(r.sensor.as_ref());
            push(sensor, 1, r.moisture_pct)?;
            if let Some(t) = r.soil_temp_c {
                push(sensor, 2, t)?;
            }
        }
        pb::telemetry::Reading::Climate(r) => {
            let sensor = sensor_id(r.sensor.as_ref());
            push(sensor, 3, r.air_temp_c)?;
            push(sensor, 4, r.humidity_pct)?;
            if let Some(lux) = r.light_lux {
                push(sensor, 5, lux)?;
            }
            if let Some(co2) = r.co2_ppm {
                push(sensor, 6, co2)?;
            }
        }
        pb::telemetry::Reading::Leak(r) => {
            push(
                sensor_id(r.sensor.as_ref()),
                11,
                if r.wet { 1.0 } else { 0.0 },
            )?;
        }
        pb::telemetry::Reading::Flow(r) => push(0, 7, r.lpm)?,
        pb::telemetry::Reading::Tank(r) => push(0, 8, r.level_pct)?,
        // Weather is Canopy's own (CLD-004); a hub reporting it would be
        // reporting back what it was told.
        pb::telemetry::Reading::Weather(_) => return Err(DecodeError::Empty),
    }

    let device = DeviceUpdate {
        battery_mv: (item.battery_mv > 0)
            .then(|| i32::try_from(item.battery_mv).unwrap_or(i32::MAX)),
        rssi: (item.rssi_dbm != 0).then(|| i16::try_from(item.rssi_dbm).unwrap_or(0)),
    };
    Ok((rows, device))
}

fn sensor_id(id: Option<&pb::SensorId>) -> i32 {
    id.map_or(0, |s| i32::try_from(s.value).unwrap_or(0))
}

fn timestamp(at: u64, now: OffsetDateTime) -> Result<OffsetDateTime, DecodeError> {
    let at = i64::try_from(at).map_err(|_| DecodeError::Timestamp)?;
    if at < EARLIEST || at > now.unix_timestamp() + FUTURE_TOLERANCE {
        return Err(DecodeError::Timestamp);
    }
    OffsetDateTime::from_unix_timestamp(at).map_err(|_| DecodeError::Timestamp)
}

fn event(payload: &[u8]) -> Result<Decoded, DecodeError> {
    let envelope = pb::CloudEvent::decode(payload).map_err(|_| DecodeError::Malformed)?;
    let Some(event) = envelope.event else {
        return Err(DecodeError::Empty);
    };

    let notify = matches!(event, pb::cloud_event::Event::Notification(_));
    let (at, kind, body) = match event {
        pb::cloud_event::Event::Action(a) => {
            let (kind, body) = action_body(a.kind.as_ref())?;
            (a.at, kind, body)
        }
        pb::cloud_event::Event::Notification(n) => {
            let (kind, zone) = notification_body(n.kind.as_ref())?;
            (n.at, kind, json!({ "zone": zone }))
        }
        pb::cloud_event::Event::CommandOutcome(o) => {
            // Recorded against the `command` row rather than only as an
            // event: CLD-031 promises the app a result for the thing it
            // asked for, and an event stream it has to search is not that.
            let at = OffsetDateTime::from_unix_timestamp(i64::try_from(o.at).unwrap_or(0))
                .map_err(|_| DecodeError::Timestamp)?;
            return Ok(Decoded {
                events: vec![Event {
                    at,
                    kind: "command_outcome".to_owned(),
                    body: json!({
                        "command_id": o.command_id,
                        "ok": o.ok,
                        "reason": o.reason,
                    }),
                }],
                outcomes: vec![Outcome {
                    command_id: o.command_id,
                    at,
                    ok: o.ok,
                    reason: o.reason,
                }],
                ..Decoded::default()
            });
        }
        pb::cloud_event::Event::Safety(s) => (
            s.at,
            "safety_state".to_owned(),
            json!(tendrix_wire::Safety::from(&s)),
        ),
    };

    // Events are history rather than a time series, so an odd timestamp is
    // clamped to arrival rather than thrown away: losing the record that a
    // valve opened is worse than recording it a few seconds late.
    let at = OffsetDateTime::from_unix_timestamp(i64::try_from(at).unwrap_or(0))
        .map_err(|_| DecodeError::Timestamp)?;

    Ok(Decoded {
        events: vec![Event { at, kind, body }],
        notify,
        ..Decoded::default()
    })
}

fn action_body(kind: Option<&pb::action::Kind>) -> Result<(String, Value), DecodeError> {
    let Some(kind) = kind else {
        return Err(DecodeError::Empty);
    };
    Ok(match kind {
        pb::action::Kind::SupplyOn(_) => ("supply_on".to_owned(), json!({})),
        pb::action::Kind::SupplyOff(_) => ("supply_off".to_owned(), json!({})),
        pb::action::Kind::ValveOpened(v) => (
            "valve_opened".to_owned(),
            json!({ "valve": v.valve.map(|x| x.value), "until": v.until }),
        ),
        pb::action::Kind::ValveClosed(v) => (
            "valve_closed".to_owned(),
            json!({ "valve": v.valve.map(|x| x.value), "reason": v.reason, "ran_s": v.ran_s }),
        ),
        pb::action::Kind::Rejected(r) => (
            "rejected".to_owned(),
            json!({ "valve": r.valve.map(|x| x.value), "reason": r.reason }),
        ),
        pb::action::Kind::Alarm(a) => ("alarm".to_owned(), json!({ "kind": format!("{a:?}") })),
        pb::action::Kind::LockoutCleared(_) => ("lockout_cleared".to_owned(), json!({})),
    })
}

/// A notification's variant name and the zone it is about.
///
/// Spelled out rather than derived from `Debug`, because this string is
/// what the app will switch on (Phase 4) and a rename in the generated
/// types must not silently become a rename on the wire. The zone is the
/// one field every variant that has one shares, and it is what a client
/// needs to show the notification against something.
fn notification_body(
    kind: Option<&pb::notification::Kind>,
) -> Result<(String, Option<u32>), DecodeError> {
    use pb::notification::Kind;
    let Some(kind) = kind else {
        return Err(DecodeError::Empty);
    };
    let zone = |z: Option<pb::ZoneId>| z.map(|z| z.value);
    Ok(match kind {
        Kind::ZoneDry(n) => ("zone_dry".to_owned(), zone(n.zone)),
        Kind::WateringSuggested(n) => ("watering_suggested".to_owned(), zone(n.zone)),
        Kind::NoReading(n) => ("no_reading".to_owned(), zone(n.zone)),
        Kind::SensorStale(n) => ("sensor_stale".to_owned(), zone(n.zone)),
        Kind::Waterlogged(n) => ("waterlogged".to_owned(), zone(n.zone)),
        Kind::DailyLimitReached(n) => ("daily_limit_reached".to_owned(), zone(n.zone)),
        Kind::WateringBlocked(n) => ("watering_blocked".to_owned(), zone(n.zone)),
        Kind::Safety(_) => ("safety_alarm".to_owned(), None),
        Kind::LockoutCleared(_) => ("lockout_cleared".to_owned(), None),
        Kind::FallbackWatering(n) => ("fallback_watering".to_owned(), zone(n.zone)),
        Kind::Summary(_) => ("summary".to_owned(), None),
    })
}

fn state(payload: &[u8], now: OffsetDateTime) -> Result<Decoded, DecodeError> {
    let zone = pb::ZoneState::decode(payload).map_err(|_| DecodeError::Malformed)?;
    let Some(id) = zone.zone else {
        return Err(DecodeError::Empty);
    };
    Ok(Decoded {
        events: vec![Event {
            at: now,
            kind: "zone_state".to_owned(),
            body: json!({
                "zone": id.value,
                "watering_now": zone.watering_now,
                "in_cycle": zone.in_cycle,
                "approved": zone.approved,
                "watered_today_s": zone.watered_today_s,
                "moisture_pct": zone.moisture.map(|m| m.pct),
                "moisture_at": zone.moisture.map(|m| m.at),
                "last_watering_end": zone.last_watering_end,
                // When it was heard. Canopy's API works out from this and
                // `moisture_at` how far to believe the rest.
                "at": now.unix_timestamp(),
            }),
        }],
        ..Decoded::default()
    })
}
