//! What ingest does with real messages and a real database (P3-T05).
//!
//! The Done-when asks for a thousand messages a second sustained into
//! TimescaleDB *on the reference VPS*. This machine is not that, so the
//! sustained figure is measured here and reported as a number rather than
//! asserted as a requirement — the same line P1-T16a draws between a check
//! that is architecture-portable and a measurement that is filed against
//! hardware. P3-T12 records the reference-VPS figure.
//!
//! The split follows HUB-032's precedent: a fast test on every push that
//! exercises the whole path, and an `--ignored` capacity test the nightly
//! job runs. `#[ignore]` here means "not on every push", never "not run".

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

mod harness;

use axum::http::StatusCode;
use harness::{batch, batch_at, Ingest};
use std::time::Instant;

/// The whole path, once: EMQX's shape of request in, rows in TimescaleDB
/// out. One message of a thousand readings is the backlog case a hub that
/// has been offline produces.
#[tokio::test]
async fn a_thousand_readings_arrive_as_one_message() {
    let ingest = Ingest::new().await;
    let status = ingest.forward("telemetry", &batch(1_000, 7)).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Two rows each: moisture and soil temperature.
    assert_eq!(ingest.readings().await, 2_000);
    assert_eq!(ingest.counter("canopy_ingest_messages_total"), 1);
    assert_eq!(ingest.counter("canopy_ingest_readings_total"), 2_000);
}

/// The Done-when's second half, at the level where it can be asserted on
/// any machine: refused, counted, and nothing written.
#[tokio::test]
async fn a_malformed_message_is_refused_and_counted_and_writes_nothing() {
    let ingest = Ingest::new().await;

    let status = ingest.forward("telemetry", b"not protobuf").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(ingest.readings().await, 0, "a malformed message wrote rows");
    assert_eq!(ingest.counter("canopy_ingest_rejected_total"), 1);
    assert_eq!(ingest.counter("canopy_ingest_messages_total"), 0);
}

/// A hub's messages carry no battery and no signal of its own. Console calls
/// a device offline by `last_seen`, so without this every hub is offline.
#[tokio::test]
async fn a_device_was_heard_from_whatever_it_said() {
    use prost::Message as _;
    use tendrix_genome::v1 as pb;

    let ingest = Ingest::new().await;
    let mut telemetry = pb::TelemetryBatch::decode(batch(1, 7).as_slice()).expect("ours");
    for item in &mut telemetry.items {
        item.battery_mv = 0;
        item.rssi_dbm = 0;
    }
    let state = pb::ZoneState {
        zone: Some(pb::ZoneId { value: 1 }),
        ..pb::ZoneState::default()
    };

    for (stream, payload) in [
        ("telemetry", telemetry.encode_to_vec()),
        ("state", state.encode_to_vec()),
    ] {
        sqlx::query("update device set last_seen = null, battery_mv = 3300 where site_id = $1")
            .bind(ingest.site)
            .execute(&ingest.pool)
            .await
            .expect("reset");
        assert!(ingest.forward(stream, &payload).await.is_success());
        let (seen, battery): (bool, Option<i32>) = sqlx::query_as(
            "select last_seen is not null, battery_mv from device where site_id = $1",
        )
        .bind(ingest.site)
        .fetch_one(&ingest.pool)
        .await
        .expect("the device");
        assert!(seen, "{stream} did not count as hearing from the device");
        assert_eq!(battery, Some(3_300), "what it did not say was erased");
    }
}

/// EMQX retries a 5xx. A message that will never decode must not be
/// retried, or one corrupt payload becomes a loop that outlives the device
/// that sent it.
#[tokio::test]
async fn a_permanently_bad_message_is_not_something_emqx_should_retry() {
    let ingest = Ingest::new().await;
    for (stream, payload) in [
        ("telemetry", b"rubbish".as_slice()),
        ("event", b"rubbish".as_slice()),
        ("state", b"rubbish".as_slice()),
    ] {
        let status = ingest.forward(stream, payload).await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "{stream} answered {status}, which EMQX would retry for ever"
        );
    }
}

/// The broker already refuses a device publishing outside its own site
/// (P3-T04). This is the other direction — a rule filter widened, or a
/// device row moved — and it must not write into somebody else's garden.
#[tokio::test]
async fn a_message_from_a_device_that_does_not_belong_here_writes_nothing() {
    let ingest = Ingest::new().await;

    let elsewhere: uuid::Uuid = sqlx::query_scalar(
        "with s as (insert into site (name, lat, lon, tz, topology)
                    values ('Next door', 0, 0, 'UTC', 'hub') returning id)
         insert into device (site_id, kind, name) select id, 'hub', 'Theirs' from s returning id",
    )
    .fetch_one(&ingest.pool)
    .await
    .expect("another site's device");

    let status = ingest
        .forward_as(&elsewhere.to_string(), "telemetry", &batch(5, 7))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(ingest.readings().await, 0);
    assert_eq!(ingest.counter("canopy_ingest_site_mismatch_total"), 1);

    let unknown = uuid::Uuid::new_v4();
    let status = ingest
        .forward_as(&unknown.to_string(), "telemetry", &batch(5, 7))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(ingest.counter("canopy_ingest_unknown_device_total"), 1);
}

/// A hub retrying an unacknowledged batch must not double its own history.
#[tokio::test]
async fn the_same_batch_twice_does_not_double_the_rows() {
    let ingest = Ingest::new().await;
    let payload = batch(50, 7);
    assert_eq!(
        ingest.forward("telemetry", &payload).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        ingest.forward("telemetry", &payload).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        ingest.readings().await,
        100,
        "a retry duplicated the backlog"
    );
}

/// CLD-032's throughput, measured rather than asserted.
///
/// Nightly, because it takes a quarter of a minute and because the number
/// it produces is about this machine. The floor it does assert is
/// deliberately far below the requirement: it is there to catch a
/// catastrophic regression — somebody replacing the batched `unnest`
/// insert with a loop — not to certify the reference VPS.
#[tokio::test]
#[ignore = "capacity: nightly, and the figure is about whatever machine ran it"]
async fn sustained_ingest_rate() {
    const MESSAGES: u64 = 2_000;
    const PER_MESSAGE: u64 = 20;
    /// EMQX's HTTP action pipelines, so measuring one request at a time
    /// would measure the round trip rather than the throughput.
    const IN_FLIGHT: usize = 32;

    let ingest = Ingest::new().await;
    // Every message covers its own stretch of time. Identical timestamps
    // are *replaced* rather than added (FW-003), so reusing them would
    // measure how fast PostgreSQL can discard a duplicate.
    let payloads: Vec<Vec<u8>> = (0..MESSAGES)
        .map(|n| batch_at(PER_MESSAGE, 1, n * PER_MESSAGE))
        .collect();

    let started = Instant::now();
    for chunk in payloads.chunks(IN_FLIGHT) {
        let sent = chunk.iter().map(|p| ingest.forward("telemetry", p));
        for status in futures_util::future::join_all(sent).await {
            assert_eq!(status, StatusCode::NO_CONTENT);
        }
    }
    let elapsed = started.elapsed();

    let rows = ingest.readings().await;
    let msg_per_s = MESSAGES as f64 / elapsed.as_secs_f64();
    let rows_per_s = rows as f64 / elapsed.as_secs_f64();
    println!(
        "ingest: {MESSAGES} messages ({rows} rows) in {:.2}s \
         = {msg_per_s:.0} msg/s, {rows_per_s:.0} rows/s",
        elapsed.as_secs_f64()
    );
    println!(
        "CLD-032 asks for 1,000 msg/s on the reference VPS (4 vCPU, 8 GB). \
         This is not that machine; P3-T12 records the real figure."
    );

    assert_eq!(rows, (MESSAGES * PER_MESSAGE * 2) as i64);
    assert!(
        msg_per_s > 100.0,
        "{msg_per_s:.0} msg/s is an order of magnitude below anything \
         workable; the batched insert has probably become a loop"
    );
}
