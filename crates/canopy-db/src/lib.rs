//! Canopy's database: the schema, the migrations and the queries over them
//! (spec 07 §7.3, CLD-007, CLD-020, CLD-021).
//!
//! PostgreSQL with TimescaleDB, as one crate rather than three copies: all
//! three services read and write the same tables, and a schema that lives in
//! whichever service happened to need it first is a schema nobody owns.
//!
//! The migrations in `migrations/` are embedded in the binary, so a deployed
//! `canopy-api` carries the schema it expects and applies it on start
//! (CLD-007). There is no separate migration step for an owner to forget.

pub mod api;
pub mod auth;
pub mod push;
pub mod seed;

use std::time::Duration;

use sqlx::migrate::Migrator;
use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

/// Every migration in `migrations/`, compiled in.
pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error(transparent)]
    Query(#[from] sqlx::Error),
    #[error("the database schema could not be brought up to date: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("the database has no Canopy schema after {0:?}; is canopy-api running?")]
    NoSchema(Duration),
    #[error("that email address already has an account")]
    EmailTaken,
}

/// Connect, with a pool sized for one container.
///
/// # Errors
/// If the URL is unusable or the first connection fails.
pub async fn connect(url: &str, max_connections: u32) -> Result<PgPool, DbError> {
    Ok(PgPoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(10))
        .connect(url)
        .await?)
}

/// Can this service reach its database right now?
///
/// This is what `/healthz` asks (CLD-006). A service holding a pool that no
/// longer connects is not healthy, however well its own event loop is
/// running.
///
/// # Errors
/// If the query fails.
pub async fn ping(pool: &PgPool) -> Result<(), DbError> {
    sqlx::query("select 1").execute(pool).await?;
    Ok(())
}

/// Block until the schema is there.
///
/// `canopy-api` applies the migrations (CLD-007); `canopy-ingest` and
/// `canopy-workers` start at the same moment and would otherwise query
/// tables that do not exist yet. Crash-looping until the API wins the race
/// works, but it fills the logs with errors that look like a code fault, so
/// they wait instead and say what they are waiting for.
///
/// # Errors
/// If the schema has not appeared within `within`.
pub async fn wait_for_schema(pool: &PgPool, within: Duration) -> Result<(), DbError> {
    let deadline = std::time::Instant::now() + within;
    let mut reported = false;
    loop {
        let applied: Result<bool, sqlx::Error> =
            sqlx::query_scalar("select to_regclass('public.reading') is not null")
                .fetch_one(pool)
                .await;
        if applied.unwrap_or(false) {
            return Ok(());
        }
        if std::time::Instant::now() >= deadline {
            return Err(DbError::NoSchema(within));
        }
        if !reported {
            reported = true;
            tracing::info!("waiting for canopy-api to apply the schema");
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Bring the database up to date. Safe to call on every start, and that is
/// how it is used (CLD-007).
///
/// # Errors
/// If a migration fails, or the database is at a version this build does not
/// know — which means a newer Canopy has already run against it.
pub async fn migrate(pool: &PgPool) -> Result<(), DbError> {
    MIGRATOR.run(pool).await?;
    Ok(())
}

/// Store one measurement.
///
/// A device that did not hear an acknowledgement sends the same reading
/// again (FW-003), so the same `(site, sensor, kind, time)` replaces rather
/// than adds — counting a retry twice would move the hourly mean.
///
/// # Errors
/// If the write fails, or `kind` is not a kind this schema knows.
pub async fn insert_reading(
    pool: &PgPool,
    site: Uuid,
    sensor_id: i32,
    kind: i16,
    at: OffsetDateTime,
    value: f64,
) -> Result<(), DbError> {
    sqlx::query!(
        "insert into reading (time, site_id, sensor_id, kind, value)
         values ($1, $2, $3, $4, $5)
         on conflict (site_id, sensor_id, kind, time) do update set value = excluded.value",
        at,
        site,
        sensor_id,
        kind,
        value,
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Roll `reading` up into `reading_hourly` for a window.
///
/// The continuous aggregate policy does this on its own every half hour.
/// This is for the two callers that cannot wait for it: a test that has just
/// written readings, and the demo seed.
///
/// # Errors
/// If the refresh fails.
pub async fn refresh_hourly(
    pool: &PgPool,
    from: OffsetDateTime,
    to: OffsetDateTime,
) -> Result<(), DbError> {
    // `call` rather than `select`: refreshing a continuous aggregate is a
    // procedure and cannot run inside a transaction, which is also why this
    // takes a pool rather than an executor.
    sqlx::query("call refresh_continuous_aggregate('reading_hourly', $1, $2)")
        .bind(from)
        .bind(to)
        .execute(pool)
        .await?;
    Ok(())
}

/// Store many readings in one statement.
///
/// `unnest` over four arrays rather than a thousand round trips: a hub that
/// has been offline sends its backlog in one message, and the difference
/// between one statement and a thousand is the difference between meeting
/// CLD-032's throughput and not.
///
/// The same `on conflict` as [`insert_reading`], for the same reason
/// (FW-003 retries).
///
/// # Errors
/// If the write fails, or a kind is not one this schema knows.
pub async fn insert_readings(
    pool: &PgPool,
    site: Uuid,
    at: &[OffsetDateTime],
    sensor_id: &[i32],
    kind: &[i16],
    value: &[f64],
) -> Result<(), DbError> {
    sqlx::query(
        "insert into reading (time, site_id, sensor_id, kind, value)
         select * from unnest($1::timestamptz[], $2::uuid[], $3::int4[], $4::int2[], $5::float8[])
         on conflict (site_id, sensor_id, kind, time) do update set value = excluded.value",
    )
    .bind(at)
    .bind(vec![site; at.len()])
    .bind(sensor_id)
    .bind(kind)
    .bind(value)
    .execute(pool)
    .await?;
    Ok(())
}

/// Record something that happened at a site.
///
/// # Errors
/// If the write fails.
pub async fn insert_event(
    pool: &PgPool,
    site: Uuid,
    at: OffsetDateTime,
    kind: &str,
    body: &serde_json::Value,
) -> Result<(), DbError> {
    sqlx::query("insert into event (time, site_id, kind, body) values ($1, $2, $3, $4)")
        .bind(at)
        .bind(site)
        .bind(kind)
        .bind(body)
        .execute(pool)
        .await?;
    Ok(())
}

/// Note that a device was heard from, and what it said about itself.
///
/// # Errors
/// If the write fails.
pub async fn touch_device(
    pool: &PgPool,
    device: Uuid,
    at: OffsetDateTime,
    battery_mv: Option<i32>,
    rssi: Option<i16>,
) -> Result<(), DbError> {
    sqlx::query(
        "update device set last_seen = $2,
                           battery_mv = coalesce($3, battery_mv),
                           rssi = coalesce($4, rssi)
         where id = $1",
    )
    .bind(device)
    .bind(at)
    .bind(battery_mv)
    .bind(rssi)
    .execute(pool)
    .await?;
    Ok(())
}
