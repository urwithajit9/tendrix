//! A setting changed while the hub was away still arrives (DEC-031).
//!
//! Needs a real PostgreSQL, like the rest of Canopy's database tests.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::sync::{Arc, Mutex};

use base64::Engine as _;
use prost::Message as _;
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use sqlx::{Executor, PgPool};
use tendrix_canopy_common::sitekeys::SiteKeys;
use tendrix_canopy_db::api;
use tendrix_canopy_workers::downlink::{self, Broker, RESEND_AFTER};
use tendrix_genome::v1 as pb;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

/// A site, and a broker that writes down the id of every command it is given.
struct Fixture {
    _dir: tempfile::TempDir,
    keys: SiteKeys,
    pool: PgPool,
    site: Uuid,
    broker: Broker,
    published: Arc<Mutex<Vec<Uuid>>>,
    start: OffsetDateTime,
}

impl Fixture {
    async fn new() -> Self {
        let base = std::env::var("CANOPY_TEST_DATABASE_URL")
            .expect("CANOPY_TEST_DATABASE_URL: eval \"$(./scripts/canopy-test-db.sh)\"");
        let (prefix, _) = base.rsplit_once('/').expect("a database in the URL");
        let name = format!("canopy_set_{}", Uuid::new_v4().simple());
        let admin = PgPool::connect(&base).await.expect("the test database");
        admin
            .execute(format!(r#"create database "{name}""#).as_str())
            .await
            .expect("create database");
        admin.close().await;
        let pool = PgPoolOptions::new()
            .max_connections(4)
            .connect(&format!("{prefix}/{name}"))
            .await
            .expect("connect");
        tendrix_canopy_db::migrate(&pool).await.expect("migrate");
        let site = sqlx::query_scalar(
            "insert into site (name, lat, lon, tz, topology)
             values ('away', 0, 0, 'UTC', 'hub') returning id",
        )
        .fetch_one(&pool)
        .await
        .expect("site");

        let dir = tempfile::tempdir().expect("tempdir");
        let keys = SiteKeys::new(dir.path());
        keys.create(site).expect("a key");

        let published = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&published);
        let app = axum::Router::new().route(
            "/api/v5/publish",
            axum::routing::post(move |body: axum::Json<Value>| async move {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(
                        body.get("payload")
                            .and_then(Value::as_str)
                            .expect("a payload"),
                    )
                    .expect("base64");
                let signed = pb::SignedCommand::decode(bytes.as_slice()).expect("signed");
                seen.lock()
                    .expect("lock")
                    .push(signed.command_id.parse().expect("an id"));
                "{}"
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let host = listener.local_addr().expect("address").to_string();
        tokio::spawn(async move { axum::serve(listener, app).await });

        Self {
            _dir: dir,
            keys,
            pool,
            site,
            broker: Broker::new(host, "key", "secret"),
            published,
            start: OffsetDateTime::now_utc(),
        }
    }

    async fn command(&self, kind: &str, detail: Value) -> Uuid {
        api::create_system_command(
            &self.pool,
            self.site,
            &json!({ "kind": kind, "detail": detail }),
        )
        .await
        .expect("a command")
    }

    async fn answer(&self, id: Uuid, ok: bool, reason: Option<&str>) {
        api::record_outcome(&self.pool, self.site, id, ok, reason, self.start)
            .await
            .expect("an outcome");
    }

    /// What one pass publishes, that long after the start.
    async fn pass(&self, after: Duration) -> Vec<Uuid> {
        downlink::send_pending(&self.pool, &self.broker, &self.keys, self.start + after)
            .await
            .expect("a pass");
        std::mem::take(&mut *self.published.lock().expect("lock"))
    }
}

fn profile(low: f64) -> Value {
    json!({ "key": "basil", "name": "Basil", "moisture_low": low, "moisture_high": 45.0,
            "temp_min_c": 10.0, "temp_max_c": 35.0, "humidity_min": 30.0, "humidity_max": 80.0 })
}

const LATER: Duration = Duration::minutes(6);

#[tokio::test]
async fn a_setting_is_sent_until_the_hub_confirms_it() {
    let f = Fixture::new().await;
    let id = f.command("set_profile", profile(30.0)).await;

    assert_eq!(f.pass(Duration::ZERO).await, [id]);
    assert!(f.pass(Duration::minutes(1)).await.is_empty(), "too soon");
    assert_eq!(f.pass(LATER).await, [id], "silence was taken for an answer");
    f.answer(id, false, Some("no_answer")).await;
    assert_eq!(f.pass(LATER * 2).await, [id], "`no_answer` ended it");
    f.answer(id, true, None).await;
    assert!(f.pass(LATER * 3).await.is_empty(), "sent after `ok`");
}

/// Watering a week late, because the hub was off when somebody tapped "Water
/// now", is the one thing this must never do.
#[tokio::test]
async fn a_request_to_act_is_never_sent_twice() {
    let f = Fixture::new().await;
    for (kind, detail) in [
        ("water", json!({ "zone": 1, "duration_s": 60 })),
        ("approve", json!({ "zone": 1 })),
        ("resume", json!({})),
        ("safety_reset", json!({})),
    ] {
        let id = f.command(kind, detail).await;
        assert_eq!(f.pass(Duration::ZERO).await, [id], "{kind}");
        assert!(f.pass(LATER).await.is_empty(), "{kind} was sent again");
    }
}

#[tokio::test]
async fn only_the_newest_setting_is_sent_again() {
    let f = Fixture::new().await;
    let old = f.command("set_profile", profile(30.0)).await;
    let new = f.command("set_profile", profile(35.0)).await;
    let other = f
        .command("set_mode", json!({ "zone": 1, "mode": "watch" }))
        .await;
    let gone = f.command("set_away", json!({ "away": true })).await;
    let back = f.command("set_away", json!({ "away": false })).await;
    assert_eq!(f.pass(Duration::ZERO).await, [old, new, other, gone, back]);
    f.answer(new, true, None).await;
    f.answer(back, true, None).await;
    assert_eq!(f.pass(LATER).await, [other], "an old setting came back");
}

#[tokio::test]
async fn a_setting_the_hub_refused_is_not_sent_again() {
    let f = Fixture::new().await;
    let id = f.command("set_profile", profile(30.0)).await;
    f.pass(Duration::ZERO).await;
    f.answer(id, false, Some("invalid")).await;
    assert!(f.pass(LATER).await.is_empty());
}

/// A hub refuses a command id it still remembers, so the second copy has to
/// come after it has forgotten the first.
#[test]
fn a_hub_has_forgotten_the_first_copy_by_then() {
    use tendrix_command::MAX_WINDOW_S;
    assert!(RESEND_AFTER.whole_seconds().unsigned_abs() > 3 * MAX_WINDOW_S);
}
