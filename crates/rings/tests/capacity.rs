//! HUB-044: a 20-zone site's history after a year (P1-T11 Done-when).
//!
//! The budget is a disk budget, and the disk matters beyond charts: a full disk
//! stops Heartwood writing its safety state (HUB-012), and the next restart is
//! then a `StateLost` lockout. So this is really a test that the hub stays
//! healthy for a year unattended.
//!
//! It simulates the year the way the hub runs it — telemetry arriving, the
//! hourly job summarising, the retention job pruning — rather than inserting a
//! year of rows and measuring that. Inserting without pruning would measure a
//! configuration that never exists in production.

// Test-harness helpers: `allow-expect-in-tests` and friends only cover `#[test]`
// functions, not the helpers they call.
#![allow(clippy::expect_used, clippy::panic)]

use std::time::Instant;

use tendrix_rings::{ReadingKind, Resolution, Rings};
use tendrix_seed::time::{Ts, DAY, MINUTE};
use tendrix_seed::SensorId;

/// Spec 03 §3.8's Garden kit: 20 pots across the zones, one soil probe each.
const SENSORS: u16 = 20;
const INTERVAL: u64 = 10 * MINUTE;
const DAYS: u64 = 365;

/// Simulates `days` of telemetry the way the hub produces it, running the
/// hourly and retention jobs at each day boundary. Returns the database and how
/// many readings were written.
async fn simulate(dir: &std::path::Path, days: u64) -> (Rings, u64) {
    let db = Rings::open(&dir.join("rings.db")).await.expect("open");
    let mut written = 0_u64;

    for day in 0..days {
        // One day of telemetry, in a single transaction: the hub writes as
        // readings arrive, but batching here keeps the test minutes rather than
        // hours, and the resulting database is identical.
        let mut tx = db.pool().begin().await.expect("begin");
        let mut t = day * DAY;
        while t < (day + 1) * DAY {
            for s in 1..=SENSORS {
                // A plausible wander, so min/max/avg are not all the same value.
                let value = 30.0 + ((t / INTERVAL + u64::from(s)) % 20) as f64 - 10.0;
                sqlx::query(
                    "INSERT OR REPLACE INTO reading (sensor, kind, ts, value) VALUES (?, ?, ?, ?)",
                )
                .bind(i64::from(s))
                .bind(ReadingKind::Moisture.code())
                .bind(t as i64)
                .bind(value)
                .execute(&mut *tx)
                .await
                .expect("insert");
                written += 1;
            }
            t += INTERVAL;
        }
        tx.commit().await.expect("commit");

        // The jobs the hub runs on a timer.
        let now = Ts((day + 1) * DAY);
        db.aggregate_hourly(now).await.expect("aggregate");
        db.apply_retention(now).await.expect("retention");
    }
    (db, written)
}

/// Runs every push: enough days for retention to have something to prune, so
/// the mechanism is exercised continuously. The actual HUB-044 budget needs a
/// full year and is checked nightly.
#[tokio::test]
async fn retention_prunes_as_the_days_pass() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (db, written) = simulate(dir.path(), 12).await;

    let raw: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM reading")
        .fetch_one(db.pool())
        .await
        .expect("count");
    let a_week = (SENSORS as i64) * ((8 * DAY / INTERVAL) as i64);
    assert!(
        raw <= a_week,
        "retention did not prune: {raw} of {written} raw rows remain, \
         expected at most a week's {a_week}"
    );

    // And the pruned days survive as hourly summaries (HUB-041).
    let hourly = db
        .readings(
            SensorId(1),
            ReadingKind::Moisture,
            Ts(0),
            Ts(12 * DAY),
            Resolution::Hourly,
        )
        .await
        .expect("hourly");
    assert!(
        hourly.len() > 200,
        "history was lost with the raw rows: {} hourly points",
        hourly.len()
    );
}

/// HUB-044 in full. A year takes ~30 s in release and minutes in debug, so it
/// runs nightly rather than on every push — `#[ignore]` here means "not on
/// every push", never "not run". `retention_prunes_as_the_days_pass` covers the
/// behaviour continuously.
#[tokio::test]
#[ignore = "HUB-044 in full: a simulated year. Run with --ignored."]
async fn a_year_of_twenty_zones_fits_the_budget_and_stays_fast() {
    let dir = tempfile::tempdir().expect("tempdir");
    let started = Instant::now();
    let (db, written) = simulate(dir.path(), DAYS).await;
    let elapsed = started.elapsed();
    let bytes = db.size_bytes().await.expect("size");
    let mib = bytes as f64 / (1024.0 * 1024.0);
    println!("HUB-044: {written} readings over {DAYS} days -> {mib:.1} MiB in {elapsed:.1?}");

    assert!(
        bytes < 2 * 1024 * 1024 * 1024,
        "HUB-044: database is {mib:.1} MiB, over the 2 GB budget"
    );

    // Raw is kept 7 days, so a year of history is hourly rows (HUB-041).
    let hourly = db
        .readings(
            SensorId(1),
            ReadingKind::Moisture,
            Ts(0),
            Ts(DAYS * DAY),
            Resolution::Hourly,
        )
        .await
        .expect("hourly");
    assert!(
        hourly.len() > 8_000,
        "a year should leave thousands of hourly points, got {}",
        hourly.len()
    );

    // HUB-042: the query behind the app's 30-day chart.
    let month_start = Ts((DAYS - 30) * DAY);
    let q = Instant::now();
    let month = db
        .readings(
            SensorId(7),
            ReadingKind::Moisture,
            month_start,
            Ts(DAYS * DAY),
            Resolution::Hourly,
        )
        .await
        .expect("month query");
    let query_time = q.elapsed();
    assert!(!month.is_empty(), "the 30-day window came back empty");
    println!(
        "HUB-042: {} hourly points for 30 days in {query_time:.1?}",
        month.len()
    );
    assert!(
        query_time.as_millis() < 100,
        "HUB-042: hourly query took {query_time:.1?}, budget is 100 ms"
    );

    // And the raw window the app uses for "today".
    let q = Instant::now();
    let today = db
        .readings(
            SensorId(7),
            ReadingKind::Moisture,
            Ts(DAYS * DAY - DAY),
            Ts(DAYS * DAY),
            Resolution::Raw,
        )
        .await
        .expect("raw query");
    assert!(!today.is_empty(), "no raw readings left for the last day");
    assert!(
        q.elapsed().as_millis() < 100,
        "raw 24 h query took {:.1?}",
        q.elapsed()
    );

    // Retention must actually have run: a year of raw readings would be ~1 M
    // rows, and the point of HUB-041 is that they are not all still here.
    let raw_total: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM reading")
        .fetch_one(db.pool())
        .await
        .expect("count");
    let expected_week = (SENSORS as i64) * ((8 * DAY / INTERVAL) as i64);
    assert!(
        raw_total <= expected_week,
        "retention did not prune: {raw_total} raw rows, expected at most a week's {expected_week}"
    );
}
