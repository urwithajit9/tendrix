//! What Rings stores from the bus (P1-T15, HUB-040).
//!
//! P1-T11 built the storage and deliberately left out the subscriber, because
//! there was nothing yet to subscribe to. This is that half: the translation
//! from a wire frame to the rows that end up in `rings.db`.
//!
//! Two things are worth a test rather than a glance.
//!
//! **Nothing is invented.** A reading is stored against the sensor that
//! reported it, at the time the device stamped it. A frame that carries no
//! sensor must not acquire one, because `(sensor, kind, at)` is the primary
//! key and a made-up id would quietly overwrite a real sensor's history.
//!
//! **Nothing is dropped.** A frame carries up to four values; keeping only the
//! first would lose a year of humidity and nobody would notice until someone
//! asked for the chart.

#![allow(clippy::expect_used, clippy::panic)]

use prost::Message as _;
use tendrix_genome::v1;
use tendrix_hub_common::bus::Incoming;
use tendrix_hub_common::Topics;
use tendrix_rings::subscriber::{self, Record, HUB_SENSOR};
use tendrix_rings::ReadingKind;
use tendrix_seed::time::Ts;
use tendrix_seed::SensorId;

const SITE: &str = "home-1";
const NOW: Ts = Ts(1_700_000_000);

fn topics() -> Topics {
    Topics::new(SITE).expect("site")
}

fn telemetry(reading: v1::telemetry::Reading) -> Incoming {
    let t = topics();
    Incoming {
        topic: t.device_telemetry("root-3f9a"),
        payload: v1::Telemetry {
            at: NOW.0,
            device_id: "root-3f9a".to_owned(),
            battery_mv: 3_900,
            rssi_dbm: -67,
            reading: Some(reading),
        }
        .encode_to_vec(),
    }
}

fn records(msg: &Incoming) -> Vec<Record> {
    subscriber::records_from(&topics(), msg, NOW)
}

/// The readings in a batch, as (sensor, kind, value), for comparison.
fn readings(rs: &[Record]) -> Vec<(u16, ReadingKind, f32)> {
    rs.iter()
        .filter_map(|r| match r {
            Record::Reading(r) => Some((r.sensor.0, r.kind, r.value)),
            Record::Event(_) => None,
        })
        .collect()
}

fn sensor(n: u32) -> Option<v1::SensorId> {
    Some(v1::SensorId { value: n })
}

// ---------------------------------------------------------------------------
// Telemetry
// ---------------------------------------------------------------------------

#[test]
fn a_soil_frame_stores_every_value_it_carries() {
    let msg = telemetry(v1::telemetry::Reading::Soil(v1::SoilReading {
        sensor: sensor(7),
        moisture_pct: 31.5,
        soil_temp_c: Some(18.25),
        ec_ms_cm: None,
    }));
    let got = readings(&records(&msg));
    assert!(
        got.contains(&(7, ReadingKind::Moisture, 31.5)),
        "no moisture reading: {got:?}"
    );
    assert!(
        got.contains(&(7, ReadingKind::SoilTemp, 18.25)),
        "the soil temperature was dropped: {got:?}"
    );
}

/// An absent optional is absent, not zero. A stored `0.0` would read as a
/// freezing soil or a dark greenhouse rather than as "this sensor does not
/// measure that".
#[test]
fn an_absent_optional_is_not_stored_as_zero() {
    let msg = telemetry(v1::telemetry::Reading::Soil(v1::SoilReading {
        sensor: sensor(7),
        moisture_pct: 31.5,
        soil_temp_c: None,
        ec_ms_cm: None,
    }));
    let got = readings(&records(&msg));
    assert!(
        !got.iter().any(|(_, k, _)| *k == ReadingKind::SoilTemp),
        "an absent soil temperature was stored: {got:?}"
    );
}

#[test]
fn a_climate_frame_stores_all_four_values() {
    let msg = telemetry(v1::telemetry::Reading::Climate(v1::ClimateReading {
        sensor: sensor(12),
        air_temp_c: 24.5,
        humidity_pct: 61.0,
        light_lux: Some(8_200.0),
        co2_ppm: Some(540.0),
    }));
    let got = readings(&records(&msg));
    for (kind, value) in [
        (ReadingKind::AirTemp, 24.5),
        (ReadingKind::Humidity, 61.0),
        (ReadingKind::Lux, 8_200.0),
        (ReadingKind::Co2, 540.0),
    ] {
        assert!(
            got.contains(&(12, kind, value)),
            "{kind:?} was dropped: {got:?}"
        );
    }
}

/// Wet or dry, stored as 1 or 0, so a leak has a history. SAF-020's alarm is
/// Heartwood's business; this is the record of it afterwards.
#[test]
fn a_leak_frame_is_stored_as_one_or_zero() {
    for (wet, expected) in [(true, 1.0), (false, 0.0)] {
        let msg = telemetry(v1::telemetry::Reading::Leak(v1::LeakReading {
            sensor: sensor(50),
            wet,
        }));
        let got = readings(&records(&msg));
        assert!(
            got.contains(&(50, ReadingKind::Leak, expected)),
            "wet={wet} stored as {got:?}"
        );
    }
}

/// Flow and tank belong to the hub, not to a sensor — the wire format carries
/// no id for them. They go under a reserved id rather than one derived from
/// the device, so two Stems reporting flow do not overwrite each other and
/// the series is stable when a Stem is replaced.
#[test]
fn hub_wide_readings_use_the_reserved_sensor() {
    let flow = telemetry(v1::telemetry::Reading::Flow(v1::FlowReading {
        lpm: 1.62,
        total_l: 904.5,
    }));
    assert!(
        readings(&records(&flow)).contains(&(HUB_SENSOR.0, ReadingKind::Flow, 1.62)),
        "{:?}",
        readings(&records(&flow))
    );

    let tank = telemetry(v1::telemetry::Reading::Tank(v1::TankReading {
        level_pct: 42.0,
    }));
    assert!(
        readings(&records(&tank)).contains(&(HUB_SENSOR.0, ReadingKind::TankLevel, 42.0)),
        "{:?}",
        readings(&records(&tank))
    );
}

/// Battery and signal are properties of the node, and the frame gives no
/// sensor id for them — so they are filed against the sensor the same frame
/// reported. A frame with no sensor must not invent one: `(sensor, kind, at)`
/// is the primary key, and a made-up id would overwrite a real sensor's row.
#[test]
fn battery_and_signal_follow_the_sensor_in_the_same_frame() {
    let soil = telemetry(v1::telemetry::Reading::Soil(v1::SoilReading {
        sensor: sensor(7),
        moisture_pct: 31.5,
        soil_temp_c: None,
        ec_ms_cm: None,
    }));
    let got = readings(&records(&soil));
    assert!(
        got.contains(&(7, ReadingKind::Battery, 3_900.0)),
        "the battery was not recorded: {got:?}"
    );
    assert!(
        got.contains(&(7, ReadingKind::Rssi, -67.0)),
        "the signal was not recorded: {got:?}"
    );

    // A flow frame has no sensor of its own, so battery and signal have
    // nowhere to go and must not be filed under the reserved hub id.
    let flow = telemetry(v1::telemetry::Reading::Flow(v1::FlowReading {
        lpm: 1.62,
        total_l: 0.0,
    }));
    let got = readings(&records(&flow));
    assert!(
        !got.iter()
            .any(|(_, k, _)| matches!(k, ReadingKind::Battery | ReadingKind::Rssi)),
        "battery or signal was filed against the hub: {got:?}"
    );
}

/// The device's own timestamp, not the hub's. A frame that waited behind a
/// slow broker, or that a Stem retried (FW-003), still belongs to the moment
/// it was taken — and re-recording the same `(sensor, kind, at)` replaces
/// rather than appends, which is what makes a retry harmless.
#[test]
fn a_reading_is_stored_at_the_time_the_device_stamped_it() {
    let mut msg = telemetry(v1::telemetry::Reading::Soil(v1::SoilReading {
        sensor: sensor(7),
        moisture_pct: 31.5,
        soil_temp_c: None,
        ec_ms_cm: None,
    }));
    let stamped = Ts(NOW.0 - 240);
    msg.payload = v1::Telemetry {
        at: stamped.0,
        device_id: "root-3f9a".to_owned(),
        battery_mv: 3_900,
        rssi_dbm: -67,
        reading: Some(v1::telemetry::Reading::Soil(v1::SoilReading {
            sensor: sensor(7),
            moisture_pct: 31.5,
            soil_temp_c: None,
            ec_ms_cm: None,
        })),
    }
    .encode_to_vec();

    let got = records(&msg);
    let r = got
        .iter()
        .find_map(|r| match r {
            Record::Reading(r) if r.kind == ReadingKind::Moisture => Some(*r),
            _ => None,
        })
        .expect("a moisture reading");
    assert_eq!(r.at, stamped, "the hub's clock replaced the device's");
}

/// A frame with no timestamp at all falls back to now rather than to 1970,
/// which would be deleted by the next retention run.
#[test]
fn a_frame_without_a_timestamp_falls_back_to_now() {
    let t = topics();
    let msg = Incoming {
        topic: t.device_telemetry("root-3f9a"),
        payload: v1::Telemetry {
            at: 0,
            device_id: "root-3f9a".to_owned(),
            battery_mv: 0,
            rssi_dbm: 0,
            reading: Some(v1::telemetry::Reading::Tank(v1::TankReading {
                level_pct: 42.0,
            })),
        }
        .encode_to_vec(),
    };
    let got = records(&msg);
    let r = got
        .iter()
        .find_map(|r| match r {
            Record::Reading(r) => Some(*r),
            Record::Event(_) => None,
        })
        .expect("a reading");
    assert_eq!(r.at, NOW);
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

#[test]
fn an_action_becomes_an_event() {
    let t = topics();
    let msg = Incoming {
        topic: t.hub_action(),
        payload: v1::Action {
            at: NOW.0,
            kind: Some(v1::action::Kind::ValveOpened(v1::ValveOpened {
                valve: Some(v1::ValveId { value: 1 }),
                until: NOW.0 + 300,
            })),
        }
        .encode_to_vec(),
    };
    let got = records(&msg);
    let Some(Record::Event(e)) = got.first() else {
        panic!("expected an event, got {got:?}");
    };
    assert_eq!(e.source, "heartwood");
    assert_eq!(e.kind, "valve_opened", "the event kind is not queryable");
    assert_eq!(e.at, NOW);
    assert!(!e.body.is_empty(), "the encoded action was not kept");
}

#[test]
fn every_action_kind_gets_its_own_event_kind() {
    let t = topics();
    let cases = [
        (
            v1::action::Kind::ValveOpened(v1::ValveOpened {
                valve: Some(v1::ValveId { value: 1 }),
                until: 0,
            }),
            "valve_opened",
        ),
        (
            v1::action::Kind::ValveClosed(v1::ValveClosed {
                valve: Some(v1::ValveId { value: 1 }),
                reason: v1::CloseReason::Completed as i32,
                ran_s: 60,
            }),
            "valve_closed",
        ),
        (v1::action::Kind::SupplyOn(true), "supply_on"),
        (
            v1::action::Kind::Alarm(v1::Alarm {
                kind: Some(v1::alarm::Kind::TankLowPct(4.0)),
                locks_out: false,
            }),
            "alarm",
        ),
        (v1::action::Kind::LockoutCleared(true), "lockout_cleared"),
    ];
    for (kind, expected) in cases {
        let msg = Incoming {
            topic: t.hub_action(),
            payload: v1::Action {
                at: NOW.0,
                kind: Some(kind),
            }
            .encode_to_vec(),
        };
        let got = records(&msg);
        let Some(Record::Event(e)) = got.first() else {
            panic!("{kind:?} produced {got:?}");
        };
        assert_eq!(e.kind, expected, "for {kind:?}");
    }
}

#[test]
fn a_notification_becomes_an_event() {
    let t = topics();
    let msg = Incoming {
        topic: t.notify(),
        payload: v1::Notification {
            at: NOW.0,
            kind: Some(v1::notification::Kind::ZoneDry(v1::notification::ZoneDry {
                zone: Some(v1::ZoneId { value: 1 }),
                pct: 18.0,
            })),
        }
        .encode_to_vec(),
    };
    let got = records(&msg);
    let Some(Record::Event(e)) = got.first() else {
        panic!("expected an event, got {got:?}");
    };
    assert_eq!(e.source, "cambium");
    assert_eq!(e.kind, "notification");
}

// ---------------------------------------------------------------------------
// What must not happen
// ---------------------------------------------------------------------------

/// Rings stores what it is told and decides nothing (HUB-040), which includes
/// not guessing at a frame it cannot read. A malformed payload must not
/// become a plausible reading.
#[test]
fn an_undecodable_payload_is_dropped_rather_than_guessed_at() {
    let t = topics();
    for topic in [t.device_telemetry("root-3f9a"), t.hub_action(), t.notify()] {
        let msg = Incoming {
            topic,
            payload: vec![0xff; 12],
        };
        assert!(
            records(&msg).is_empty(),
            "a malformed frame produced records"
        );
    }
}

#[test]
fn a_topic_rings_does_not_own_produces_nothing() {
    let t = topics();
    for topic in [t.hub_cmd(), t.cambium_cmd(), t.device_cmd("stem-a")] {
        let msg = Incoming {
            topic,
            payload: Vec::new(),
        };
        assert!(records(&msg).is_empty());
    }
}

/// The gap finding 35 is about: a topic in the subscription list that nothing
/// handles is silently dead, and one that is handled but not subscribed never
/// arrives. Both are invisible without a test that compares the two.
#[test]
fn every_subscription_is_handled_and_every_handled_topic_is_subscribed() {
    let t = topics();
    let subs = subscriber::subscriptions(&t);

    // Each subscription must be one `records_from` recognises. `dev/+/info`
    // is the exception and is named here on purpose: Rings keeps it for
    // device presence in a later task, and leaving it unnamed would let a
    // genuinely dead subscription hide behind the same shrug.
    let representative = [
        (t.any_device_telemetry(), t.device_telemetry("root-3f9a")),
        (t.hub_action(), t.hub_action()),
        (t.notify(), t.notify()),
    ];
    for filter in &subs {
        if filter == &t.any_device_info() {
            continue;
        }
        let known = representative.iter().any(|(f, _)| f == filter);
        assert!(known, "{filter} is subscribed but nothing handles it");
    }
    for (filter, _) in &representative {
        assert!(
            subs.contains(filter),
            "{filter} is handled but never subscribed"
        );
    }
}

/// And the broker has to allow all of them: a subscription the ACL refuses is
/// a service that starts, looks healthy and stores nothing (SAF-001's ACL is
/// enforced, so this would fail silently at runtime).
#[test]
fn every_subscription_is_one_the_acl_permits() {
    use tendrix_vein::acl::{Access, Acl, Principal, Service};

    let acl = Acl::for_site(SITE).expect("acl");
    let me = Principal::Service(Service::Rings);
    for filter in subscriber::subscriptions(&topics()) {
        assert!(
            acl.allows(&me, &filter, Access::Read),
            "Rings subscribes to {filter}, which the broker would refuse"
        );
    }
}

/// Rings never writes to the bus (HUB-040). Stated as a test because it is a
/// property of the design, not of any one line.
#[test]
fn rings_is_allowed_to_write_nothing() {
    use tendrix_vein::acl::{Access, Acl, Principal, Service};

    let acl = Acl::for_site(SITE).expect("acl");
    let me = Principal::Service(Service::Rings);
    let t = topics();
    for topic in [
        t.hub_cmd(),
        t.hub_action(),
        t.notify(),
        t.cambium_cmd(),
        t.safety_state(),
        t.device_cmd("stem-a"),
        t.device_telemetry("root-3f9a"),
    ] {
        assert!(
            !acl.allows(&me, &topic, Access::Write),
            "Rings may write {topic}"
        );
    }
}

#[test]
fn the_reserved_hub_sensor_cannot_collide_with_a_real_one() {
    // Device sensor ids come from the device's own numbering, which starts at
    // 1. Zero is reserved precisely so it can never be issued.
    assert_eq!(HUB_SENSOR, SensorId(0));
}
