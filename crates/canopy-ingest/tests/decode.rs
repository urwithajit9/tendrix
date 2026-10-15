//! Turning what a hub published into rows (P3-T05, spec 06 §6.7, 07 §7.1).
//!
//! The Done-when is "malformed messages rejected and counted", so most of
//! this is about what does *not* get written. A single NaN reaching a
//! `double precision` column poisons the hourly average for that sensor for
//! ever — `avg()` over a NaN is NaN — and nothing downstream would report
//! it. The same goes for a timestamp from a device whose clock never got
//! set: the reading lands in a chunk fifty years back, where the retention
//! policy drops it on sight and the person sees a gap they cannot explain.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use prost::Message as _;
use tendrix_canopy_ingest::decode::{self, DecodeError, Stream};
use tendrix_genome::v1 as pb;
use time::OffsetDateTime;
use uuid::Uuid;

fn now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_792_000_000).expect("a fixed instant")
}

fn soil(sensor: u32, moisture: f32, at: u64) -> pb::Telemetry {
    pb::Telemetry {
        at,
        device_id: "root-3f9a".to_owned(),
        battery_mv: 3_300,
        rssi_dbm: -62,
        reading: Some(pb::telemetry::Reading::Soil(pb::SoilReading {
            sensor: Some(pb::SensorId { value: sensor }),
            moisture_pct: moisture,
            soil_temp_c: Some(18.5),
            ec_ms_cm: None,
        })),
    }
}

fn batch(items: Vec<pb::Telemetry>) -> Vec<u8> {
    pb::TelemetryBatch { items }.encode_to_vec()
}

// --- the topic ------------------------------------------------------------

#[test]
fn the_topic_says_which_site_and_which_stream() {
    let site = Uuid::new_v4();
    assert_eq!(
        decode::route(&format!("canopy/{site}/up/telemetry")),
        Some((site, Stream::Telemetry))
    );
    assert_eq!(
        decode::route(&format!("canopy/{site}/up/event")),
        Some((site, Stream::Event))
    );
    assert_eq!(
        decode::route(&format!("canopy/{site}/up/state")),
        Some((site, Stream::State))
    );
}

/// EMQX only forwards `canopy/+/up/#`, so anything else arriving here means
/// the rule's topic filter and this function disagree — which is worth
/// refusing loudly rather than guessing at.
#[test]
fn anything_else_is_not_a_stream() {
    let site = Uuid::new_v4();
    for topic in [
        "",
        "canopy",
        &format!("canopy/{site}"),
        &format!("canopy/{site}/up"),
        &format!("canopy/{site}/down/cmd"),
        &format!("canopy/{site}/up/telemetry/extra"),
        &format!("canopy/{site}/up/something"),
        "canopy/not-a-uuid/up/telemetry",
        &format!("xcanopy/{site}/up/telemetry"),
    ] {
        assert_eq!(decode::route(topic), None, "`{topic}` was routed");
    }
}

// --- telemetry ------------------------------------------------------------

#[test]
fn a_soil_reading_becomes_a_moisture_row_and_a_temperature_row() {
    let payload = batch(vec![soil(7, 41.5, 1_791_999_000)]);
    let out = decode::decode(Stream::Telemetry, &payload, now()).expect("decode");

    assert_eq!(out.readings.len(), 2, "{:?}", out.readings);
    let moisture = out
        .readings
        .iter()
        .find(|r| r.kind == 1)
        .expect("a moisture row");
    assert_eq!(moisture.sensor_id, 7);
    assert!((moisture.value - 41.5).abs() < 1e-5);
    assert_eq!(moisture.at.unix_timestamp(), 1_791_999_000);

    assert!(
        out.readings.iter().any(|r| r.kind == 2),
        "the soil temperature was dropped"
    );
}

/// Battery and signal belong to the device, not to a sensor series. Spec 07
/// §7.3 gives `device` columns for them, and writing them as readings would
/// put a voltage in the same table a person's moisture chart reads from.
#[test]
fn battery_and_signal_update_the_device_rather_than_the_readings() {
    let payload = batch(vec![soil(7, 40.0, 1_791_999_000)]);
    let out = decode::decode(Stream::Telemetry, &payload, now()).expect("decode");

    assert!(
        out.readings.iter().all(|r| r.kind != 9 && r.kind != 10),
        "battery or rssi was written as a reading"
    );
    let device = out.device.expect("a device update");
    assert_eq!(device.battery_mv, Some(3_300));
    assert_eq!(device.rssi, Some(-62));
}

#[test]
fn every_kind_of_reading_lands_somewhere() {
    use pb::telemetry::Reading;
    let cases: Vec<(Reading, i16)> = vec![
        (
            Reading::Climate(pb::ClimateReading {
                sensor: Some(pb::SensorId { value: 21 }),
                air_temp_c: 19.0,
                humidity_pct: 55.0,
                light_lux: Some(12_000.0),
                co2_ppm: Some(480.0),
            }),
            3,
        ),
        (
            Reading::Leak(pb::LeakReading {
                sensor: Some(pb::SensorId { value: 31 }),
                wet: true,
            }),
            11,
        ),
        (
            Reading::Flow(pb::FlowReading {
                lpm: 2.4,
                total_l: 120.0,
            }),
            7,
        ),
        (Reading::Tank(pb::TankReading { level_pct: 62.0 }), 8),
    ];

    for (reading, expected_kind) in cases {
        let payload = batch(vec![pb::Telemetry {
            at: 1_791_999_000,
            device_id: "d".to_owned(),
            battery_mv: 0,
            rssi_dbm: 0,
            reading: Some(reading),
        }]);
        let out = decode::decode(Stream::Telemetry, &payload, now()).expect("decode");
        assert!(
            out.readings.iter().any(|r| r.kind == expected_kind),
            "a {expected_kind} reading produced {:?}, with no kind {expected_kind}",
            out.readings.iter().map(|r| r.kind).collect::<Vec<_>>()
        );
    }
}

/// A hub that has been offline sends its backlog in one message. One
/// message of a thousand readings is the case this was batched for.
#[test]
fn a_backlog_of_a_thousand_readings_decodes_as_one_message() {
    let items: Vec<pb::Telemetry> = (0_u64..1_000)
        .map(|n| soil(7, 40.0, 1_791_900_000 + n * 60))
        .collect();
    let out = decode::decode(Stream::Telemetry, &batch(items), now()).expect("decode");
    assert_eq!(out.readings.len(), 2_000);
}

// --- what must not be written --------------------------------------------

#[test]
fn bytes_that_are_not_the_message_are_refused() {
    for rubbish in [b"not protobuf at all".as_slice(), &[0xff, 0xff, 0xff, 0xff]] {
        let result = decode::decode(Stream::Telemetry, rubbish, now());
        assert!(
            matches!(result, Err(DecodeError::Malformed)),
            "{rubbish:?} decoded to {result:?}"
        );
    }
}

/// The one that is quiet. `avg()` over a column containing NaN is NaN, so a
/// single bad float from a device with a disconnected probe would poison
/// that sensor's hourly aggregate for the life of the site.
#[test]
fn a_reading_that_is_not_a_number_is_refused() {
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let payload = batch(vec![soil(7, bad, 1_791_999_000)]);
        let result = decode::decode(Stream::Telemetry, &payload, now());
        assert!(
            matches!(result, Err(DecodeError::NotANumber)),
            "{bad} was accepted"
        );
    }
}

/// A device whose clock never got set reports 1970. The row lands in a chunk
/// fifty years back, the retention policy drops it on sight, and the person
/// sees a gap nobody can explain.
#[test]
fn a_reading_from_an_unset_clock_is_refused() {
    for at in [0, 1, 1_000_000_000] {
        let payload = batch(vec![soil(7, 40.0, at)]);
        assert!(
            matches!(
                decode::decode(Stream::Telemetry, &payload, now()),
                Err(DecodeError::Timestamp)
            ),
            "a reading dated {at} was accepted"
        );
    }
}

/// And one from the future, which would sit at the right-hand edge of every
/// chart until real time caught up with it.
#[test]
fn a_reading_from_the_future_is_refused_but_a_little_clock_drift_is_not() {
    let soon = now().unix_timestamp().unsigned_abs() + 60;
    let payload = batch(vec![soil(7, 40.0, soon)]);
    assert!(
        decode::decode(Stream::Telemetry, &payload, now()).is_ok(),
        "a minute of clock drift was refused"
    );

    let far = now().unix_timestamp().unsigned_abs() + 60 * 60 * 24;
    let payload = batch(vec![soil(7, 40.0, far)]);
    assert!(
        matches!(
            decode::decode(Stream::Telemetry, &payload, now()),
            Err(DecodeError::Timestamp)
        ),
        "a reading dated tomorrow was accepted"
    );
}

/// A batch with nothing in it is not an error worth alarming about, but it
/// is not a success either — counting it as one would hide a hub that has
/// started sending empty messages.
#[test]
fn an_empty_batch_is_refused() {
    assert!(matches!(
        decode::decode(Stream::Telemetry, &batch(vec![]), now()),
        Err(DecodeError::Empty)
    ));
}

/// Protobuf will happily decode most byte strings as *some* message, so a
/// `Telemetry` with no reading in it is the shape a corrupted or
/// wrong-version payload actually takes.
#[test]
fn a_telemetry_with_no_reading_in_it_is_refused() {
    let payload = batch(vec![pb::Telemetry {
        at: 1_791_999_000,
        device_id: "d".to_owned(),
        battery_mv: 3_300,
        rssi_dbm: -60,
        reading: None,
    }]);
    assert!(matches!(
        decode::decode(Stream::Telemetry, &payload, now()),
        Err(DecodeError::Empty)
    ));
}

/// One bad item must not discard the other nine hundred and ninety-nine.
/// A hub's backlog is the one message where a single corrupt reading is
/// most likely and losing the rest costs the most.
#[test]
fn one_bad_reading_in_a_batch_does_not_discard_the_rest() {
    let mut items: Vec<pb::Telemetry> = (0_u64..10)
        .map(|n| soil(7, 40.0, 1_791_900_000 + n * 60))
        .collect();
    items.push(soil(7, f32::NAN, 1_791_990_000));

    let out = decode::decode_lenient(Stream::Telemetry, &batch(items), now()).expect("decode");
    assert_eq!(out.readings.len(), 20, "the good readings were dropped");
    assert_eq!(out.rejected, 1, "the bad one was not counted");
}

// --- events and state -----------------------------------------------------

#[test]
fn an_event_becomes_a_row_named_after_what_happened() {
    let payload = pb::CloudEvent {
        event: Some(pb::cloud_event::Event::Action(pb::Action {
            at: 1_791_999_000,
            kind: Some(pb::action::Kind::ValveOpened(pb::ValveOpened {
                valve: Some(pb::ValveId { value: 1 }),
                until: 1_791_999_600,
            })),
        })),
    }
    .encode_to_vec();

    let out = decode::decode(Stream::Event, &payload, now()).expect("decode");
    let event = out.events.first().expect("an event");
    assert_eq!(event.kind, "valve_opened");
    assert_eq!(event.at.unix_timestamp(), 1_791_999_000);
    assert!(
        event.body.get("valve").is_some(),
        "the event body kept nothing: {}",
        event.body
    );
}

#[test]
fn a_zone_state_becomes_a_row() {
    let payload = pb::ZoneState {
        zone: Some(pb::ZoneId { value: 2 }),
        moisture: None,
        watering_now: true,
        last_watering_end: None,
        in_cycle: true,
        approved: false,
        day: 20_400,
        watered_today_s: 180,
        last_fallback: None,
    }
    .encode_to_vec();

    let out = decode::decode(Stream::State, &payload, now()).expect("decode");
    let event = out.events.first().expect("a row");
    assert_eq!(event.kind, "zone_state");
    assert_eq!(event.body.get("zone").and_then(|z| z.as_u64()), Some(2));
}

/// A message far larger than any hub would send is a denial of service, not
/// a backlog. The limit is generous — a thousand readings is about 40 kB —
/// and still bounded.
#[test]
fn an_absurdly_large_payload_is_refused_before_it_is_parsed() {
    let huge = vec![0_u8; decode::MAX_PAYLOAD + 1];
    assert!(matches!(
        decode::decode(Stream::Telemetry, &huge, now()),
        Err(DecodeError::TooLarge)
    ));
}
