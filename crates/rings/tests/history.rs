//! Rings: storing and querying the hub's history (P1-T11, HUB-040…044).
//!
//! Rings is the only part of the hub that is allowed to forget things, which is
//! what makes its rules worth testing precisely. Retention that is too eager
//! destroys the record a person needs after an incident; retention that never
//! runs fills the hub's disk, and a hub with no disk space cannot persist
//! Heartwood's safety state (HUB-012) — so this is nearer the safety path than
//! a history service first appears.

// Test-harness helpers: `allow-expect-in-tests` and friends only cover `#[test]`
// functions, not the helpers they call.
#![allow(clippy::expect_used, clippy::panic)]

use tendrix_rings::{Event, Reading, ReadingKind, Resolution, Rings};
use tendrix_seed::time::{Ts, DAY, HOUR, MINUTE};
use tendrix_seed::SensorId;

async fn rings() -> (Rings, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = Rings::open(&dir.path().join("rings.db"))
        .await
        .expect("open rings.db");
    (db, dir)
}

fn reading(sensor: u16, kind: ReadingKind, at: Ts, value: f32) -> Reading {
    Reading {
        sensor: SensorId(sensor),
        kind,
        at,
        value,
    }
}

// ---------------------------------------------------------------------------
// HUB-040 — store every reading, action and notification
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_reading_can_be_read_back() {
    let (db, _dir) = rings().await;
    db.record_reading(reading(1, ReadingKind::Moisture, Ts(1_000), 31.5))
        .await
        .expect("record");

    let got = db
        .readings(
            SensorId(1),
            ReadingKind::Moisture,
            Ts(0),
            Ts(2_000),
            Resolution::Raw,
        )
        .await
        .expect("query");
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].at, Ts(1_000));
    assert!((got[0].value - 31.5).abs() < f32::EPSILON);
}

/// A device that resends a reading — the retry in FW-003 — must not create a
/// second row, or the hourly averages are quietly wrong.
#[tokio::test]
async fn the_same_reading_twice_is_stored_once() {
    let (db, _dir) = rings().await;
    let r = reading(1, ReadingKind::Moisture, Ts(1_000), 31.5);
    db.record_reading(r).await.expect("first");
    db.record_reading(r).await.expect("duplicate");

    let got = db
        .readings(
            SensorId(1),
            ReadingKind::Moisture,
            Ts(0),
            Ts(2_000),
            Resolution::Raw,
        )
        .await
        .expect("query");
    assert_eq!(got.len(), 1, "a resent reading created a second row");
}

/// One sensor reports several kinds; they must not overwrite each other.
#[tokio::test]
async fn kinds_are_stored_separately() {
    let (db, _dir) = rings().await;
    for (kind, value) in [
        (ReadingKind::Moisture, 31.5),
        (ReadingKind::SoilTemp, 18.0),
        (ReadingKind::Battery, 3100.0),
    ] {
        db.record_reading(reading(1, kind, Ts(1_000), value))
            .await
            .expect("record");
    }
    for (kind, expected) in [
        (ReadingKind::Moisture, 31.5),
        (ReadingKind::SoilTemp, 18.0),
        (ReadingKind::Battery, 3100.0),
    ] {
        let got = db
            .readings(SensorId(1), kind, Ts(0), Ts(2_000), Resolution::Raw)
            .await
            .expect("query");
        assert_eq!(got.len(), 1, "{kind:?}");
        assert!((got[0].value - expected).abs() < 0.01, "{kind:?}");
    }
}

#[tokio::test]
async fn events_are_stored_and_queryable_by_kind() {
    let (db, _dir) = rings().await;
    db.record_event(&Event::new(
        Ts(100),
        "heartwood",
        "action",
        b"opened".to_vec(),
    ))
    .await
    .expect("record action");
    db.record_event(&Event::new(Ts(200), "cambium", "notify", b"dry".to_vec()))
        .await
        .expect("record notification");
    db.record_event(&Event::new(Ts(300), "heartwood", "alarm", b"leak".to_vec()))
        .await
        .expect("record alarm");

    let all = db.events(Ts(0), Ts(1_000), None).await.expect("all");
    assert_eq!(all.len(), 3);
    let alarms = db
        .events(Ts(0), Ts(1_000), Some("alarm"))
        .await
        .expect("alarms");
    assert_eq!(alarms.len(), 1);
    assert_eq!(alarms[0].body, b"leak");
    assert_eq!(alarms[0].source, "heartwood");
}

/// A query asks for a window, and must not quietly include its edges wrongly:
/// an off-by-one here shows up as a reading appearing in two different days.
#[tokio::test]
async fn a_query_window_includes_its_start_and_excludes_its_end() {
    let (db, _dir) = rings().await;
    for at in [Ts(100), Ts(200), Ts(300)] {
        db.record_reading(reading(1, ReadingKind::Moisture, at, 30.0))
            .await
            .expect("record");
    }
    let got = db
        .readings(
            SensorId(1),
            ReadingKind::Moisture,
            Ts(100),
            Ts(300),
            Resolution::Raw,
        )
        .await
        .expect("query");
    let times: Vec<u64> = got.iter().map(|r| r.at.0).collect();
    assert_eq!(times, vec![100, 200], "window should be [start, end)");
}

#[tokio::test]
async fn results_come_back_in_time_order() {
    let (db, _dir) = rings().await;
    for at in [Ts(500), Ts(100), Ts(300), Ts(200)] {
        db.record_reading(reading(1, ReadingKind::Moisture, at, 30.0))
            .await
            .expect("record");
    }
    let got = db
        .readings(
            SensorId(1),
            ReadingKind::Moisture,
            Ts(0),
            Ts(1_000),
            Resolution::Raw,
        )
        .await
        .expect("query");
    let times: Vec<u64> = got.iter().map(|r| r.at.0).collect();
    assert_eq!(times, vec![100, 200, 300, 500]);
}

// ---------------------------------------------------------------------------
// HUB-041 / HUB-042 — hourly aggregates, and querying at either resolution
// ---------------------------------------------------------------------------

#[tokio::test]
async fn hourly_aggregation_keeps_min_avg_and_max() {
    let (db, _dir) = rings().await;
    // Four readings inside one hour.
    for (n, value) in [(0_u64, 20.0_f32), (10, 30.0), (20, 40.0), (30, 50.0)] {
        db.record_reading(reading(1, ReadingKind::Moisture, Ts(n * MINUTE), value))
            .await
            .expect("record");
    }
    let rows = db.aggregate_hourly(Ts(2 * HOUR)).await.expect("aggregate");
    assert_eq!(rows, 1, "one hour should produce one aggregate row");

    let got = db
        .readings(
            SensorId(1),
            ReadingKind::Moisture,
            Ts(0),
            Ts(2 * HOUR),
            Resolution::Hourly,
        )
        .await
        .expect("query hourly");
    assert_eq!(got.len(), 1);
    let h = &got[0];
    // The average is what a chart draws; min and max are what show a spike that
    // the average would hide.
    assert!((h.value - 35.0).abs() < 0.01, "avg: {}", h.value);
    assert_eq!(h.min.map(|v| v as i32), Some(20));
    assert_eq!(h.max.map(|v| v as i32), Some(50));
    assert_eq!(h.count, 4);
}

/// Running the job twice must not double-count; it runs on a timer and a hub
/// that restarts will run it again over the same hour.
#[tokio::test]
async fn aggregating_twice_is_harmless() {
    let (db, _dir) = rings().await;
    for n in 0..4_u64 {
        db.record_reading(reading(1, ReadingKind::Moisture, Ts(n * 10 * MINUTE), 30.0))
            .await
            .expect("record");
    }
    db.aggregate_hourly(Ts(2 * HOUR)).await.expect("first");
    db.aggregate_hourly(Ts(2 * HOUR)).await.expect("second");

    let got = db
        .readings(
            SensorId(1),
            ReadingKind::Moisture,
            Ts(0),
            Ts(2 * HOUR),
            Resolution::Hourly,
        )
        .await
        .expect("query");
    assert_eq!(got.len(), 1, "the hour was aggregated twice");
    assert_eq!(got[0].count, 4, "readings were counted twice");
}

/// The current hour is still filling. Aggregating it would store an average
/// over a partial hour and then never revisit it.
#[tokio::test]
async fn the_hour_in_progress_is_not_aggregated_yet() {
    let (db, _dir) = rings().await;
    db.record_reading(reading(1, ReadingKind::Moisture, Ts(10 * MINUTE), 30.0))
        .await
        .expect("record");
    let rows = db
        .aggregate_hourly(Ts(30 * MINUTE))
        .await
        .expect("aggregate");
    assert_eq!(rows, 0, "aggregated an hour that has not finished");
}

// ---------------------------------------------------------------------------
// HUB-041 — retention: raw 7 days, hourly and events 400 days
// ---------------------------------------------------------------------------

#[tokio::test]
async fn retention_drops_raw_readings_after_seven_days_but_keeps_the_hourly() {
    let (db, _dir) = rings().await;
    let now = Ts(30 * DAY);
    // One reading 10 days ago, one yesterday.
    db.record_reading(reading(1, ReadingKind::Moisture, Ts(20 * DAY), 30.0))
        .await
        .expect("old");
    db.record_reading(reading(1, ReadingKind::Moisture, Ts(29 * DAY), 31.0))
        .await
        .expect("recent");
    db.aggregate_hourly(now).await.expect("aggregate");

    let report = db.apply_retention(now).await.expect("retention");
    assert_eq!(
        report.raw_deleted, 1,
        "the 10-day-old raw reading should go"
    );

    let raw = db
        .readings(
            SensorId(1),
            ReadingKind::Moisture,
            Ts(0),
            now,
            Resolution::Raw,
        )
        .await
        .expect("raw");
    assert_eq!(raw.len(), 1, "only the recent raw reading should remain");
    assert_eq!(raw[0].at, Ts(29 * DAY));

    // The hourly summary of the deleted reading must survive: that is the whole
    // point of aggregating before deleting.
    let hourly = db
        .readings(
            SensorId(1),
            ReadingKind::Moisture,
            Ts(0),
            now,
            Resolution::Hourly,
        )
        .await
        .expect("hourly");
    assert_eq!(hourly.len(), 2, "hourly history was lost with the raw rows");
}

/// Deleting a raw reading that has not been summarised yet loses it outright.
#[tokio::test]
async fn retention_never_deletes_raw_readings_that_were_never_aggregated() {
    let (db, _dir) = rings().await;
    let now = Ts(30 * DAY);
    db.record_reading(reading(1, ReadingKind::Moisture, Ts(20 * DAY), 30.0))
        .await
        .expect("record");

    // No aggregation run at all.
    let report = db.apply_retention(now).await.expect("retention");
    assert_eq!(
        report.raw_deleted, 0,
        "a reading was deleted before it was ever summarised"
    );
    let raw = db
        .readings(
            SensorId(1),
            ReadingKind::Moisture,
            Ts(0),
            now,
            Resolution::Raw,
        )
        .await
        .expect("raw");
    assert_eq!(raw.len(), 1);
}

#[tokio::test]
async fn hourly_and_events_are_kept_for_four_hundred_days() {
    let (db, _dir) = rings().await;
    let now = Ts(500 * DAY);
    db.record_event(&Event::new(Ts(50 * DAY), "heartwood", "alarm", vec![]))
        .await
        .expect("very old");
    db.record_event(&Event::new(Ts(200 * DAY), "heartwood", "alarm", vec![]))
        .await
        .expect("within retention");

    let report = db.apply_retention(now).await.expect("retention");
    assert_eq!(report.events_deleted, 1);
    let left = db.events(Ts(0), now, None).await.expect("events");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].at, Ts(200 * DAY));
}

// ---------------------------------------------------------------------------
// HUB-043 — upload cursors for Pollen
// ---------------------------------------------------------------------------

/// Pollen replays after an outage, oldest first, and must not resend what it
/// has already uploaded or skip what it has not (HUB-052).
#[tokio::test]
async fn an_upload_cursor_tracks_what_pollen_has_sent() {
    let (db, _dir) = rings().await;
    for n in 0..5_u64 {
        db.record_event(&Event::new(Ts(n * 100), "cambium", "notify", vec![]))
            .await
            .expect("record");
    }
    assert_eq!(db.upload_cursor("events").await.expect("cursor"), 0);

    let batch = db.pending_events("events", 3).await.expect("pending");
    assert_eq!(batch.len(), 3, "should hand over a bounded batch");
    let times: Vec<u64> = batch.iter().map(|e| e.at.0).collect();
    assert_eq!(times, vec![0, 100, 200], "oldest first (HUB-052)");

    let last = batch.last().expect("non-empty").id;
    db.set_upload_cursor("events", last).await.expect("advance");

    let next = db.pending_events("events", 3).await.expect("pending");
    let times: Vec<u64> = next.iter().map(|e| e.at.0).collect();
    assert_eq!(times, vec![300, 400], "the first batch was sent again");

    db.set_upload_cursor("events", next.last().expect("non-empty").id)
        .await
        .expect("advance");
    assert!(db
        .pending_events("events", 3)
        .await
        .expect("pending")
        .is_empty());
}

/// Each stream advances on its own, or enabling a second consumer would make
/// the first skip messages.
#[tokio::test]
async fn upload_cursors_are_per_stream() {
    let (db, _dir) = rings().await;
    for n in 0..3_u64 {
        db.record_event(&Event::new(Ts(n * 100), "cambium", "notify", vec![]))
            .await
            .expect("record");
    }
    let batch = db.pending_events("events", 10).await.expect("pending");
    db.set_upload_cursor("events", batch.last().expect("n").id)
        .await
        .expect("advance");

    assert!(db.pending_events("events", 10).await.expect("p").is_empty());
    assert_eq!(
        db.pending_events("audit", 10).await.expect("p").len(),
        3,
        "a second stream must start from the beginning"
    );
}

/// A cursor must survive a restart, or every reconnect re-uploads everything.
#[tokio::test]
async fn an_upload_cursor_survives_reopening_the_database() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("rings.db");
    {
        let db = Rings::open(&path).await.expect("open");
        db.record_event(&Event::new(Ts(1), "cambium", "notify", vec![]))
            .await
            .expect("record");
        db.set_upload_cursor("events", 1).await.expect("set");
    }
    let db = Rings::open(&path).await.expect("reopen");
    assert_eq!(db.upload_cursor("events").await.expect("cursor"), 1);
}

// ---------------------------------------------------------------------------
// Reopening
// ---------------------------------------------------------------------------

#[tokio::test]
async fn data_survives_reopening() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("rings.db");
    {
        let db = Rings::open(&path).await.expect("open");
        db.record_reading(reading(1, ReadingKind::Moisture, Ts(1_000), 31.5))
            .await
            .expect("record");
    }
    let db = Rings::open(&path).await.expect("reopen");
    let got = db
        .readings(
            SensorId(1),
            ReadingKind::Moisture,
            Ts(0),
            Ts(2_000),
            Resolution::Raw,
        )
        .await
        .expect("query");
    assert_eq!(got.len(), 1);
}

/// Opening the same file twice must not wipe it: `heartwood-svc` restarting
/// while `rings` is running is an ordinary event.
#[tokio::test]
async fn opening_an_existing_database_does_not_reset_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("rings.db");
    let a = Rings::open(&path).await.expect("open");
    a.record_reading(reading(1, ReadingKind::Moisture, Ts(1), 1.0))
        .await
        .expect("record");
    let b = Rings::open(&path).await.expect("open again");
    let got = b
        .readings(
            SensorId(1),
            ReadingKind::Moisture,
            Ts(0),
            Ts(100),
            Resolution::Raw,
        )
        .await
        .expect("query");
    assert_eq!(got.len(), 1, "the second open cleared the database");
}
