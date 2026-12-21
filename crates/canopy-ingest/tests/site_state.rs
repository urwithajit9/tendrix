//! What a hub says about itself right now (spec 06 §6.7, `up/state`).

#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

mod harness;

use axum::http::StatusCode;
use harness::Ingest;
use prost::Message as _;
use tendrix_genome::v1 as pb;

async fn a_zone(api: &Ingest, hub_zone_id: i32) {
    tendrix_canopy_db::api::create_zone(&api.pool, api.site, hub_zone_id, "Tomatoes", "tomato", 1)
        .await
        .expect("a zone");
}

/// A hub repeats every zone's state each minute and `event` is kept for ever,
/// so state is updated in place: half a million rows a year for each zone
/// otherwise.
#[tokio::test]
async fn a_zone_state_replaces_the_last_one() {
    let api = Ingest::new().await;
    a_zone(&api, 2).await;
    for watered_today_s in [60, 180] {
        let payload = pb::ZoneState {
            zone: Some(pb::ZoneId { value: 2 }),
            watered_today_s,
            ..pb::ZoneState::default()
        }
        .encode_to_vec();
        assert_eq!(api.forward("state", &payload).await, StatusCode::NO_CONTENT);
    }

    let state: serde_json::Value =
        sqlx::query_scalar("select state from zone where site_id = $1 and hub_zone_id = 2")
            .bind(api.site)
            .fetch_one(&api.pool)
            .await
            .expect("the zone");
    assert_eq!(state["watered_today_s"], 180);

    let rows: i64 = sqlx::query_scalar("select count(*) from event where site_id = $1")
        .bind(api.site)
        .fetch_one(&api.pool)
        .await
        .expect("count");
    assert_eq!(rows, 0, "state was stored as history");
}

/// A hub's queue can hold an older posture behind a newer one. The lockout
/// must not be undone by a message from before it.
#[tokio::test]
async fn an_older_safety_state_does_not_replace_a_newer_one() {
    let api = Ingest::new().await;
    let now = u64::try_from(time::OffsetDateTime::now_utc().unix_timestamp()).expect("now");
    let safety = |at, lockout| {
        pb::CloudEvent {
            event: Some(pb::cloud_event::Event::Safety(pb::SafetyState {
                at,
                lockout,
                ..pb::SafetyState::default()
            })),
        }
        .encode_to_vec()
    };
    let leak = tendrix_genome::v1::Alarm::from(tendrix_seed::msg::Alarm::Leak {
        sensor: tendrix_seed::SensorId(4),
    });
    // Same second, later arrival: the later one is the truth.
    for payload in [
        safety(now, None),
        safety(now, Some(leak)),
        safety(now - 60, None),
    ] {
        assert_eq!(api.forward("event", &payload).await, StatusCode::NO_CONTENT);
    }

    let stored: serde_json::Value = sqlx::query_scalar("select safety from site where id = $1")
        .bind(api.site)
        .fetch_one(&api.pool)
        .await
        .expect("the site");
    assert_eq!(
        stored["locked_out"],
        serde_json::json!({ "kind": "leak", "sensor": 4 })
    );
}
