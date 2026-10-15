//! A real database and the real ingest router, in process.

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    dead_code
)]

use std::sync::atomic::{AtomicU32, Ordering};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use sqlx::postgres::PgPoolOptions;
use sqlx::{Executor, PgPool};
use tendrix_canopy_common::Metrics;
use tendrix_canopy_ingest::ingest::{self, IngestState};
use time::OffsetDateTime;
use tower::ServiceExt as _;
use uuid::Uuid;

const MISSING: &str = "\
CANOPY_TEST_DATABASE_URL is not set, and these tests need a real
PostgreSQL with TimescaleDB.

    eval \"$(./scripts/canopy-test-db.sh)\"
";

static NEXT: AtomicU32 = AtomicU32::new(0);

pub struct Ingest {
    pub router: Router,
    pub pool: PgPool,
    pub metrics: Metrics,
    pub site: Uuid,
    pub device: Uuid,
}

impl Ingest {
    pub async fn new() -> Self {
        let base =
            std::env::var("CANOPY_TEST_DATABASE_URL").unwrap_or_else(|_| panic!("{MISSING}"));
        let (prefix, _) = base.rsplit_once('/').expect("a database in the URL");
        let name = format!(
            "canopy_ing_t{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );

        let admin = PgPoolOptions::new()
            .max_connections(1)
            .connect(&base)
            .await
            .unwrap_or_else(|e| panic!("cannot reach {base}: {e}\n\n{MISSING}"));
        admin
            .execute(format!(r#"create database "{name}""#).as_str())
            .await
            .expect("create database");
        admin.close().await;

        let pool = PgPoolOptions::new()
            .max_connections(16)
            .connect(&format!("{prefix}/{name}"))
            .await
            .expect("connect");
        tendrix_canopy_db::migrate(&pool).await.expect("migrate");

        let site: Uuid = sqlx::query_scalar(
            "insert into site (name, lat, lon, tz, topology)
             values ('Bench', 0, 0, 'UTC', 'hub') returning id",
        )
        .fetch_one(&pool)
        .await
        .expect("a site");
        let device: Uuid = sqlx::query_scalar(
            "insert into device (site_id, kind, name) values ($1, 'hub', 'Bench hub') returning id",
        )
        .bind(site)
        .fetch_one(&pool)
        .await
        .expect("a device");

        let metrics = Metrics::new("canopy-ingest", "0.0.0-test");
        let state = IngestState::new(pool.clone(), &metrics);
        Self {
            router: ingest::router(state),
            pool,
            metrics,
            site,
            device,
        }
    }

    /// POST one message, as EMQX's rule engine would.
    pub async fn forward(&self, stream: &str, payload: &[u8]) -> StatusCode {
        self.forward_as(&self.device.to_string(), stream, payload)
            .await
    }

    pub async fn forward_as(&self, clientid: &str, stream: &str, payload: &[u8]) -> StatusCode {
        use base64::Engine as _;
        let body = serde_json::json!({
            "topic": format!("canopy/{}/up/{stream}", self.site),
            "clientid": clientid,
            "payload": base64::engine::general_purpose::STANDARD.encode(payload),
        });
        let request = Request::builder()
            .method("POST")
            .uri("/internal/ingest")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .expect("request");
        self.router
            .clone()
            .oneshot(request)
            .await
            .expect("the router answered")
            .status()
    }

    pub async fn readings(&self) -> i64 {
        sqlx::query_scalar("select count(*) from reading where site_id = $1")
            .bind(self.site)
            .fetch_one(&self.pool)
            .await
            .expect("count")
    }

    pub fn counter(&self, name: &str) -> u64 {
        self.metrics
            .render()
            .lines()
            .find_map(|l| l.strip_prefix(name)?.trim().parse().ok())
            .unwrap_or(0)
    }
}

/// A batch of `n` soil readings, each a minute apart ending now.
pub fn batch(n: u64, sensor: u32) -> Vec<u8> {
    batch_at(n, sensor, 0)
}

/// The same, shifted `minutes_back` further into the past.
///
/// Benchmarks need this: `(site, sensor, kind, time)` is unique and a
/// resend replaces rather than adds (FW-003), so a thousand identical
/// batches are one batch as far as the database is concerned. The first
/// version of the capacity test did exactly that and measured a deduplicate
/// rather than an insert.
pub fn batch_at(n: u64, sensor: u32, minutes_back: u64) -> Vec<u8> {
    use prost::Message as _;
    use tendrix_genome::v1 as pb;

    let end = OffsetDateTime::now_utc().unix_timestamp().unsigned_abs() - minutes_back * 60;
    let items = (0..n)
        .map(|i| pb::Telemetry {
            at: end - (n - i) * 60,
            device_id: "bench".to_owned(),
            battery_mv: 3_300,
            rssi_dbm: -60,
            reading: Some(pb::telemetry::Reading::Soil(pb::SoilReading {
                sensor: Some(pb::SensorId { value: sensor }),
                moisture_pct: 40.0 + (i % 20) as f32 / 10.0,
                soil_temp_c: Some(18.0),
                ec_ms_cm: None,
            })),
        })
        .collect();
    pb::TelemetryBatch { items }.encode_to_vec()
}
