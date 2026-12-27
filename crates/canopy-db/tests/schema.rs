//! The Canopy schema (P3-T02, spec 07 §7.3, CLD-007, CLD-020, CLD-021).
//!
//! What is worth testing here is not "does `create table` work". It is the
//! handful of places where the schema makes a *promise*: that raw readings
//! are dropped after ninety days and aggregates are not, that an hour of
//! readings becomes one row with a mean in it, that deleting a site really
//! takes its history with it, and that a device retrying an unacknowledged
//! report does not skew an average. Each of those is a line in the spec and
//! a thing a migration can get subtly wrong.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

mod harness;

use harness::TestDb;
use sqlx::Row;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

/// A site to hang data on.
async fn a_site(db: &TestDb) -> Uuid {
    sqlx::query_scalar::<_, Uuid>(
        "insert into site (name, lat, lon, tz, topology)
         values ('Balcony', 35.6762, 139.6503, 'Asia/Tokyo', 'hub')
         returning id",
    )
    .fetch_one(&db.pool)
    .await
    .expect("insert site")
}

// --- CLD-007: the migrations themselves -----------------------------------

#[tokio::test]
async fn the_migrations_apply_to_an_empty_database() {
    let db = TestDb::new().await;
    let tables: Vec<String> = sqlx::query_scalar(
        "select table_name from information_schema.tables
         where table_schema = 'public' order by table_name",
    )
    .fetch_all(&db.pool)
    .await
    .expect("list tables");

    for want in [
        "account",
        "command",
        "device",
        "event",
        "plant_profile",
        "push",
        "push_token",
        "reading",
        "reading_kind",
        "site",
        "site_member",
        "zone",
    ] {
        assert!(
            tables.iter().any(|t| t == want),
            "no `{want}` table; got {tables:?}"
        );
    }
}

/// `canopy-api` migrates on every start (CLD-007), so the second start of a
/// deployed Canopy runs this path. It must be a no-op, not an error.
#[tokio::test]
async fn migrating_twice_changes_nothing() {
    let db = TestDb::new().await;
    tendrix_canopy_db::migrate(&db.pool)
        .await
        .expect("a second migrate on an up-to-date database");
}

// --- hypertables ----------------------------------------------------------

#[tokio::test]
async fn readings_and_events_are_hypertables() {
    let db = TestDb::new().await;
    let names: Vec<String> =
        sqlx::query_scalar("select hypertable_name from timescaledb_information.hypertables")
            .fetch_all(&db.pool)
            .await
            .expect("list hypertables");

    for want in ["reading", "event"] {
        assert!(
            names.iter().any(|n| n == want),
            "`{want}` is an ordinary table; a year of history in one heap is \
             what the hypertable exists to avoid — got {names:?}"
        );
    }
}

/// Spec 07 §7.3 says one-day chunks for readings. The number matters: it is
/// what the 90-day retention policy drops in one piece.
#[tokio::test]
async fn readings_are_chunked_by_the_day() {
    let db = TestDb::new().await;
    let interval: i64 = sqlx::query_scalar(
        "select d.interval_length
         from _timescaledb_catalog.dimension d
         join _timescaledb_catalog.hypertable h on h.id = d.hypertable_id
         where h.table_name = 'reading'",
    )
    .fetch_one(&db.pool)
    .await
    .expect("read the chunk interval");

    assert_eq!(
        interval,
        24 * 60 * 60 * 1_000_000,
        "the chunk interval is not one day (microseconds)"
    );
}

// --- the continuous aggregate --------------------------------------------

#[tokio::test]
async fn the_hourly_aggregate_is_a_continuous_aggregate_over_readings() {
    let db = TestDb::new().await;
    let row = sqlx::query(
        "select hypertable_name, materialized_only
         from timescaledb_information.continuous_aggregates
         where view_name = 'reading_hourly'",
    )
    .fetch_optional(&db.pool)
    .await
    .expect("query")
    .expect("`reading_hourly` is not a continuous aggregate");

    assert_eq!(row.get::<String, _>("hypertable_name"), "reading");
    assert!(
        !row.get::<bool, _>("materialized_only"),
        "the aggregate is materialized-only, so the last hour of readings — \
         the hour anybody is actually looking at — would be missing from it"
    );
}

/// The property the aggregate exists for: an hour of readings reads back as
/// one row with the mean, the bounds and the count.
#[tokio::test]
async fn an_hour_of_readings_becomes_one_row_with_a_mean() {
    let db = TestDb::new().await;
    let site = a_site(&db).await;

    // Two hours of soil moisture, on the hour and the half hour. Anchored in
    // the past so the refresh window can reach it.
    let base = OffsetDateTime::now_utc() - Duration::days(2);
    let hour_start = base.replace_minute(0).unwrap().replace_second(0).unwrap();
    for (offset_min, value) in [(0, 30.0), (30, 50.0), (60, 11.0), (90, 21.0)] {
        sqlx::query(
            "insert into reading (time, site_id, sensor_id, kind, value) values ($1,$2,$3,$4,$5)",
        )
        .bind(hour_start + Duration::minutes(offset_min))
        .bind(site)
        .bind(7_i32)
        .bind(1_i16) // moisture
        .bind(value)
        .execute(&db.pool)
        .await
        .expect("insert reading");
    }

    tendrix_canopy_db::refresh_hourly(
        &db.pool,
        hour_start - Duration::hours(1),
        base + Duration::hours(4),
    )
    .await
    .expect("refresh the aggregate");

    let rows = sqlx::query(
        "select bucket, avg_value, min_value, max_value, n
         from reading_hourly where site_id = $1 and sensor_id = 7 and kind = 1
         order by bucket",
    )
    .bind(site)
    .fetch_all(&db.pool)
    .await
    .expect("read the aggregate");

    assert_eq!(
        rows.len(),
        2,
        "two hours of readings made {} rows",
        rows.len()
    );
    let first = &rows[0];
    assert!((first.get::<f64, _>("avg_value") - 40.0).abs() < 1e-9);
    assert!((first.get::<f64, _>("min_value") - 30.0).abs() < 1e-9);
    assert!((first.get::<f64, _>("max_value") - 50.0).abs() < 1e-9);
    assert_eq!(first.get::<i64, _>("n"), 2);
}

/// A device that did not hear an acknowledgement sends the same reading again
/// (FW-003). Rings handles that with an upsert; Canopy has to as well, or the
/// retry is counted twice and the hourly mean moves.
#[tokio::test]
async fn the_same_reading_sent_twice_is_stored_once() {
    let db = TestDb::new().await;
    let site = a_site(&db).await;
    let at = OffsetDateTime::now_utc() - Duration::hours(3);

    for value in [42.0_f64, 42.0, 99.0] {
        tendrix_canopy_db::insert_reading(&db.pool, site, 7, 1, at, value)
            .await
            .expect("insert");
    }

    let rows: i64 =
        sqlx::query_scalar("select count(*) from reading where site_id = $1 and sensor_id = 7")
            .bind(site)
            .fetch_one(&db.pool)
            .await
            .expect("count");
    assert_eq!(rows, 1, "a resend added a row instead of replacing one");

    let value: f64 = sqlx::query_scalar("select value from reading where site_id = $1")
        .bind(site)
        .fetch_one(&db.pool)
        .await
        .expect("value");
    assert!(
        (value - 99.0).abs() < 1e-9,
        "the resend did not replace the value"
    );
}

// --- CLD-020: retention ---------------------------------------------------

#[tokio::test]
async fn raw_readings_are_dropped_after_ninety_days() {
    let db = TestDb::new().await;
    let config: Option<serde_json::Value> = sqlx::query_scalar(
        "select config from timescaledb_information.jobs
         where proc_name = 'policy_retention' and hypertable_name = 'reading'",
    )
    .fetch_optional(&db.pool)
    .await
    .expect("query")
    .expect("no retention policy on `reading` — CLD-020 says ninety days");

    let config = config.expect("the retention job has a config");
    assert_eq!(
        config.get("drop_after").and_then(|v| v.as_str()),
        Some("90 days"),
        "the retention policy is {config}"
    );
}

/// The other half of CLD-020, and the half that is quiet when it is wrong:
/// hourly aggregates and events are kept while the site exists. A retention
/// policy copied onto either of them deletes a person's watering history
/// three months after it happened, and nothing reports it.
#[tokio::test]
async fn aggregates_and_events_are_never_dropped() {
    let db = TestDb::new().await;
    let kept: Vec<Option<String>> = sqlx::query_scalar(
        "select hypertable_name from timescaledb_information.jobs
         where proc_name = 'policy_retention'",
    )
    .fetch_all(&db.pool)
    .await
    .expect("list retention jobs");

    let kept: Vec<String> = kept.into_iter().flatten().collect();
    assert_eq!(
        kept,
        vec!["reading".to_owned()],
        "something other than raw readings has a retention policy"
    );
}

// --- CLD-021: deleting a site --------------------------------------------

/// "Deleting a site deletes all its data within 24 h." Doing it in the
/// foreign keys rather than in a worker means it cannot be half-done, and a
/// table added later without `on delete cascade` is what this catches.
#[tokio::test]
async fn deleting_a_site_takes_everything_with_it() {
    let db = TestDb::new().await;
    let site = a_site(&db).await;

    let account: Uuid = sqlx::query_scalar(
        "insert into account (email, password_hash) values ('a@example.com', 'x') returning id",
    )
    .fetch_one(&db.pool)
    .await
    .expect("account");

    sqlx::query("insert into site_member (site_id, account_id, role) values ($1,$2,'owner')")
        .bind(site)
        .bind(account)
        .execute(&db.pool)
        .await
        .expect("member");
    let zone: Uuid = sqlx::query_scalar(
        "insert into zone (site_id, hub_zone_id, name, profile_key, valve_output, mode,
                           pulse_s, soak_s, max_daily_s)
         values ($1, 1, 'Tomatoes', 'tomato', 1, 'auto', 60, 600, 1800) returning id",
    )
    .bind(site)
    .fetch_one(&db.pool)
    .await
    .expect("zone");
    sqlx::query("insert into device (site_id, kind, name) values ($1,'root','Pot 1')")
        .bind(site)
        .execute(&db.pool)
        .await
        .expect("device");
    sqlx::query("insert into event (time, site_id, kind, zone_id) values (now(),$1,'watered',$2)")
        .bind(site)
        .bind(zone)
        .execute(&db.pool)
        .await
        .expect("event");
    sqlx::query("insert into command (site_id, body) values ($1, '{}'::jsonb)")
        .bind(site)
        .execute(&db.pool)
        .await
        .expect("command");
    tendrix_canopy_db::insert_reading(&db.pool, site, 7, 1, OffsetDateTime::now_utc(), 1.0)
        .await
        .expect("reading");

    sqlx::query("delete from site where id = $1")
        .bind(site)
        .execute(&db.pool)
        .await
        .expect("delete the site");

    for table in [
        "site_member",
        "zone",
        "device",
        "event",
        "command",
        "reading",
    ] {
        let left: i64 =
            sqlx::query_scalar(&format!("select count(*) from {table} where site_id = $1"))
                .bind(site)
                .fetch_one(&db.pool)
                .await
                .unwrap_or_else(|e| panic!("count {table}: {e}"));
        assert_eq!(left, 0, "`{table}` still holds rows for a deleted site");
    }

    // The account is a person, not site data: it outlives the site.
    let accounts: i64 = sqlx::query_scalar("select count(*) from account")
        .fetch_one(&db.pool)
        .await
        .expect("count accounts");
    assert_eq!(accounts, 1, "deleting a site deleted the owner's account");
}

// --- the enumerations -----------------------------------------------------

/// The hub and the cloud store the same measurements and must agree about
/// what the numbers mean. They are different databases in different
/// repositories' reach, so the only thing stopping them drifting is a test
/// that reads both.
#[tokio::test]
async fn the_reading_kinds_are_the_ones_the_hub_uses() {
    use tendrix_rings::ReadingKind;

    let db = TestDb::new().await;
    let rows: Vec<(i16, String)> =
        sqlx::query_as("select code, name from reading_kind order by code")
            .fetch_all(&db.pool)
            .await
            .expect("read reading_kind");

    let expected = [
        (ReadingKind::Moisture, "moisture"),
        (ReadingKind::SoilTemp, "soil_temp"),
        (ReadingKind::AirTemp, "air_temp"),
        (ReadingKind::Humidity, "humidity"),
        (ReadingKind::Lux, "lux"),
        (ReadingKind::Co2, "co2"),
        (ReadingKind::Flow, "flow"),
        (ReadingKind::TankLevel, "tank_level"),
        (ReadingKind::Battery, "battery"),
        (ReadingKind::Rssi, "rssi"),
        (ReadingKind::Leak, "leak"),
    ];

    assert_eq!(
        rows.len(),
        expected.len(),
        "the hub knows {} reading kinds and Canopy stores {}",
        expected.len(),
        rows.len()
    );
    for (row, (kind, name)) in rows.iter().zip(expected) {
        assert_eq!(
            i64::from(row.0),
            kind.code(),
            "`{name}` is code {} in Canopy and {} on the hub",
            row.0,
            kind.code()
        );
        assert_eq!(row.1, name);
    }
}

/// A reading whose kind nothing understands is a reading nobody can draw.
#[tokio::test]
async fn a_reading_of_an_unknown_kind_is_refused() {
    let db = TestDb::new().await;
    let site = a_site(&db).await;
    let result =
        tendrix_canopy_db::insert_reading(&db.pool, site, 7, 99, OffsetDateTime::now_utc(), 1.0)
            .await;
    assert!(result.is_err(), "kind 99 was accepted");
}

#[tokio::test]
async fn the_text_enumerations_reject_a_value_outside_the_spec() {
    let db = TestDb::new().await;
    let site = a_site(&db).await;

    let bad_device =
        sqlx::query("insert into device (site_id, kind, name) values ($1,'kettle','x')")
            .bind(site)
            .execute(&db.pool)
            .await;
    assert!(
        bad_device.is_err(),
        "`kettle` was accepted as a device kind"
    );

    let bad_mode = sqlx::query(
        "insert into zone (site_id, hub_zone_id, name, profile_key, valve_output, mode,
                           pulse_s, soak_s, max_daily_s)
         values ($1, 2, 'z', 'p', 1, 'whenever', 60, 600, 1800)",
    )
    .bind(site)
    .execute(&db.pool)
    .await;
    assert!(bad_mode.is_err(), "`whenever` was accepted as a zone mode");

    let bad_topology = sqlx::query(
        "insert into site (name, lat, lon, tz, topology) values ('x',0,0,'UTC','mesh')",
    )
    .execute(&db.pool)
    .await;
    assert!(bad_topology.is_err(), "`mesh` was accepted as a topology");
}

/// Built-in Almanac profiles have no site; a site's own profile may reuse a
/// built-in key to override it. Both need to be possible, and a single
/// unique key on `key` alone would forbid the second.
#[tokio::test]
async fn a_site_may_override_a_builtin_profile_key() {
    let db = TestDb::new().await;
    let site = a_site(&db).await;

    sqlx::query(
        "insert into plant_profile (key, site_id, name, moisture_low, moisture_high)
         values ('basil', null, 'Basil', 35, 60)",
    )
    .execute(&db.pool)
    .await
    .expect("the built-in");

    sqlx::query(
        "insert into plant_profile (key, site_id, name, moisture_low, moisture_high)
         values ('basil', $1, 'Basil (my balcony)', 40, 65)",
    )
    .bind(site)
    .execute(&db.pool)
    .await
    .expect("a site may override a built-in key");

    let duplicate_builtin = sqlx::query(
        "insert into plant_profile (key, site_id, name, moisture_low, moisture_high)
         values ('basil', null, 'Basil again', 1, 2)",
    )
    .execute(&db.pool)
    .await;
    assert!(
        duplicate_builtin.is_err(),
        "two built-in profiles share the key `basil`"
    );
}
