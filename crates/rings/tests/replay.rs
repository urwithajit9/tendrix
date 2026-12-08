//! Reading the backlog out of Rings, oldest first (P3-T08, HUB-052).
//!
//! HUB-052 says Pollen replays from Rings after an outage, oldest first.
//! `event` could already do that — it has an `INTEGER PRIMARY KEY` and an
//! upload cursor. `reading` could not: it is `WITHOUT ROWID` on
//! `(sensor, kind, ts)`, so there was no global oldest-first position to
//! resume from, and a cross-sensor scan by time was a sort rather than an
//! index walk.
//!
//! The fix is an index on `(ts, sensor, kind)` and a cursor that is that
//! triple. Which creates the problem these tests exist for: **FW-003 lets
//! a device hold twelve unsent readings and send them in a later batch**,
//! so a reading whose timestamp is older than the cursor can be written
//! after the cursor has gone past it. A plain `ts > last_ts` would drop
//! it on the floor, and nothing downstream would ever know.

#![allow(clippy::expect_used, clippy::panic)]

use sqlx::Row as _;
use tendrix_rings::{Reading, ReadingCursor, ReadingKind, Rings};
use tendrix_seed::time::{Ts, MINUTE};
use tendrix_seed::SensorId;

const STREAM: &str = "canopy";
const T0: Ts = Ts(1_792_000_000);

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

/// The timestamps of a batch, which is what ordering claims are about.
fn times(batch: &[Reading]) -> Vec<u64> {
    batch.iter().map(|r| r.at.0).collect()
}

/// Drains the whole stream in `limit`-sized batches, advancing the cursor
/// after each, exactly as Pollen will.
async fn drain(db: &Rings, limit: u32) -> Vec<Reading> {
    let mut all = Vec::new();
    loop {
        let batch = db
            .pending_readings(STREAM, limit)
            .await
            .expect("pending readings");
        let Some(last) = batch.last() else { break };
        db.set_reading_cursor(STREAM, ReadingCursor::of(last))
            .await
            .expect("advance the cursor");
        all.extend(batch);
    }
    all
}

// --- oldest first, across every sensor -----------------------------------

#[tokio::test]
async fn readings_come_back_oldest_first_across_sensors_and_kinds() {
    let (db, _dir) = rings().await;
    // Written in a deliberately unhelpful order, and interleaved across
    // two sensors and two kinds so a per-series walk would not produce
    // this answer.
    for (sensor, kind, at) in [
        (2, ReadingKind::AirTemp, T0 + 30),
        (1, ReadingKind::Moisture, T0),
        (2, ReadingKind::Moisture, T0 + 10),
        (1, ReadingKind::AirTemp, T0 + 20),
        (1, ReadingKind::Moisture, T0 + 40),
    ] {
        db.record_reading(reading(sensor, kind, at, 1.0))
            .await
            .expect("record");
    }

    let got = db.pending_readings(STREAM, 100).await.expect("pending");
    assert_eq!(
        times(&got),
        vec![T0.0, T0.0 + 10, T0.0 + 20, T0.0 + 30, T0.0 + 40]
    );
}

#[tokio::test]
async fn the_cursor_resumes_where_it_stopped() {
    let (db, _dir) = rings().await;
    for n in 0..10 {
        db.record_reading(reading(1, ReadingKind::Moisture, T0 + n, 1.0))
            .await
            .expect("record");
    }

    let first = db.pending_readings(STREAM, 4).await.expect("pending");
    assert_eq!(times(&first), vec![T0.0, T0.0 + 1, T0.0 + 2, T0.0 + 3]);

    let last = first.last().copied().expect("a non-empty batch");
    db.set_reading_cursor(STREAM, ReadingCursor::of(&last))
        .await
        .expect("advance");

    let second = db.pending_readings(STREAM, 4).await.expect("pending");
    assert_eq!(
        times(&second),
        vec![T0.0 + 4, T0.0 + 5, T0.0 + 6, T0.0 + 7],
        "resumes after the cursor, with no overlap and nothing skipped"
    );
}

#[tokio::test]
async fn a_drained_stream_has_nothing_pending() {
    let (db, _dir) = rings().await;
    for n in 0..5 {
        db.record_reading(reading(1, ReadingKind::Moisture, T0 + n, 1.0))
            .await
            .expect("record");
    }

    let all = drain(&db, 2).await;
    assert_eq!(all.len(), 5);
    assert!(db
        .pending_readings(STREAM, 100)
        .await
        .expect("pending")
        .is_empty());
}

#[tokio::test]
async fn every_reading_is_delivered_exactly_once() {
    let (db, _dir) = rings().await;
    for sensor in 1..=3 {
        for n in 0..20 {
            db.record_reading(reading(sensor, ReadingKind::Moisture, T0 + n * 5, 1.0))
                .await
                .expect("record");
        }
    }

    let all = drain(&db, 7).await;
    assert_eq!(all.len(), 60, "nothing lost");

    let mut keys: Vec<_> = all.iter().map(|r| (r.at.0, r.sensor.0, r.kind)).collect();
    let before = keys.len();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), before, "nothing twice");

    let mut sorted = times(&all);
    sorted.sort_unstable();
    assert_eq!(times(&all), sorted, "and in order throughout");
}

// --- FW-003: a device sends what it was holding --------------------------

/// The case the `ts` cursor exists to get wrong.
///
/// A Stem out of range keeps up to twelve readings in RTC memory and
/// sends them in a later batch. By then the hub has stored and uploaded
/// newer readings from other devices, so the cursor is already past the
/// timestamps on the ones that just arrived.
#[tokio::test]
async fn a_reading_that_arrives_late_is_still_sent() {
    let (db, _dir) = rings().await;

    // Sensor 2 reports normally and the backlog is uploaded.
    for n in 0..5 {
        db.record_reading(reading(2, ReadingKind::AirTemp, T0 + n * MINUTE, 20.0))
            .await
            .expect("record");
    }
    let sent = drain(&db, 100).await;
    assert_eq!(sent.len(), 5);

    // Sensor 1 comes back into range and delivers what it was holding —
    // all of it older than the cursor.
    for n in 0..3 {
        db.record_reading(reading(1, ReadingKind::Moisture, T0 + n * MINUTE, 31.0))
            .await
            .expect("record");
    }

    let late = db.pending_readings(STREAM, 100).await.expect("pending");
    assert_eq!(
        times(&late),
        vec![T0.0, T0.0 + MINUTE, T0.0 + 2 * MINUTE],
        "FW-003's twelve held readings must not be dropped for being old"
    );
}

#[tokio::test]
async fn a_late_reading_is_sent_once_and_not_again() {
    let (db, _dir) = rings().await;
    for n in 0..3 {
        db.record_reading(reading(2, ReadingKind::AirTemp, T0 + n * MINUTE, 20.0))
            .await
            .expect("record");
    }
    drain(&db, 100).await;

    db.record_reading(reading(1, ReadingKind::Moisture, T0, 31.0))
        .await
        .expect("record");

    let first = drain(&db, 100).await;
    assert_eq!(times(&first), vec![T0.0], "the late reading goes");

    let second = drain(&db, 100).await;
    assert!(second.is_empty(), "and does not go a second time");
}

#[tokio::test]
async fn a_late_reading_and_a_new_one_both_arrive_in_order() {
    let (db, _dir) = rings().await;
    db.record_reading(reading(2, ReadingKind::AirTemp, T0 + 10 * MINUTE, 20.0))
        .await
        .expect("record");
    drain(&db, 100).await;

    // One from before the cursor, one from after.
    db.record_reading(reading(1, ReadingKind::Moisture, T0, 31.0))
        .await
        .expect("record");
    db.record_reading(reading(1, ReadingKind::Moisture, T0 + 20 * MINUTE, 32.0))
        .await
        .expect("record");

    let got = drain(&db, 100).await;
    assert_eq!(times(&got), vec![T0.0, T0.0 + 20 * MINUTE]);
}

/// A reading rewritten at a timestamp already uploaded is not a new
/// reading. `record_reading` upserts so a device's retry (FW-003) does
/// not skew the hourly average; the same retry must not re-upload.
#[tokio::test]
async fn rewriting_an_already_sent_reading_does_not_resend_it() {
    let (db, _dir) = rings().await;
    db.record_reading(reading(1, ReadingKind::Moisture, T0, 31.0))
        .await
        .expect("record");
    drain(&db, 100).await;

    db.record_reading(reading(1, ReadingKind::Moisture, T0, 31.5))
        .await
        .expect("the same key again");

    assert!(
        db.pending_readings(STREAM, 100)
            .await
            .expect("pending")
            .is_empty(),
        "a retry of something already uploaded is not a new reading"
    );
}

/// The backfill queue is an exception path and must stay one.
///
/// Queuing every reading would deliver the same readings — the walk
/// forward already covers them and the query merges by key — so no
/// delivery test can see it. What it would do is grow a second row for
/// every reading ever stored, against HUB-044's 2 GB budget, until
/// somebody looked.
#[tokio::test]
async fn readings_that_arrive_in_order_are_not_queued_for_backfill() {
    let (db, _dir) = rings().await;

    // Establish a cursor, so "ahead of it" is a meaningful position and
    // the check below is not passing merely because there is no cursor
    // for the insert to compare against.
    db.record_reading(reading(1, ReadingKind::Moisture, T0, 31.0))
        .await
        .expect("record");
    drain(&db, 100).await;
    assert!(db.reading_cursor(STREAM).await.expect("cursor").is_some());

    // Twenty readings, every one of them ahead of that cursor. Counted
    // before draining: the drain clears the queue, so a check after it
    // would pass however many rows had been written.
    for n in 1..=20 {
        db.record_reading(reading(1, ReadingKind::Moisture, T0 + n * MINUTE, 31.0))
            .await
            .expect("record");
    }
    assert_eq!(backfill_rows(&db).await, 0, "nothing was late");
    drain(&db, 100).await;

    // And the queue empties again after a late reading has been sent,
    // rather than keeping the row for ever.
    db.record_reading(reading(2, ReadingKind::AirTemp, T0, 20.0))
        .await
        .expect("record");
    assert_eq!(backfill_rows(&db).await, 1, "that one was late");

    drain(&db, 100).await;
    assert_eq!(backfill_rows(&db).await, 0, "and is not kept once sent");
}

async fn backfill_rows(db: &Rings) -> i64 {
    sqlx::query("SELECT count(*) AS n FROM reading_backfill")
        .fetch_one(db.pool())
        .await
        .expect("count")
        .try_get::<i64, _>("n")
        .expect("a count")
}

// --- the cursor itself ----------------------------------------------------

#[tokio::test]
async fn a_stream_with_no_cursor_starts_at_the_beginning() {
    let (db, _dir) = rings().await;
    db.record_reading(reading(1, ReadingKind::Moisture, T0, 31.0))
        .await
        .expect("record");

    assert_eq!(
        db.reading_cursor(STREAM).await.expect("cursor"),
        None,
        "nothing has been uploaded yet"
    );
    assert_eq!(
        db.pending_readings(STREAM, 100)
            .await
            .expect("pending")
            .len(),
        1
    );
}

#[tokio::test]
async fn two_streams_keep_separate_positions() {
    let (db, _dir) = rings().await;
    for n in 0..4 {
        db.record_reading(reading(1, ReadingKind::Moisture, T0 + n, 1.0))
            .await
            .expect("record");
    }

    let batch = db.pending_readings(STREAM, 2).await.expect("pending");
    let last = batch.last().copied().expect("non-empty");
    db.set_reading_cursor(STREAM, ReadingCursor::of(&last))
        .await
        .expect("advance");

    assert_eq!(db.pending_readings(STREAM, 100).await.expect("x").len(), 2);
    assert_eq!(
        db.pending_readings("somewhere-else", 100)
            .await
            .expect("x")
            .len(),
        4,
        "another stream has not uploaded anything"
    );
}

#[tokio::test]
async fn the_limit_bounds_the_batch() {
    let (db, _dir) = rings().await;
    for n in 0..50 {
        db.record_reading(reading(1, ReadingKind::Moisture, T0 + n, 1.0))
            .await
            .expect("record");
    }

    assert_eq!(db.pending_readings(STREAM, 10).await.expect("x").len(), 10);
}

/// What the index is for, asserted rather than assumed.
///
/// The forward walk must *seek* to the cursor and read from there. The
/// first version of `pending_readings` `OR`-ed the backfill into the same
/// statement, and its plan said `SCAN reading USING INDEX reading_ts` —
/// correct answers, but every poll walked a week of index entries to
/// find the few new ones. A plan that says `SCAN`, or that builds a
/// `TEMP B-TREE` to satisfy the `ORDER BY`, means the index is no longer
/// earning the second copy of the key it costs.
#[tokio::test]
async fn the_forward_walk_seeks_to_the_cursor_and_never_sorts() {
    let (db, _dir) = rings().await;
    let plan = explain(
        &db,
        "SELECT ts, sensor, kind, value FROM reading
          WHERE (ts, sensor, kind) > (1, 2, 3)
          ORDER BY ts, sensor, kind
          LIMIT 200",
    )
    .await;

    assert!(
        plan.contains("SEARCH") && plan.contains("reading_ts"),
        "the forward walk should seek into reading_ts; the plan was:\n{plan}"
    );
    assert!(
        !plan.contains("TEMP B-TREE"),
        "the index should satisfy the ORDER BY; the plan was:\n{plan}"
    );
}

#[tokio::test]
async fn the_backfill_lookup_is_keyed_by_stream() {
    let (db, _dir) = rings().await;
    let plan = explain(
        &db,
        "SELECT r.ts, r.sensor, r.kind, r.value
           FROM reading_backfill b
           JOIN reading r ON r.ts = b.ts AND r.sensor = b.sensor AND r.kind = b.kind
          WHERE b.stream = 'canopy'
          ORDER BY b.ts, b.sensor, b.kind
          LIMIT 200",
    )
    .await;

    // SQLite names the alias, not the table, so `b` and `r`.
    assert!(
        plan.contains("SEARCH b USING PRIMARY KEY"),
        "the queue should be reached by its key, not scanned; the plan was:\n{plan}"
    );
    assert!(
        plan.contains("SEARCH r USING PRIMARY KEY"),
        "and each row fetched by its key; the plan was:\n{plan}"
    );
    assert!(
        !plan.contains("TEMP B-TREE"),
        "its primary key already orders it; the plan was:\n{plan}"
    );
}

async fn explain(db: &Rings, query: &str) -> String {
    // EXPLAIN plans against the connection's cached schema without checking
    // it is current; a real read does check. A pool connection that cached
    // the schema before migrate() created reading_ts would otherwise plan
    // as if the index did not exist (failed CI 2026-12-08, passed locally).
    let mut conn = db.pool().acquire().await.expect("acquire");
    sqlx::query("SELECT count(*) FROM reading")
        .fetch_one(&mut *conn)
        .await
        .expect("refresh schema");
    sqlx::query(&format!("EXPLAIN QUERY PLAN {query}"))
        .fetch_all(&mut *conn)
        .await
        .expect("explain")
        .iter()
        .map(|row| row.try_get::<String, _>("detail").unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Two processes write this file now.
///
/// `tendrix-rings` records readings; `tendrix-pollen` advances the
/// upload cursor after each batch reaches Canopy. WAL lets a reader and
/// a writer overlap but still serialises writers, and without a busy
/// timeout the loser gets `SQLITE_BUSY` straight away — which for the
/// cursor means the batch that just went out is marked unsent and
/// uploaded again.
#[tokio::test(flavor = "multi_thread")]
async fn two_writers_on_one_file_do_not_collide() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("rings.db");
    let recorder = Rings::open(&path).await.expect("open");
    let uploader = Rings::open(&path).await.expect("open again");

    // One writing readings, the other moving the cursor, at the same time.
    let writing = tokio::spawn(async move {
        for n in 0..200 {
            recorder
                .record_reading(reading(1, ReadingKind::Moisture, T0 + n, 31.5))
                .await
                .expect("a reading must not be lost to a busy database");
        }
    });
    let cursoring = tokio::spawn(async move {
        for n in 0..200 {
            uploader
                .set_reading_cursor(
                    STREAM,
                    ReadingCursor {
                        ts: T0 + n,
                        sensor: SensorId(1),
                        kind: ReadingKind::Moisture,
                    },
                )
                .await
                .expect("the cursor must not be lost to a busy database");
        }
    });

    writing.await.expect("the recorder");
    cursoring.await.expect("the uploader");
}
