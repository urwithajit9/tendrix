//! Turning what arrives on the bus into rows (HUB-040).
//!
//! P1-T11 built the storage and left this out, because there was nothing yet
//! to subscribe to. This is the other half, and it is kept as a pure function
//! — bytes in, rows out — so every mapping can be tested without a broker or
//! a database.
//!
//! Rings decides nothing. It stores what it is told and answers questions, so
//! it holds no safety responsibility of its own. Two consequences:
//!
//! * **Nothing is invented.** A reading is filed against the sensor that
//!   reported it, at the time the *device* stamped it. `(sensor, kind, at)` is
//!   the primary key, so a made-up id would overwrite a real sensor's history
//!   and a hub-clock timestamp would misplace a retried frame (FW-003).
//! * **Nothing is guessed.** A frame that does not decode is dropped with a
//!   log line rather than turned into a plausible number.

use prost::Message as _;
use tendrix_genome::v1;
use tendrix_hub_common::bus::Incoming;
use tendrix_hub_common::Topics;
use tendrix_seed::time::Ts;
use tendrix_seed::SensorId;
use tracing::warn;

use crate::{Event, Reading, ReadingKind};

/// Flow and tank level belong to the hub rather than to any sensor — the wire
/// format carries no id for them. Zero is reserved for that and never issued
/// to a device, so two Stems reporting flow cannot overwrite each other and
/// the series survives a Stem being replaced.
pub const HUB_SENSOR: SensorId = SensorId(0);

/// One row to store.
#[derive(Debug, Clone, PartialEq)]
pub enum Record {
    Reading(Reading),
    Event(Event),
}

/// Everything Rings listens to.
///
/// Must stay inside what the ACL grants `Service::Rings` (read-only, spec 06
/// §6.3): a subscription the broker refuses gives a service that starts, looks
/// healthy and stores nothing.
#[must_use]
pub fn subscriptions(topics: &Topics) -> Vec<String> {
    vec![
        topics.any_device_telemetry(),
        topics.any_device_info(),
        topics.hub_action(),
        topics.notify(),
    ]
}

/// The rows one message produces, if any.
#[must_use]
pub fn records_from(topics: &Topics, msg: &Incoming, now: Ts) -> Vec<Record> {
    if msg.topic == topics.hub_action() {
        return action_event(&msg.payload, now).map_or_else(Vec::new, |e| vec![Record::Event(e)]);
    }
    if msg.topic == topics.notify() {
        return notification_event(&msg.payload, now)
            .map_or_else(Vec::new, |e| vec![Record::Event(e)]);
    }
    if topics.device_in(&msg.topic).is_some() && msg.topic.ends_with("/telemetry") {
        return telemetry_readings(&msg.payload, now);
    }
    // `dev/+/info` is subscribed for device presence, which lives in
    // `trowel status` and hub-api rather than in the history. Nothing to store.
    Vec::new()
}

fn telemetry_readings(payload: &[u8], now: Ts) -> Vec<Record> {
    let Ok(t) = v1::Telemetry::decode(payload).inspect_err(|e| {
        warn!(error = %e, "ignoring undecodable telemetry");
    }) else {
        return Vec::new();
    };
    // The device's own stamp. A frame delayed behind a slow broker, or
    // retried by a Stem, still belongs to the moment it was taken — and
    // re-recording the same key replaces rather than appends, which is what
    // makes that retry harmless.
    let at = if t.at == 0 { now } else { Ts(t.at) };
    let Some(reading) = t.reading else {
        return Vec::new();
    };

    let mut out = Vec::new();
    let mut push = |sensor: SensorId, kind: ReadingKind, value: f32| {
        if value.is_finite() {
            out.push(Record::Reading(Reading {
                sensor,
                kind,
                at,
                value,
            }));
        }
    };

    // The sensor this frame speaks for, if it has one. Battery and signal are
    // filed against it, because they are properties of the node that reported
    // it and the wire gives them no id of their own.
    let mut owner = None;

    match reading {
        v1::telemetry::Reading::Soil(s) => {
            if let Some(id) = sensor_id(s.sensor.as_ref()) {
                owner = Some(id);
                push(id, ReadingKind::Moisture, s.moisture_pct);
                if let Some(c) = s.soil_temp_c {
                    push(id, ReadingKind::SoilTemp, c);
                }
            }
        }
        v1::telemetry::Reading::Climate(c) => {
            if let Some(id) = sensor_id(c.sensor.as_ref()) {
                owner = Some(id);
                push(id, ReadingKind::AirTemp, c.air_temp_c);
                push(id, ReadingKind::Humidity, c.humidity_pct);
                if let Some(lux) = c.light_lux {
                    push(id, ReadingKind::Lux, lux);
                }
                if let Some(ppm) = c.co2_ppm {
                    push(id, ReadingKind::Co2, ppm);
                }
            }
        }
        v1::telemetry::Reading::Leak(l) => {
            if let Some(id) = sensor_id(l.sensor.as_ref()) {
                owner = Some(id);
                push(id, ReadingKind::Leak, if l.wet { 1.0 } else { 0.0 });
            }
        }
        v1::telemetry::Reading::Flow(f) => push(HUB_SENSOR, ReadingKind::Flow, f.lpm),
        v1::telemetry::Reading::Tank(t) => push(HUB_SENSOR, ReadingKind::TankLevel, t.level_pct),
        // Rain and wind have no `ReadingKind`, and the codes are fixed on disk
        // (HUB-040) so one cannot be added casually. Weather is Cambium's
        // input rather than the garden's history; left out deliberately.
        v1::telemetry::Reading::Weather(_) => {}
    }

    // Only when the frame named a sensor. A flow frame has none, and filing
    // its battery against the reserved hub id would attribute one Stem's
    // battery to the hub itself.
    if let Some(id) = owner {
        if t.battery_mv > 0 {
            push(
                id,
                ReadingKind::Battery,
                f32::from(u16::try_from(t.battery_mv).unwrap_or(u16::MAX)),
            );
        }
        if t.rssi_dbm != 0 {
            push(id, ReadingKind::Rssi, as_f32(t.rssi_dbm));
        }
    }
    out
}

fn sensor_id(id: Option<&v1::SensorId>) -> Option<SensorId> {
    let raw = id?.value;
    let narrowed = u16::try_from(raw).ok()?;
    // Zero is the reserved hub id; a device claiming it would overwrite the
    // flow series.
    (narrowed != HUB_SENSOR.0).then_some(SensorId(narrowed))
}

#[allow(clippy::cast_precision_loss)]
fn as_f32(v: i32) -> f32 {
    v as f32
}

fn action_event(payload: &[u8], now: Ts) -> Option<Event> {
    let action = v1::Action::decode(payload)
        .inspect_err(|e| warn!(error = %e, "ignoring an undecodable action"))
        .ok()?;
    let at = if action.at == 0 { now } else { Ts(action.at) };
    // A queryable kind, so the app can ask for "every alarm last month"
    // without decoding a year of bodies (HUB-042).
    let kind = match action.kind.as_ref()? {
        v1::action::Kind::SupplyOn(_) => "supply_on",
        v1::action::Kind::SupplyOff(_) => "supply_off",
        v1::action::Kind::ValveOpened(_) => "valve_opened",
        v1::action::Kind::ValveClosed(_) => "valve_closed",
        v1::action::Kind::Rejected(_) => "rejected",
        v1::action::Kind::Alarm(_) => "alarm",
        v1::action::Kind::LockoutCleared(_) => "lockout_cleared",
    };
    Some(Event::new(at, "heartwood", kind, payload.to_vec()))
}

fn notification_event(payload: &[u8], now: Ts) -> Option<Event> {
    let n = v1::Notification::decode(payload)
        .inspect_err(|e| warn!(error = %e, "ignoring an undecodable notification"))
        .ok()?;
    n.kind.as_ref()?;
    let at = if n.at == 0 { now } else { Ts(n.at) };
    Some(Event::new(at, "cambium", "notification", payload.to_vec()))
}
