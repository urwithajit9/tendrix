//! What goes up, and how fast (P3-T08, HUB-051, HUB-052).
//!
//! The headline is `a_day_offline_replays_in_order_without_duplicates`,
//! P3-T08's first Done-when: a hub that has been off the air for
//! twenty-four hours comes back with 17,280 readings and must deliver
//! every one of them, once, oldest first, without exceeding fifty
//! messages a second.
//!
//! It runs in milliseconds because the thing under test owns no clock.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use prost::Message as _;
use tendrix_genome::v1 as pb;
use tendrix_pollen::uplink::{Outgoing, Stream, Uplink, MAX_BATCH_MS, MAX_READINGS};

/// A fixed Monday, so a failure reads the same twice.
const NOW: u64 = 1_792_000_000_000;

fn reading(at_s: u64) -> pb::Telemetry {
    pb::Telemetry {
        at: at_s,
        device_id: "root-3f9a".to_owned(),
        battery_mv: 3_900,
        rssi_dbm: -67,
        reading: Some(pb::telemetry::Reading::Soil(pb::SoilReading {
            sensor: Some(pb::SensorId { value: 1 }),
            moisture_pct: 31.5,
            soil_temp_c: None,
            ec_ms_cm: None,
        })),
    }
}

/// A notification, identified by its zone so order is checkable.
fn alarm(zone: u32) -> pb::CloudEvent {
    pb::CloudEvent {
        event: Some(pb::cloud_event::Event::Notification(pb::Notification {
            at: NOW / 1_000,
            kind: Some(pb::notification::Kind::ZoneDry(pb::notification::ZoneDry {
                zone: Some(pb::ZoneId { value: zone }),
                pct: 11.0,
            })),
        })),
    }
}

/// The readings inside a telemetry message, in the order they were sent.
fn decode(out: &Outgoing) -> Vec<u64> {
    assert_eq!(out.stream, Stream::Telemetry);
    pb::TelemetryBatch::decode(out.payload.as_slice())
        .expect("a batch we just encoded")
        .items
        .iter()
        .map(|item| item.at)
        .collect()
}

// --- HUB-051: the two batch limits ---------------------------------------

#[test]
fn a_part_filled_batch_waits() {
    let mut up = Uplink::new();
    for n in 0..MAX_READINGS - 1 {
        up.telemetry(reading(n as u64), NOW);
    }
    assert!(
        up.poll(NOW).is_none(),
        "199 readings, no minute elapsed: nothing is due yet"
    );
}

#[test]
fn two_hundred_readings_close_the_batch() {
    let mut up = Uplink::new();
    for n in 0..MAX_READINGS {
        up.telemetry(reading(n as u64), NOW);
    }

    let out = up.poll(NOW).expect("the count limit closed it");
    assert_eq!(decode(&out).len(), MAX_READINGS);
    // At NOW + 20, not NOW: at the same instant the pacer would answer
    // `None` whether or not a second batch was queued, and an assertion
    // that cannot tell those apart is not an assertion.
    assert!(
        up.poll(NOW + 20).is_none(),
        "the 200 readings went once, not twice"
    );
}

/// Every reading leaves exactly once — the small version of the replay
/// test's promise, and the one that fails in milliseconds when a closed
/// batch forgets to clear the open one.
#[test]
fn a_reading_crosses_the_wire_exactly_once() {
    let mut up = Uplink::new();
    for n in 0..=MAX_READINGS {
        up.telemetry(reading(n as u64), NOW);
    }
    up.flush();

    let mut delivered = Vec::new();
    let mut now = NOW;
    while let Some(out) = up.poll(now) {
        delivered.extend(decode(&out));
        now += 20;
    }

    let expected: Vec<u64> = (0..=MAX_READINGS as u64).collect();
    assert_eq!(delivered, expected, "201 readings, in order, none twice");
}

#[test]
fn a_minute_closes_the_batch_however_small() {
    let mut up = Uplink::new();
    up.telemetry(reading(1), NOW);

    assert!(
        up.poll(NOW + MAX_BATCH_MS - 1).is_none(),
        "one millisecond short"
    );
    let out = up.poll(NOW + MAX_BATCH_MS).expect("sixty seconds is up");
    assert_eq!(decode(&out), vec![1]);
}

#[test]
fn the_minute_runs_from_the_first_reading_not_the_last() {
    let mut up = Uplink::new();
    up.telemetry(reading(1), NOW);
    up.telemetry(reading(2), NOW + 50_000);

    let out = up
        .poll(NOW + MAX_BATCH_MS)
        .expect("the batch opened at NOW, so it is due at NOW + 60s");
    assert_eq!(decode(&out), vec![1, 2]);
}

#[test]
fn flush_closes_a_batch_no_limit_has_closed() {
    let mut up = Uplink::new();
    up.telemetry(reading(1), NOW);
    assert!(up.poll(NOW).is_none());

    up.flush();
    assert_eq!(
        decode(&up.poll(NOW).expect("flushed")),
        vec![1],
        "a hub shutting down does not get to wait out the minute"
    );
}

#[test]
fn an_empty_batch_is_not_queued() {
    let mut up = Uplink::new();
    up.batch(Vec::new(), Some(7));
    assert!(
        up.poll(NOW).is_none(),
        "a replay with nothing left must not put an empty message on the wire"
    );
}

#[test]
fn flushing_nothing_sends_nothing() {
    let mut up = Uplink::new();
    up.flush();
    assert!(up.poll(NOW).is_none(), "no empty batch on the wire");
}

// --- HUB-051: events do not wait -----------------------------------------

#[test]
fn an_event_goes_without_waiting_for_a_batch() {
    let mut up = Uplink::new();
    up.telemetry(reading(1), NOW);
    up.event(alarm(1));

    let out = up.poll(NOW).expect("an alarm does not wait for a minute");
    assert_eq!(out.stream, Stream::Event);
}

#[test]
fn an_alarm_does_not_queue_behind_a_backlog() {
    let mut up = Uplink::new();
    // Three full batches ahead of it.
    for n in 0..3 * MAX_READINGS {
        up.telemetry(reading(n as u64), NOW);
    }
    up.event(alarm(2));

    let out = up.poll(NOW).expect("something is due");
    assert_eq!(
        out.stream,
        Stream::Event,
        "the alarm goes first, not after three batches"
    );
}

#[test]
fn events_keep_their_order() {
    let mut up = Uplink::new();
    up.event(alarm(7));
    up.event(alarm(8));

    // Two instants, because the pacer puts a gap between any two sends.
    let zones: Vec<u32> = [NOW, NOW + 20]
        .into_iter()
        .filter_map(|now| up.poll(now))
        .map(|out| {
            match pb::CloudEvent::decode(out.payload.as_slice())
                .expect("an event we just encoded")
                .event
            {
                Some(pb::cloud_event::Event::Notification(n)) => match n.kind {
                    Some(pb::notification::Kind::ZoneDry(z)) => z.zone.unwrap_or_default().value,
                    other => panic!("expected zone_dry, got {other:?}"),
                },
                other => panic!("expected a notification, got {other:?}"),
            }
        })
        .collect();
    assert_eq!(zones, vec![7, 8]);
}

// --- HUB-052: fifty messages a second ------------------------------------

/// Clock-driven: sixty batches queued, a millisecond at a time for one
/// second. A fixed gap of 20 ms means exactly fifty get out.
#[test]
fn no_more_than_fifty_go_out_in_any_second() {
    let mut up = Uplink::new();
    for n in 0..60 * MAX_READINGS {
        up.telemetry(reading(n as u64), NOW);
    }

    let sent = (0..1_000).filter_map(|ms| up.poll(NOW + ms)).count();
    assert_eq!(sent, 50, "HUB-052's ceiling, over a full second");
}

#[test]
fn the_first_message_does_not_wait() {
    let mut up = Uplink::new();
    up.event(alarm(1));
    assert!(
        up.poll(NOW).is_some(),
        "an idle hub's alarm goes the instant it arrives"
    );
}

#[test]
fn back_to_back_messages_are_a_fiftieth_of_a_second_apart() {
    let mut up = Uplink::new();
    for n in 0..2 * MAX_READINGS {
        up.telemetry(reading(n as u64), NOW);
    }

    assert!(up.poll(NOW).is_some(), "the first goes now");
    assert!(up.poll(NOW + 19).is_none(), "one millisecond short");
    assert!(up.poll(NOW + 20).is_some(), "and then the second");
}

#[test]
fn wake_at_says_when_the_pace_allows_the_next_one() {
    let mut up = Uplink::new();
    for n in 0..2 * MAX_READINGS {
        up.telemetry(reading(n as u64), NOW);
    }
    up.poll(NOW).expect("the first goes now");

    let at = up.wake_at(NOW).expect("a second batch is waiting");
    assert_eq!(at, NOW + 20);
    assert!(up.poll(at).is_some(), "and at that instant it is allowed");
}

#[test]
fn wake_at_says_when_an_open_batch_is_due() {
    let mut up = Uplink::new();
    up.telemetry(reading(1), NOW);

    assert_eq!(up.wake_at(NOW), Some(NOW + MAX_BATCH_MS));
}

#[test]
fn wake_at_is_none_when_nothing_is_waiting() {
    let up = Uplink::new();
    assert_eq!(up.wake_at(NOW), None, "the caller may sleep");
}

// --- HUB-052: the Done-when ----------------------------------------------

/// Twenty-four hours of readings, delivered after the link comes back.
///
/// One soil reading every five seconds — 17,280 of them — which is what a
/// small site actually produces. The assertions are the three words in
/// the requirement: **ordered**, **no duplicates**, **rate-limited**.
#[test]
fn a_day_offline_replays_in_order_without_duplicates() {
    const EVERY_S: u64 = 5;
    const BACKLOG: u64 = 24 * 60 * 60 / EVERY_S;

    let outage_ended = NOW;
    let mut up = Uplink::new();

    // Rings hands over the backlog oldest first (HUB-052); the day's
    // readings were measured before the link returned.
    let first_at = NOW / 1_000 - 24 * 60 * 60;
    for n in 0..BACKLOG {
        up.telemetry(reading(first_at + n * EVERY_S), outage_ended);
    }
    up.flush();

    // Drain it, letting the clock advance only as far as the uplink asks.
    let mut delivered: Vec<u64> = Vec::new();
    let mut sends: Vec<u64> = Vec::new();
    let mut now = outage_ended;
    while let Some(at) = up.wake_at(now) {
        now = now.max(at);
        let out = up.poll(now).expect("wake_at promised this instant");
        sends.push(now);
        delivered.extend(decode(&out));
        assert!(
            now - outage_ended < 10 * 60 * 1_000,
            "a day's backlog should clear in minutes, not hours"
        );
    }

    // Ordered.
    let expected: Vec<u64> = (0..BACKLOG).map(|n| first_at + n * EVERY_S).collect();
    assert_eq!(delivered, expected, "oldest first, nothing reordered");

    // No duplicates — and nothing dropped, which `expected` already pins.
    let mut seen = delivered.clone();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), delivered.len(), "every reading exactly once");

    // Rate-limited: no sliding one-second window holds more than fifty.
    let worst = sends
        .iter()
        .map(|start| {
            sends
                .iter()
                .filter(|at| **at >= *start && **at < start + 1_000)
                .count()
        })
        .max()
        .unwrap_or(0);
    assert!(
        worst <= 50,
        "HUB-052 caps replay at 50 msg/s; the busiest second sent {worst}"
    );
}

#[test]
fn pending_reports_what_is_held() {
    let mut up = Uplink::new();
    assert!(up.pending().is_empty());

    up.telemetry(reading(1), NOW);
    up.event(alarm(1));
    let held = up.pending();
    assert_eq!(held.open_readings, 1);
    assert_eq!(held.events, 1);
    assert!(!held.is_empty());
}

#[test]
fn the_topic_suffixes_are_the_ones_the_broker_acl_names() {
    assert_eq!(Stream::Telemetry.suffix(), "up/telemetry");
    assert_eq!(Stream::Event.suffix(), "up/event");
}

// --- zone state (spec 06 §6.7, `up/state`) --------------------------------

fn zone_state(zone: u32, watered_today_s: u64) -> pb::ZoneState {
    pb::ZoneState {
        zone: Some(pb::ZoneId { value: zone }),
        watered_today_s,
        ..pb::ZoneState::default()
    }
}

/// State is a fact about now, so a newer one replaces an older one that has
/// not gone yet. A queue would replay a day of them after an outage.
#[test]
fn only_the_newest_state_of_a_zone_is_sent() {
    let mut up = Uplink::new();
    up.state(zone_state(1, 10));
    up.state(zone_state(2, 5));
    up.state(zone_state(1, 20));

    let mut sent = Vec::new();
    let mut now = 0;
    while let Some(out) = up.poll(now) {
        assert_eq!(out.stream, Stream::State);
        let s = pb::ZoneState::decode(out.payload.as_slice()).expect("a zone state");
        sent.push((s.zone.expect("a zone").value, s.watered_today_s));
        now += 20;
    }
    assert_eq!(sent, [(1, 20), (2, 5)]);
    assert!(up.pending().is_empty());
}

/// After an outage a person wants the garden as it is now, before the day of
/// history, and an alarm before either.
#[test]
fn state_goes_after_alarms_and_before_the_backlog() {
    let mut up = Uplink::new();
    up.batch(vec![reading(1)], None);
    up.state(zone_state(1, 0));
    up.event(alarm(1));

    assert_eq!(up.wake_at(0), Some(0));
    let order: Vec<Stream> = [0, 20, 40]
        .into_iter()
        .filter_map(|at| up.poll(at).map(|o| o.stream))
        .collect();
    assert_eq!(order, [Stream::Event, Stream::State, Stream::Telemetry]);
}

#[test]
fn a_waiting_state_wakes_the_link() {
    let mut up = Uplink::new();
    up.state(zone_state(1, 0));
    assert_eq!(up.wake_at(5), Some(5));
    assert_eq!(Stream::State.suffix(), "up/state");
}
