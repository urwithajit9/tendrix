//! Which of a hub's messages reach the push queue, and for whom (P3-T10).

#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

mod harness;

use axum::http::StatusCode;
use harness::Ingest;
use prost::Message as _;
use tendrix_genome::v1 as pb;
use time::{Duration, OffsetDateTime};

/// An account at the bench site with one phone, named after it.
async fn someone(api: &Ingest, name: &str, role: &str, expires: Option<Duration>) {
    let account: uuid::Uuid = sqlx::query_scalar(
        "insert into account (email, password_hash) values ($1, 'x') returning id",
    )
    .bind(name)
    .fetch_one(&api.pool)
    .await
    .expect("an account");
    let now = OffsetDateTime::now_utc();
    tendrix_canopy_db::push::register(&api.pool, account, "fcm", name, now)
        .await
        .expect("a phone");
    sqlx::query(
        "insert into site_member (site_id, account_id, role, expires_at) values ($1, $2, $3, $4)",
    )
    .bind(api.site)
    .bind(account)
    .bind(role)
    .bind(expires.map(|e| now + e))
    .execute(&api.pool)
    .await
    .expect("a member");
}

async fn queued(api: &Ingest) -> Vec<(String, String, Option<i32>)> {
    sqlx::query_as("select token, kind, zone from push order by token, kind")
        .fetch_all(&api.pool)
        .await
        .expect("the queue")
}

async fn forward(api: &Ingest, event: pb::cloud_event::Event) {
    let payload = pb::CloudEvent { event: Some(event) }.encode_to_vec();
    assert_eq!(api.forward("event", &payload).await, StatusCode::NO_CONTENT);
}

fn notification(ago: Duration, kind: pb::notification::Kind) -> pb::cloud_event::Event {
    let at = (OffsetDateTime::now_utc() - ago).unix_timestamp();
    pb::cloud_event::Event::Notification(pb::Notification {
        at: at.unsigned_abs(),
        kind: Some(kind),
    })
}

fn dry() -> pb::notification::Kind {
    pb::notification::Kind::ZoneDry(pb::notification::ZoneDry {
        zone: Some(pb::ZoneId { value: 2 }),
        pct: 12.0,
    })
}

#[tokio::test]
async fn everybody_with_a_current_place_at_the_site_is_told() {
    let api = Ingest::new().await;
    someone(&api, "owner", "owner", None).await;
    someone(&api, "sitter", "guest", Some(Duration::days(1))).await;
    someone(&api, "last-year", "guest", Some(Duration::days(-1))).await;

    forward(&api, notification(Duration::ZERO, dry())).await;
    assert_eq!(
        queued(&api).await,
        [
            ("owner".to_owned(), "zone_dry".to_owned(), Some(2)),
            ("sitter".to_owned(), "zone_dry".to_owned(), Some(2)),
        ]
    );
}

/// Yesterday's dry basil waits for nobody; yesterday's leak still matters.
#[tokio::test]
async fn a_hub_back_from_an_outage_sends_only_its_alarms() {
    let api = Ingest::new().await;
    someone(&api, "owner", "owner", None).await;
    let leak = pb::Alarm::from(tendrix_seed::msg::Alarm::Leak {
        sensor: tendrix_seed::SensorId(4),
    });

    forward(&api, notification(Duration::days(1), dry())).await;
    forward(
        &api,
        notification(Duration::days(1), pb::notification::Kind::Safety(leak)),
    )
    .await;
    assert_eq!(
        queued(&api).await,
        [("owner".to_owned(), "safety_alarm".to_owned(), None)]
    );
}

/// Heartwood's action and Cambium's notification share a name.
#[tokio::test]
async fn a_cleared_lockout_is_announced_once() {
    let api = Ingest::new().await;
    someone(&api, "owner", "owner", None).await;
    let at = OffsetDateTime::now_utc().unix_timestamp().unsigned_abs();

    forward(
        &api,
        pb::cloud_event::Event::Action(pb::Action {
            at,
            kind: Some(pb::action::Kind::LockoutCleared(true)),
        }),
    )
    .await;
    forward(
        &api,
        notification(Duration::ZERO, pb::notification::Kind::LockoutCleared(true)),
    )
    .await;
    assert_eq!(queued(&api).await.len(), 1);
}

/// What was on its way to one person does not arrive for the next one to
/// sign in on that phone.
#[tokio::test]
async fn a_phone_that_changes_hands_leaves_its_queue_behind() {
    let api = Ingest::new().await;
    someone(&api, "owner", "owner", None).await;
    forward(&api, notification(Duration::ZERO, dry())).await;
    assert_eq!(queued(&api).await.len(), 1);

    let next: uuid::Uuid = sqlx::query_scalar(
        "insert into account (email, password_hash) values ('next', 'x') returning id",
    )
    .fetch_one(&api.pool)
    .await
    .expect("an account");
    let now = OffsetDateTime::now_utc();
    tendrix_canopy_db::push::register(&api.pool, next, "fcm", "owner", now)
        .await
        .expect("the same phone");
    assert_eq!(queued(&api).await, []);
}
