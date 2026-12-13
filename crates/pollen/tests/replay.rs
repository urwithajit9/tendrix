//! Replaying the hub's backlog to Canopy (P3-T08, HUB-052).
//!
//! The Done-when is here: **a twenty-four-hour offline replay, ordered,
//! no duplicates, rate-limited.** `tests/uplink.rs` already shows the
//! pacing and the ordering given a source of readings; this shows it
//! with the real source, a Rings database on disk, and with the cursor
//! that decides what has already gone.
//!
//! The question those two cannot answer separately is what happens
//! across a restart, which is most of what a replay *is*: a hub that
//! publishes a batch and dies before recording it must send that batch
//! again, and a hub that dies before publishing must not skip it.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use prost::Message as _;
use tendrix_genome::v1 as pb;
use tendrix_pollen::replay::Replay;
use tendrix_pollen::uplink::{Stream, Uplink};
use tendrix_rings::{Reading, ReadingKind, Rings};
use tendrix_seed::time::Ts;
use tendrix_seed::SensorId;

const T0: Ts = Ts(1_792_000_000);
const NOW_MS: u64 = 1_792_086_400_000;

async fn rings() -> (Rings, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = Rings::open(&dir.path().join("rings.db"))
        .await
        .expect("open rings.db");
    (db, dir)
}

fn reading(sensor: u16, at: Ts) -> Reading {
    Reading {
        sensor: SensorId(sensor),
        kind: ReadingKind::Moisture,
        at,
        value: 31.5,
    }
}

/// What identifies a reading on the wire: when, and which sensor.
///
/// The pair, not the timestamp — three sensors share every timestamp in
/// the replay below, so deduplicating on time alone would hide triple
/// delivery rather than catch it.
fn identity(item: &pb::Telemetry) -> (u64, u32) {
    let sensor = match &item.reading {
        Some(pb::telemetry::Reading::Soil(s)) => s.sensor.unwrap_or_default().value,
        other => panic!("expected a soil reading, got {other:?}"),
    };
    (item.at, sensor)
}

/// The reading timestamps inside a published telemetry message.
fn times(payload: &[u8]) -> Vec<u64> {
    pb::TelemetryBatch::decode(payload)
        .expect("a batch we just encoded")
        .items
        .iter()
        .map(|item| item.at)
        .collect()
}

// --- the cursor moves only on a confirmed publish ------------------------

#[tokio::test]
async fn a_backlog_is_read_from_rings_into_the_uplink() {
    let (db, _dir) = rings().await;
    for n in 0..5 {
        db.record_reading(reading(1, T0 + n)).await.expect("record");
    }

    let mut replay = Replay::new("canopy");
    let mut up = Uplink::new();
    let queued = replay.top_up(&db, &mut up).await.expect("top up");

    assert_eq!(queued, 5);
    let out = up.poll(NOW_MS).expect("a batch is waiting");
    assert_eq!(out.stream, Stream::Telemetry);
    assert_eq!(
        times(&out.payload),
        vec![T0.0, T0.0 + 1, T0.0 + 2, T0.0 + 3, T0.0 + 4]
    );
}

/// A hub that publishes and then dies must not lose the batch, so the
/// cursor cannot move when the batch is *queued*. It moves when the
/// session says the broker took it.
#[tokio::test]
async fn the_cursor_does_not_move_until_the_publish_is_confirmed() {
    let (db, _dir) = rings().await;
    for n in 0..3 {
        db.record_reading(reading(1, T0 + n)).await.expect("record");
    }

    let mut replay = Replay::new("canopy");
    let mut up = Uplink::new();
    replay.top_up(&db, &mut up).await.expect("top up");

    assert_eq!(
        db.reading_cursor("canopy").await.expect("cursor"),
        None,
        "queued is not sent"
    );

    let out = up.poll(NOW_MS).expect("a batch");
    assert!(
        db.reading_cursor("canopy").await.expect("cursor").is_none(),
        "handed to the session is not sent either"
    );

    replay.sent(&db, out.mark).await.expect("confirm");
    assert!(
        db.reading_cursor("canopy").await.expect("cursor").is_some(),
        "now it is sent"
    );
}

/// The other half: a hub that dies before the broker takes the batch
/// must offer it again, not skip it.
#[tokio::test]
async fn an_unconfirmed_batch_is_offered_again_after_a_restart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("rings.db");

    {
        let db = Rings::open(&path).await.expect("open");
        for n in 0..3 {
            db.record_reading(reading(1, T0 + n)).await.expect("record");
        }
        let mut replay = Replay::new("canopy");
        let mut up = Uplink::new();
        replay.top_up(&db, &mut up).await.expect("top up");
        let _never_confirmed = up.poll(NOW_MS).expect("a batch");
        // The hub dies here.
    }

    let db = Rings::open(&path).await.expect("reopen");
    let mut replay = Replay::new("canopy");
    let mut up = Uplink::new();
    let queued = replay.top_up(&db, &mut up).await.expect("top up");

    assert_eq!(queued, 3, "the unconfirmed batch is still pending");
    let out = up.poll(NOW_MS).expect("a batch");
    assert_eq!(times(&out.payload), vec![T0.0, T0.0 + 1, T0.0 + 2]);
}

/// A live telemetry batch and an event carry no mark, and confirming
/// one must not be read as confirming the backlog batch that happens to
/// be in flight.
#[tokio::test]
async fn confirming_a_message_that_carried_no_mark_moves_nothing() {
    let (db, _dir) = rings().await;
    db.record_reading(reading(1, T0)).await.expect("record");

    let mut replay = Replay::new("canopy");
    let mut up = Uplink::new();

    // A backlog batch *is* in flight — otherwise there is nothing for a
    // stray confirmation to advance, and this test would pass however
    // `sent` treated `None`.
    assert_eq!(replay.top_up(&db, &mut up).await.expect("top up"), 1);
    assert!(replay.is_waiting());

    replay.sent(&db, None).await.expect("confirm nothing");
    assert_eq!(
        db.reading_cursor("canopy").await.expect("cursor"),
        None,
        "a message that carried no position must not move one"
    );
    assert!(replay.is_waiting(), "and the backlog batch is still owed");

    // A mark from somewhere else is ignored the same way.
    replay
        .sent(&db, Some(9_999))
        .await
        .expect("confirm a stranger");
    assert_eq!(db.reading_cursor("canopy").await.expect("cursor"), None);
    assert!(replay.is_waiting());
}

/// A dropped connection leaves batches nobody will ever confirm.
#[tokio::test]
async fn a_lost_connection_puts_the_batch_back() {
    let (db, _dir) = rings().await;
    for n in 0..3 {
        db.record_reading(reading(1, T0 + n)).await.expect("record");
    }

    let mut replay = Replay::new("canopy");
    let mut up = Uplink::new();
    replay.top_up(&db, &mut up).await.expect("top up");
    let _handed_over = up.poll(NOW_MS).expect("a batch");

    assert_eq!(
        replay.top_up(&db, &mut up).await.expect("top up"),
        0,
        "nothing more goes out while a batch is unconfirmed"
    );

    replay.connection_lost();
    assert!(!replay.is_waiting());

    let mut up = Uplink::new();
    assert_eq!(
        replay.top_up(&db, &mut up).await.expect("top up"),
        3,
        "and the unconfirmed readings are offered again"
    );
}

#[tokio::test]
async fn nothing_pending_queues_nothing_and_stalls_nothing() {
    let (db, _dir) = rings().await;
    let mut replay = Replay::new("canopy");
    let mut up = Uplink::new();

    assert_eq!(replay.top_up(&db, &mut up).await.expect("top up"), 0);
    assert!(up.poll(NOW_MS).is_none(), "no empty batch on the wire");

    // And nothing is owed. A replay that recorded a batch it never sent
    // would wait for a confirmation that cannot arrive, and every later
    // top-up would answer zero with a full database behind it — a hub
    // that quietly stops uploading, which no assertion above can see.
    assert!(!replay.is_waiting(), "an empty backlog owes nothing");

    db.record_reading(reading(1, T0)).await.expect("record");
    assert_eq!(
        replay.top_up(&db, &mut up).await.expect("top up"),
        1,
        "the next reading still goes"
    );
}

// --- the Done-when --------------------------------------------------------

/// **P3-T08's first Done-when**, with Rings as the source.
///
/// A day off the air: three sensors reporting every twenty seconds,
/// 12,960 readings in sixty-five batches. Delivered oldest first, each
/// exactly once, and never more than fifty messages in any one second.
///
/// Three sensors rather than one because the index this walks exists to
/// order *across* them — a per-series walk would produce a plausible
/// answer that is not oldest-first, and one sensor cannot tell the
/// difference. Twenty seconds rather than five because the inserts are
/// the slow part and four times as many readings proved nothing extra.
#[tokio::test(flavor = "multi_thread")]
async fn a_day_offline_replays_from_rings_in_order_without_duplicates() {
    const EVERY_S: u64 = 20;
    const PER_SENSOR: u64 = 24 * 60 * 60 / EVERY_S;
    const SENSORS: u16 = 3;

    let (db, _dir) = rings().await;
    let first = T0;
    for n in 0..PER_SENSOR {
        for sensor in 1..=SENSORS {
            db.record_reading(reading(sensor, first + n * EVERY_S))
                .await
                .expect("record");
        }
    }

    let mut replay = Replay::new("canopy");
    let mut up = Uplink::new();
    let mut delivered: Vec<(u64, u32)> = Vec::new();
    let mut sends: Vec<u64> = Vec::new();
    let mut now = NOW_MS;

    loop {
        replay.top_up(&db, &mut up).await.expect("top up");
        let Some(at) = up.wake_at(now) else { break };
        now = now.max(at);
        let out = up.poll(now).expect("wake_at promised this instant");
        sends.push(now);
        let batch = pb::TelemetryBatch::decode(out.payload.as_slice()).expect("a batch");
        delivered.extend(batch.items.iter().map(identity));
        replay.sent(&db, out.mark).await.expect("confirm");

        assert!(
            now - NOW_MS < 30 * 60 * 1_000,
            "a day's backlog should clear in minutes"
        );
    }

    let total = usize::try_from(PER_SENSOR).unwrap_or(0) * usize::from(SENSORS);
    assert_eq!(delivered.len(), total, "every reading, and no more");

    // Ordered: timestamps never go backwards across the whole stream.
    let order: Vec<u64> = delivered.iter().map(|(at, _)| *at).collect();
    let mut sorted = order.clone();
    sorted.sort_unstable();
    assert_eq!(order, sorted, "oldest first, across every batch");

    // No duplicates. Three sensors share each timestamp, so the pair is
    // the identity — a plain dedup on time would hide triple delivery.
    let mut keys = delivered.clone();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), total, "every (time, sensor) exactly once");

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

    // And Rings agrees there is nothing left.
    assert!(db
        .pending_readings("canopy", 10)
        .await
        .expect("pending")
        .is_empty());
}

// --- what Canopy makes of it ---------------------------------------------

/// Rings keeps one row per value, and Canopy refuses a frame with a missing
/// value in it. So the rows of one frame have to leave as one frame, also
/// when there are more of them than fit in one batch. Decoded with Canopy's
/// own decoder, because each side on its own looked right.
#[tokio::test]
async fn every_measurement_the_hub_stored_is_one_canopy_keeps() {
    const FRAMES: u64 = 120;
    let (db, _dir) = rings().await;
    let kinds = [
        (1, ReadingKind::Moisture, 31.5),
        (1, ReadingKind::SoilTemp, 18.5),
        (2, ReadingKind::AirTemp, 24.0),
        (2, ReadingKind::Humidity, 55.0),
        (2, ReadingKind::Lux, 900.0),
        (2, ReadingKind::Co2, 420.0),
        (3, ReadingKind::Leak, 0.0),
    ];
    for n in 0..FRAMES {
        for (sensor, kind, value) in kinds {
            db.record_reading(Reading {
                sensor: SensorId(sensor),
                kind,
                at: T0 + n,
                value,
            })
            .await
            .expect("record");
        }
    }

    let now = time::OffsetDateTime::from_unix_timestamp(1_792_086_400).expect("a time");
    let mut replay = Replay::new("canopy");
    let mut up = Uplink::new();
    let mut at = NOW_MS;
    let mut kept = Vec::new();
    while replay.top_up(&db, &mut up).await.expect("top up") > 0 {
        at = at.max(up.wake_at(at).expect("a batch is waiting"));
        let out = up.poll(at).expect("a batch");
        let got = tendrix_canopy_ingest::decode::decode_lenient(
            tendrix_canopy_ingest::decode::Stream::Telemetry,
            &out.payload,
            now,
        )
        .expect("Canopy reads the batch");
        assert_eq!(got.rejected, 0, "Canopy dropped what the hub sent");
        kept.extend(
            got.readings
                .iter()
                .map(|r| (r.at.unix_timestamp(), r.sensor_id, r.kind)),
        );
        replay.sent(&db, out.mark).await.expect("confirm");
    }

    let all = kept.len();
    kept.sort_unstable();
    kept.dedup();
    assert_eq!(kept.len(), all, "nothing twice");
    assert_eq!(all, usize::try_from(FRAMES).unwrap_or(0) * kinds.len());
}
