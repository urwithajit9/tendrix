//! `/v1/sites/...` (P3-T06, spec 07 §7.4, CLD-030…033).
//!
//! Spec 07 §7.4 is a table of endpoints with a role beside each one, and
//! most of this file is that table turned into assertions. The roles are
//! the part worth testing hardest: a guest is somebody's neighbour with a
//! key to the watering, and the difference between guest and owner is the
//! difference between watering a zone and deleting it.
//!
//! The shapes come from `tendrix-wire`, which the hub serves too (DEC-025),
//! so a field renamed here breaks `tendrix-hub-api`'s contract tests as
//! well. That is the point of the crate.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

mod harness;

use axum::http::StatusCode;
use harness::Api;
use serde_json::json;
use time::OffsetDateTime;
use uuid::Uuid;

const PW: &str = "a long enough password";

/// A site with an owner, a member and a guest, plus two zones.
struct Garden {
    site: Uuid,
    owner: serde_json::Value,
    member: serde_json::Value,
    guest: serde_json::Value,
    stranger: serde_json::Value,
}

async fn garden(api: &Api) -> Garden {
    let site = api.a_site("owner@example.com").await;
    let member = api.account("member@example.com", PW).await;
    api.add_member(site, "member@example.com", "member").await;
    let guest = api.account("guest@example.com", PW).await;
    api.add_member(site, "guest@example.com", "guest").await;
    let stranger = api.account("stranger@example.com", PW).await;

    Garden {
        site,
        owner: api.login("owner@example.com", PW).await,
        member,
        guest,
        stranger,
    }
}

// --- sites ----------------------------------------------------------------

#[tokio::test]
async fn an_account_sees_only_the_sites_it_belongs_to() {
    let api = Api::new().await;
    let g = garden(&api).await;

    let (status, body, _) = api.get_as("/v1/sites", &g.owner).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let sites = body.as_array().expect("a list");
    assert_eq!(sites.len(), 1);
    assert_eq!(sites[0]["id"], json!(g.site.to_string()));

    let (status, body, _) = api.get_as("/v1/sites", &g.stranger).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body.as_array().map(Vec::len),
        Some(0),
        "a stranger was shown somebody else's garden"
    );
}

#[tokio::test]
async fn creating_a_site_makes_the_caller_its_owner() {
    let api = Api::new().await;
    let me = api.account("new@example.com", PW).await;

    let (status, body, _) = api
        .post_as(
            "/v1/sites",
            json!({ "name": "Balcony", "lat": 35.6762, "lon": 139.6503, "tz": "Asia/Tokyo",
                    "topology": "hub" }),
            &me,
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let site = body["id"].as_str().expect("an id");

    let (_, listed, _) = api.get_as("/v1/sites", &me).await;
    assert_eq!(listed.as_array().map(Vec::len), Some(1));

    // Owner, which is what lets them issue a claim token (P3-T04).
    let (status, _, _) = api
        .post_as(&format!("/v1/sites/{site}/claim-tokens"), json!({}), &me)
        .await;
    assert_eq!(status, StatusCode::CREATED);
}

/// A site identifier appears in links people share, so "no such site" and
/// "not yours" have to be the same answer (the reasoning of CLD-015).
#[tokio::test]
async fn a_site_somebody_else_owns_is_not_found_rather_than_forbidden() {
    let api = Api::new().await;
    let g = garden(&api).await;

    let (status, _, _) = api
        .get_as(&format!("/v1/sites/{}", g.site), &g.stranger)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _, _) = api
        .get_as(&format!("/v1/sites/{}", Uuid::new_v4()), &g.owner)
        .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "an invented site answered differently"
    );
}

#[tokio::test]
async fn a_site_comes_with_its_zones_devices_and_safety_state() {
    let api = Api::new().await;
    let g = garden(&api).await;
    api.a_zone(g.site, 1, "Tomatoes").await;
    api.enrol(g.site, "hub", "Grove Hub").await;

    let (status, body, _) = api.get_as(&format!("/v1/sites/{}", g.site), &g.owner).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    assert_eq!(body["name"], json!("Balcony"));
    assert_eq!(body["zones"].as_array().map(Vec::len), Some(1));
    assert_eq!(body["zones"][0]["name"], json!("Tomatoes"));
    assert_eq!(body["devices"].as_array().map(Vec::len), Some(1));
    assert!(body["safety"].is_object(), "no safety state: {body}");
}

/// APP-007's chart needs to know whose readings to draw. Until the zone
/// wizard (APP-005) assigns sensors, the hub feeds a zone from the sensor of
/// the same number, and Canopy must say exactly that, not an empty list.
#[tokio::test]
async fn a_zone_names_the_sensor_its_hub_reads_it_from() {
    let api = Api::new().await;
    let g = garden(&api).await;
    api.a_zone(g.site, 2, "Basil").await;
    // As a zone made before Canopy recorded sensors has it.
    sqlx::query("update zone set sensor_ids = '{}' where site_id = $1")
        .bind(g.site)
        .execute(&api.pool)
        .await
        .expect("clear sensors");
    let (status, body, _) = api
        .post_as(
            &format!("/v1/sites/{}/zones", g.site),
            json!({ "id": 3, "name": "Aloe", "profile_key": "basil", "valve": 3 }),
            &g.owner,
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let (status, body, _) = api.get_as(&format!("/v1/sites/{}", g.site), &g.owner).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["zones"][0]["sensor_ids"], json!([2]), "{body}");
    assert_eq!(body["zones"][1]["sensor_ids"], json!([3]), "{body}");
}

/// A zone whose sensors are recorded (the demo site's are 11–13) reports
/// those, so the chart and the hub's readings agree.
#[tokio::test]
async fn a_zone_with_recorded_sensors_reports_them() {
    let api = Api::new().await;
    let g = garden(&api).await;
    api.a_zone(g.site, 1, "Tomatoes").await;
    sqlx::query("update zone set sensor_ids = '{11}' where site_id = $1")
        .bind(g.site)
        .execute(&api.pool)
        .await
        .expect("set sensors");

    let (status, body, _) = api
        .get_as(&format!("/v1/sites/{}/zones", g.site), &g.owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body[0]["sensor_ids"], json!([11]), "{body}");
}

/// What the hub last said, as the app's home screen needs it (APP-006).
#[tokio::test]
async fn a_site_shows_what_its_hub_last_said() {
    let api = Api::new().await;
    let g = garden(&api).await;
    api.a_zone(g.site, 1, "Tomatoes").await;
    let path = format!("/v1/sites/{}", g.site);

    // Never heard from: unknown, not safe.
    let (_, body, _) = api.get_as(&path, &g.owner).await;
    assert_eq!(body["safety"]["at"], json!(null), "{body}");
    assert_eq!(body["zones"][0]["state"]["moisture_stale"], json!(true));

    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let state = |at: i64, moisture_at: i64| {
        json!({ "at": at, "moisture_pct": 41.5, "moisture_at": moisture_at,
                "moisture_stale": true, "watering_now": true, "in_cycle": true,
                "approved": false, "watered_today_s": 180, "last_watering_end": null })
    };
    let recent = state(now, now);
    let day_old = state(now - 86_400, now - 86_400);
    let set = |s| tendrix_canopy_db::api::set_zone_state(&api.pool, g.site, 1, s);
    set(&recent).await.expect("state");
    tendrix_canopy_db::api::set_site_safety(
        &api.pool,
        g.site,
        &json!({ "locked_out": { "kind": "leak", "sensor": 4 }, "supply_on": false,
                 "open_valves": [], "wet_sensors": [4], "faulted_valves": [], "at": now }),
    )
    .await
    .expect("safety");

    let (_, body, _) = api.get_as(&path, &g.owner).await;
    assert_eq!(
        body["safety"]["locked_out"],
        json!({ "kind": "leak", "sensor": 4 })
    );
    let zone = &body["zones"][0]["state"];
    assert_eq!(zone["moisture_pct"], json!(41.5));
    assert_eq!(zone["moisture_stale"], json!(false));
    assert_eq!(zone["watering_now"], json!(true));

    let (_, body, _) = api.get_as(&format!("{path}/zones"), &g.owner).await;
    assert_eq!(body[0]["state"]["moisture_pct"], json!(41.5), "{body}");

    // The hub has been silent for a day. It cannot send "I am stale".
    set(&day_old).await.expect("state");
    let (_, body, _) = api.get_as(&path, &g.owner).await;
    let zone = &body["zones"][0]["state"];
    assert_eq!(zone["moisture_stale"], json!(true));
    assert_eq!(
        zone["watering_now"],
        json!(false),
        "nobody knows that it is"
    );
    assert_eq!(
        zone["moisture_pct"],
        json!(41.5),
        "still the last known value"
    );
}

// --- zones ----------------------------------------------------------------

#[tokio::test]
async fn only_the_owner_may_change_a_zone() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let zone = api.a_zone(g.site, 1, "Tomatoes").await;
    let path = format!("/v1/sites/{}/zones/{zone}", g.site);

    for (who, role) in [(&g.member, "member"), (&g.guest, "guest")] {
        let session = api.login_value(who).await;
        let (status, _, _) = api
            .patch_as(&path, json!({ "name": "Renamed" }), &session)
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "a {role} renamed a zone");

        let (status, _, _) = api.delete_as(&path, &session).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "a {role} deleted a zone");
    }

    let (status, body, _) = api
        .patch_as(&path, json!({ "name": "Renamed" }), &g.owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["name"], json!("Renamed"));
}

/// The command bodies recorded for a site, oldest first.
async fn commands_sent(api: &Api, site: Uuid) -> Vec<serde_json::Value> {
    sqlx::query_scalar("select body from command where site_id = $1 order by created_at")
        .bind(site)
        .fetch_all(&api.pool)
        .await
        .expect("commands")
}

// APP-041 / HUB-023: Canopy's zone config is the one the hub decides with,
// so a change is sent down as a `set_zone_config` command. Heartwood's
// limits in heartwood.toml still bound whatever it says.
#[tokio::test]
async fn a_zone_change_is_sent_to_the_hub() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let zone = api.a_zone(g.site, 1, "Tomatoes").await;
    let path = format!("/v1/sites/{}/zones/{zone}", g.site);

    let (status, body, _) = api
        .patch_as(&path, json!({ "pulse_s": 120, "mode": "ask" }), &g.owner)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let sent = commands_sent(&api, g.site).await;
    let [cmd] = sent.as_slice() else {
        panic!("expected one command, got {sent:?}")
    };
    assert_eq!(cmd["kind"], json!("set_zone_config"));
    let d = &cmd["detail"];
    assert_eq!(
        (d["id"].clone(), d["name"].clone()),
        (json!(zone), json!("Tomatoes"))
    );
    assert_eq!(
        (d["pulse_s"].clone(), d["mode"].clone()),
        (json!(120), json!("ask"))
    );
}

#[tokio::test]
async fn a_new_zone_is_sent_to_the_hub() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let (status, body, _) = api
        .post_as(
            &format!("/v1/sites/{}/zones", g.site),
            json!({ "id": 3, "name": "Aloe", "profile_key": "basil", "valve": 2 }),
            &g.owner,
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let sent = commands_sent(&api, g.site).await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["detail"]["id"], json!(3));
}

/// Refused where the owner sees it, rather than by Cambium three hops away
/// with nobody told — or by a database constraint as a 500.
#[tokio::test]
async fn an_out_of_range_zone_change_is_refused_and_nothing_is_sent() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let zone = api.a_zone(g.site, 1, "Tomatoes").await;
    let path = format!("/v1/sites/{}/zones/{zone}", g.site);

    for bad in [
        json!({ "pulse_s": 0 }),
        json!({ "max_daily_s": 0 }),
        json!({ "soak_s": -1 }),
    ] {
        let (status, body, _) = api.patch_as(&path, bad.clone(), &g.owner).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad} → {body}");
    }
    assert!(commands_sent(&api, g.site).await.is_empty());
}

/// The hub has no "delete zone" command. Leaving it watering a zone the
/// owner has deleted is the unsafe direction, so it is put in Watch mode:
/// it notifies and never opens a valve by itself.
#[tokio::test]
async fn deleting_a_zone_stops_the_hub_watering_it() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let zone = api.a_zone(g.site, 1, "Tomatoes").await;

    let (status, body, _) = api
        .delete_as(&format!("/v1/sites/{}/zones/{zone}", g.site), &g.owner)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let sent = commands_sent(&api, g.site).await;
    let [cmd] = sent.as_slice() else {
        panic!("expected one command, got {sent:?}")
    };
    assert_eq!(cmd["kind"], json!("set_zone_config"));
    assert_eq!(
        (cmd["detail"]["id"].clone(), cmd["detail"]["mode"].clone()),
        (json!(zone), json!("watch"))
    );
}

#[tokio::test]
async fn a_guest_may_read_the_zones() {
    let api = Api::new().await;
    let g = garden(&api).await;
    api.a_zone(g.site, 1, "Tomatoes").await;
    let guest = api.login_value(&g.guest).await;

    let (status, body, _) = api
        .get_as(&format!("/v1/sites/{}/zones", g.site), &guest)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body.as_array().map(Vec::len), Some(1));
}

#[tokio::test]
async fn deleting_a_zone_removes_it() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let zone = api.a_zone(g.site, 1, "Tomatoes").await;

    let (status, _, _) = api
        .delete_as(&format!("/v1/sites/{}/zones/{zone}", g.site), &g.owner)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (_, body, _) = api
        .get_as(&format!("/v1/sites/{}/zones", g.site), &g.owner)
        .await;
    assert_eq!(body.as_array().map(Vec::len), Some(0));
}

/// A zone belongs to a site. Naming one from another garden in the path
/// must not reach it, however the caller found the identifier.
#[tokio::test]
async fn a_zone_at_another_site_is_not_reachable_through_this_one() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let theirs = api.a_site("neighbour@example.com").await;
    let their_zone = api.a_zone(theirs, 1, "Theirs").await;

    let (status, _, _) = api
        .patch_as(
            &format!("/v1/sites/{}/zones/{their_zone}", g.site),
            json!({ "name": "Mine now" }),
            &g.owner,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// --- commands (CLD-031) ---------------------------------------------------

/// Commands are accepted, not executed: the hub does that, and it may be
/// offline. 202 with an identifier is the only honest answer.
#[tokio::test]
async fn watering_is_accepted_with_a_command_to_follow() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let zone = api.a_zone(g.site, 1, "Tomatoes").await;
    let guest = api.login_value(&g.guest).await;

    let (status, body, _) = api
        .post_as(
            &format!("/v1/sites/{}/zones/{zone}/water", g.site),
            json!({ "duration_s": 120 }),
            &guest,
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let id = body["command_id"].as_str().expect("a command id");

    let (status, result, _) = api.get_as(&format!("/v1/commands/{id}"), &guest).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        result["status"],
        json!("pending"),
        "a command nothing has sent yet is not finished"
    );
}

#[tokio::test]
async fn every_command_endpoint_answers_202_and_records_a_row() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let zone = api.a_zone(g.site, 1, "Tomatoes").await;
    let site = g.site;
    let member = api.login_value(&g.member).await;

    let calls: Vec<(&str, String, serde_json::Value)> = vec![
        (
            "POST",
            format!("/v1/sites/{site}/zones/{zone}/water"),
            json!({"duration_s": 60}),
        ),
        (
            "POST",
            format!("/v1/sites/{site}/zones/{zone}/approve"),
            json!({}),
        ),
        (
            "PUT",
            format!("/v1/sites/{site}/zones/{zone}/mode"),
            json!({"mode": "auto"}),
        ),
        ("POST", format!("/v1/sites/{site}/hold"), json!({})),
        ("DELETE", format!("/v1/sites/{site}/hold"), json!({})),
        (
            "POST",
            format!("/v1/sites/{site}/safety/reset"),
            json!({"checklist_confirmed": true}),
        ),
    ];

    for (method, path, body) in calls {
        let (status, answer, _) = api.call_as(method, &path, body, &member).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{method} {path} → {answer}");
        assert!(
            answer["command_id"].as_str().is_some(),
            "{method} {path} returned no command id: {answer}"
        );
    }

    let commands: i64 = sqlx::query_scalar("select count(*) from command where site_id = $1")
        .bind(site)
        .fetch_one(&api.pool)
        .await
        .expect("count");
    assert_eq!(commands, 6);
}

/// A safety reset without the checklist is the one command that must be
/// refused outright. SAF-020 makes a person confirm they have looked.
#[tokio::test]
async fn a_safety_reset_without_the_checklist_is_refused() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let member = api.login_value(&g.member).await;

    for body in [json!({}), json!({ "checklist_confirmed": false })] {
        let (status, _, _) = api
            .post_as(&format!("/v1/sites/{}/safety/reset", g.site), body, &member)
            .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "a lockout was cleared without anybody confirming they had looked"
        );
    }
}

#[tokio::test]
async fn a_guest_may_water_but_not_change_the_mode() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let zone = api.a_zone(g.site, 1, "Tomatoes").await;
    let guest = api.login_value(&g.guest).await;

    let (status, _, _) = api
        .post_as(
            &format!("/v1/sites/{}/zones/{zone}/water", g.site),
            json!({ "duration_s": 60 }),
            &guest,
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);

    let (status, _, _) = api
        .call_as(
            "PUT",
            &format!("/v1/sites/{}/zones/{zone}/mode", g.site),
            json!({ "mode": "auto" }),
            &guest,
        )
        .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "a guest changed a zone's mode"
    );
}

/// A command belongs to whoever issued it (spec 07 §7.4).
#[tokio::test]
async fn a_command_is_only_visible_to_the_account_that_issued_it() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let zone = api.a_zone(g.site, 1, "Tomatoes").await;

    let (_, body, _) = api
        .post_as(
            &format!("/v1/sites/{}/zones/{zone}/water", g.site),
            json!({ "duration_s": 60 }),
            &g.owner,
        )
        .await;
    let id = body["command_id"].as_str().expect("an id");

    let guest = api.login_value(&g.guest).await;
    let (status, _, _) = api.get_as(&format!("/v1/commands/{id}"), &guest).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a guest read somebody else's command"
    );
}

// --- history --------------------------------------------------------------

#[tokio::test]
async fn readings_come_back_raw_or_hourly() {
    let api = Api::new().await;
    let g = garden(&api).await;
    api.some_readings(g.site, 7).await;
    let guest = api.login_value(&g.guest).await;

    let (status, raw, _) = api
        .get_as(
            &format!("/v1/sites/{}/readings?sensor=7&kind=1&res=raw", g.site),
            &guest,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    let raw = raw.as_array().expect("points");
    assert!(!raw.is_empty(), "no raw points");
    assert!(
        raw[0]["at"].is_number() && raw[0]["value"].is_number(),
        "{:?}",
        raw[0]
    );

    let (status, hourly, _) = api
        .get_as(
            &format!("/v1/sites/{}/readings?sensor=7&kind=1&res=hour", g.site),
            &guest,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let hourly = hourly.as_array().expect("points");
    assert!(!hourly.is_empty(), "no hourly points");
    assert!(
        hourly[0]["min"].is_number() && hourly[0]["max"].is_number(),
        "hourly points have no bounds: {:?}",
        hourly[0]
    );
    assert!(
        hourly.len() < raw.len(),
        "the hourly series is not an aggregate of the raw one"
    );
}

#[tokio::test]
async fn events_can_be_filtered_by_kind_and_time() {
    let api = Api::new().await;
    let g = garden(&api).await;
    api.some_events(g.site).await;
    let guest = api.login_value(&g.guest).await;

    let (status, all, _) = api
        .get_as(&format!("/v1/sites/{}/events", g.site), &guest)
        .await;
    assert_eq!(status, StatusCode::OK, "{all}");
    assert!(all.as_array().map(Vec::len).unwrap_or(0) >= 2);

    let (_, watered, _) = api
        .get_as(&format!("/v1/sites/{}/events?kind=watered", g.site), &guest)
        .await;
    let watered = watered.as_array().expect("events");
    assert!(!watered.is_empty());
    assert!(
        watered.iter().all(|e| e["kind"] == json!("watered")),
        "the kind filter let something else through"
    );
}

/// An unbounded history query is a way to ask Canopy for every row it has.
///
/// The fixture is deliberately larger than a page. With two dozen readings
/// the assertion below is true whatever the cap does, which is how the
/// first version of this test passed against a `cap` that ignored its
/// limit entirely.
#[tokio::test]
async fn a_history_query_is_capped() {
    const PAGE: usize = tendrix_canopy_api::history::MAX_POINTS;

    let api = Api::new().await;
    let g = garden(&api).await;
    api.more_readings_than_a_page(g.site, 7, PAGE + 500).await;
    let guest = api.login_value(&g.guest).await;

    let (status, body, _) = api
        .get_as(
            &format!(
                "/v1/sites/{}/readings?sensor=7&kind=1&res=raw&limit=100000&from=0&to=99999999999",
                g.site
            ),
            &guest,
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body.as_array().map(Vec::len),
        Some(PAGE),
        "a client asked for a hundred thousand points and was not held to a page"
    );
}

// --- the Almanac and members ---------------------------------------------

#[tokio::test]
async fn the_almanac_is_readable_by_anybody_signed_in() {
    let api = Api::new().await;
    let g = garden(&api).await;

    // No demo data: a new Canopy has to offer what the hub knows (PRD-016).
    let (status, body, _) = api.get_as("/v1/almanac", &g.stranger).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let profiles = body.as_array().expect("a list");
    assert!(
        profiles.len() >= 30,
        "the built-in profiles are missing: {body}"
    );
    assert!(profiles.iter().any(|p| p["key"] == "snake_plant"));
}

// APP-043 / PRD-016: a site's own profile takes the built-in one's place for
// that site alone, and goes to the hub, which is what decides with it.
#[tokio::test]
async fn a_sites_own_profile_is_served_and_sent_to_the_hub() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let path = format!("/v1/sites/{}/profiles", g.site);
    let basil = json!({
        "key": "basil", "name": "Basil, clay pot", "moisture_low": 32.5,
        "moisture_high": 48.0, "temp_min_c": 10.0, "temp_max_c": 32.0,
        "humidity_min": 40.0, "humidity_max": 70.0,
    });

    let (_, almanac, _) = api.get_as("/v1/almanac", &g.owner).await;
    let (status, before, _) = api.get_as(&path, &g.guest).await;
    assert_eq!(status, StatusCode::OK, "{before}");
    assert_eq!(before, almanac, "a site starts with the Almanac");

    let (status, body, _) = api.post_as(&path, basil.clone(), &g.owner).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let (_, after, _) = api.get_as(&path, &g.guest).await;
    let after = after.as_array().expect("a list");
    assert_eq!(after.len(), almanac.as_array().expect("a list").len());
    assert!(after.contains(&basil), "{after:?}");
    let (_, unchanged, _) = api.get_as("/v1/almanac", &g.owner).await;
    assert_eq!(unchanged, almanac, "one site changed everybody's Almanac");

    let sent = commands_sent(&api, g.site).await;
    assert_eq!(sent, [json!({ "kind": "set_profile", "detail": basil })]);
}

#[tokio::test]
async fn a_profile_nobody_may_save_or_the_hub_would_refuse_is_not_stored() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let path = format!("/v1/sites/{}/profiles", g.site);
    let good = json!({
        "key": "basil", "name": "Basil", "moisture_low": 30.0,
        "moisture_high": 45.0, "temp_min_c": 10.0, "temp_max_c": 32.0,
        "humidity_min": 40.0, "humidity_max": 70.0,
    });

    let (status, _, _) = api.post_as(&path, good.clone(), &g.member).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a member saved a profile");
    let (status, _, _) = api.get_as(&path, &g.stranger).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    for (field, value) in [
        ("key", json!("Basil!")),
        ("name", json!("  ")),
        ("moisture_low", json!(45.0)),
        ("moisture_high", json!(101.0)),
        ("temp_min_c", json!(40.0)),
        ("humidity_max", json!(10.0)),
    ] {
        let mut bad = good.clone();
        bad[field] = value;
        let (status, body, _) = api.post_as(&path, bad, &g.owner).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{field}: {body}");
    }
    assert!(commands_sent(&api, g.site).await.is_empty());
}

#[tokio::test]
async fn only_the_owner_may_invite_somebody() {
    let api = Api::new().await;
    let g = garden(&api).await;
    api.account("invitee@example.com", PW).await;
    let member = api.login_value(&g.member).await;

    let path = format!("/v1/sites/{}/members", g.site);
    let body = json!({ "email": "invitee@example.com", "role": "guest" });

    let (status, _, _) = api.post_as(&path, body.clone(), &member).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a member invited somebody");

    let (status, answer, _) = api.post_as(&path, body, &g.owner).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
}

/// The member list carries addresses, so it is the owner's alone, like
/// inviting.
#[tokio::test]
async fn only_the_owner_may_list_the_members() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let path = format!("/v1/sites/{}/members", g.site);

    for (who, session) in [("member", &g.member), ("guest", &g.guest)] {
        let session = api.login_value(session).await;
        let (status, _, _) = api.get_as(&path, &session).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "a {who} listed the members");
    }
    let stranger = api.login_value(&g.stranger).await;
    let (status, _, _) = api.get_as(&path, &stranger).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a stranger learned the site exists"
    );

    let (status, body, _) = api.get_as(&path, &g.owner).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut seen: Vec<(String, String)> = body
        .as_array()
        .expect("a list")
        .iter()
        .map(|m| {
            (
                m["email"].as_str().unwrap().into(),
                m["role"].as_str().unwrap().into(),
            )
        })
        .collect();
    seen.sort();
    assert_eq!(
        seen,
        [
            ("guest@example.com".into(), "guest".into()),
            ("member@example.com".into(), "member".into()),
            ("owner@example.com".into(), "owner".into()),
        ]
    );
}

#[tokio::test]
async fn the_owner_can_remove_a_member_and_they_lose_the_site() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let guest_id = api.account_id("guest@example.com").await;
    let guest = api.login_value(&g.guest).await;
    let site = format!("/v1/sites/{}/zones", g.site);
    let path = format!("/v1/sites/{}/members/{guest_id}", g.site);

    let member = api.login_value(&g.member).await;
    let (status, _, _) = api.delete_as(&path, &member).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a member removed somebody");

    let (status, body, _) = api.delete_as(&path, &g.owner).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, _, _) = api.get_as(&site, &guest).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a removed guest still sees the site"
    );

    let (status, _, _) = api.delete_as(&path, &g.owner).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "removing nobody succeeded");
}

/// A site with no owner can never be configured again, and nobody could
/// add one back.
#[tokio::test]
async fn the_last_owner_cannot_be_removed() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let owner_id = api.account_id("owner@example.com").await;
    let path = format!("/v1/sites/{}/members/{owner_id}", g.site);

    let (status, body, _) = api.delete_as(&path, &g.owner).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    // With a second owner it is allowed.
    api.post_as(
        &format!("/v1/sites/{}/members", g.site),
        json!({ "email": "member@example.com", "role": "owner" }),
        &g.owner,
    )
    .await;
    let (status, body, _) = api.delete_as(&path, &g.owner).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
}

// --- CLD-033: the audit trail --------------------------------------------

/// "Every write that changes a site is recorded in `event` with the account
/// ID." The account is the part that matters: an audit trail that cannot
/// name anybody is not one.
#[tokio::test]
async fn every_write_is_recorded_against_the_account_that_made_it() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let zone = api.a_zone(g.site, 1, "Tomatoes").await;
    let owner_id = api.account_id("owner@example.com").await;

    api.patch_as(
        &format!("/v1/sites/{}/zones/{zone}", g.site),
        json!({ "name": "Renamed" }),
        &g.owner,
    )
    .await;
    api.post_as(
        &format!("/v1/sites/{}/zones/{zone}/water", g.site),
        json!({ "duration_s": 60 }),
        &g.owner,
    )
    .await;

    let rows: Vec<(String, Option<Uuid>)> =
        sqlx::query_as("select kind, account_id from event where site_id = $1 order by time")
            .bind(g.site)
            .fetch_all(&api.pool)
            .await
            .expect("events");

    assert!(rows.len() >= 2, "only {} audit rows: {rows:?}", rows.len());
    for (kind, account) in &rows {
        assert_eq!(
            *account,
            Some(owner_id),
            "`{kind}` was recorded without the account that caused it"
        );
    }
}

/// Reads are not writes. An audit trail that records every chart somebody
/// looked at is one nobody will read.
#[tokio::test]
async fn reading_the_api_records_nothing() {
    let api = Api::new().await;
    let g = garden(&api).await;
    api.a_zone(g.site, 1, "Tomatoes").await;

    api.get_as(&format!("/v1/sites/{}", g.site), &g.owner).await;
    api.get_as(&format!("/v1/sites/{}/zones", g.site), &g.owner)
        .await;
    api.get_as(&format!("/v1/sites/{}/events", g.site), &g.owner)
        .await;

    let rows: i64 = sqlx::query_scalar("select count(*) from event where site_id = $1")
        .bind(g.site)
        .fetch_one(&api.pool)
        .await
        .expect("count");
    assert_eq!(rows, 0, "reading the API wrote {rows} audit rows");
}

// --- CLD-030: the OpenAPI document ---------------------------------------

#[tokio::test]
async fn the_openapi_document_describes_what_is_actually_routed() {
    let api = Api::new().await;
    let (status, doc, kind) = api.get("/v1/openapi.json").await;
    assert_eq!(status, StatusCode::OK);
    assert!(kind.starts_with("application/json"), "{kind}");
    assert!(
        doc["openapi"]
            .as_str()
            .unwrap_or_default()
            .starts_with("3.1"),
        "CLD-030 says OpenAPI 3.1, the document says {:?}",
        doc["openapi"]
    );

    let paths = doc["paths"].as_object().expect("paths");
    for want in [
        "/v1/auth/login",
        "/v1/sites",
        "/v1/sites/{id}",
        "/v1/sites/{id}/zones",
        "/v1/sites/{id}/zones/{zid}/water",
        "/v1/sites/{id}/readings",
        "/v1/sites/{id}/events",
        "/v1/commands/{id}",
        "/v1/almanac",
    ] {
        assert!(paths.contains_key(want), "`{want}` is not in the document");
    }

    // The internal endpoints EMQX uses are not part of the public API.
    for hidden in ["/internal/emqx/authn", "/internal/emqx/authz"] {
        assert!(!paths.contains_key(hidden), "`{hidden}` is published");
    }
}

/// Generated from the handlers, so it cannot describe a route that does not
/// exist — which is the failure a hand-written document has.
#[tokio::test]
async fn the_document_is_served_without_authentication() {
    let api = Api::new().await;
    let (status, _, _) = api.get("/v1/openapi.json").await;
    assert_eq!(
        status,
        StatusCode::OK,
        "a client cannot discover the API without already knowing how to log in"
    );
}

// --- push tokens (P3-T10) ---------------------------------------------------

async fn phones(api: &Api) -> Vec<(String, String)> {
    sqlx::query_as(
        "select a.email, t.token from push_token t join account a on a.id = t.account_id
         order by a.email, t.token",
    )
    .fetch_all(&api.pool)
    .await
    .expect("tokens")
}

/// Two people, one phone: it follows whoever signed in last, and signing out
/// of an account does not silence somebody else's phone.
#[tokio::test]
async fn a_phone_belongs_to_whoever_signed_in_last() {
    let api = Api::new().await;
    let first = api.account("first@example.com", PW).await;
    let second = api.account("second@example.com", PW).await;
    let phone = json!({ "platform": "fcm", "token": "abc:DEF-1_2" });

    for session in [&first, &first, &second] {
        let (status, body, _) = api
            .call_as("PUT", "/v1/push-tokens", phone.clone(), session)
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    }
    let expected = vec![("second@example.com".to_owned(), "abc:DEF-1_2".to_owned())];
    assert_eq!(phones(&api).await, expected);

    api.call_as("DELETE", "/v1/push-tokens", phone.clone(), &first)
        .await;
    assert_eq!(phones(&api).await, expected, "a stranger silenced a phone");
    api.call_as("DELETE", "/v1/push-tokens", phone, &second)
        .await;
    assert_eq!(phones(&api).await, vec![]);
}

#[tokio::test]
async fn an_account_keeps_only_its_newest_phones() {
    let api = Api::new().await;
    let me = api.account("me@example.com", PW).await;
    for n in 0..22 {
        api.clock.advance(time::Duration::seconds(1));
        let phone = json!({ "platform": "fcm", "token": format!("phone-{n:02}") });
        api.call_as("PUT", "/v1/push-tokens", phone, &me).await;
    }
    let phones = phones(&api).await;
    assert_eq!(phones.len(), 20);
    assert_eq!(phones[0].1, "phone-02");
}

/// Apple's token becomes part of a URL.
#[tokio::test]
async fn what_is_not_a_push_token_is_refused() {
    let api = Api::new().await;
    let me = api.account("me@example.com", PW).await;
    for (platform, token) in [
        ("apns", "../../1/other"),
        ("apns", ""),
        ("fcm", ""),
        ("fcm", "a b"),
    ] {
        let phone = json!({ "platform": platform, "token": token });
        let (status, _, _) = api.call_as("PUT", "/v1/push-tokens", phone, &me).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{platform} {token:?}");
    }
    let (status, _, _) = api
        .call_as("PUT", "/v1/push-tokens", json!({}), &json!({}))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

// --- windows, weather rules and the site's own time --------------------------

#[tokio::test]
async fn windows_and_weather_rules_can_be_changed_and_reach_the_hub() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let zone = api.a_zone(g.site, 1, "Tomatoes").await;
    let path = format!("/v1/sites/{}/zones/{zone}", g.site);
    let change = json!({
        "outdoor": true,
        "windows": [{ "start_hour": 5, "end_hour": 9 }, { "start_hour": 22, "end_hour": 4 }],
        "rain_skip_mm": 6.5, "heat_boost_at_c": 34.0, "heat_boost_pct": 7.5,
    });

    let (status, body, _) = api.patch_as(&path, change.clone(), &g.owner).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let sent = commands_sent(&api, g.site).await;
    for (key, value) in change.as_object().expect("an object") {
        assert_eq!(&body[key], value, "{key} was not saved");
        assert_eq!(&sent[0]["detail"][key], value, "{key} was not sent");
    }

    // Absent leaves them alone; empty means any time.
    let (_, body, _) = api
        .patch_as(&path, json!({ "name": "Beans" }), &g.owner)
        .await;
    assert_eq!(body["windows"], change["windows"]);
    let (_, body, _) = api
        .patch_as(&path, json!({ "windows": [] }), &g.owner)
        .await;
    assert_eq!(body["windows"], json!([]));
}

#[tokio::test]
async fn a_window_or_weather_rule_that_makes_no_sense_is_refused() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let zone = api.a_zone(g.site, 1, "Tomatoes").await;
    let path = format!("/v1/sites/{}/zones/{zone}", g.site);
    for bad in [
        json!({ "windows": [{ "start_hour": 6, "end_hour": 6 }] }),
        json!({ "windows": [{ "start_hour": 24, "end_hour": 3 }] }),
        json!({ "windows": [{ "start_hour": 6, "end_hour": 25 }] }),
        json!({ "rain_skip_mm": -1 }),
        json!({ "heat_boost_at_c": 99 }),
        json!({ "heat_boost_pct": 31 }),
    ] {
        let (status, body, _) = api.patch_as(&path, bad.clone(), &g.owner).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad} → {body}");
    }
    assert!(commands_sent(&api, g.site).await.is_empty());
}

#[tokio::test]
async fn a_site_knows_its_own_offset_from_utc() {
    let api = Api::new().await;
    let me = api.account("new@example.com", PW).await;
    let mut site = json!({ "name": "Home", "lat": 1.0, "lon": 2.0, "tz": "Asia/Kolkata",
                           "topology": "hub" });
    let (status, body, _) = api.post_as("/v1/sites", site.clone(), &me).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["utc_offset_s"], json!(19_800));
    let id = body["id"].as_str().expect("an id").to_owned();

    site["tz"] = json!("Asia/Atlantis");
    let (status, body, _) = api.post_as("/v1/sites", site, &me).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    // A name stored before it was checked must not make the site unreadable.
    sqlx::query("update site set tz = 'Asia/Atlantis'")
        .execute(&api.pool)
        .await
        .expect("update");
    let (status, body, _) = api.get_as(&format!("/v1/sites/{id}"), &me).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["utc_offset_s"], json!(0));
}

/// The app sets the mode with a command. Canopy has to remember it, or
/// renaming the zone a week later would send the old mode with the new name
/// and put a zone somebody had set to Watch back into Auto.
#[tokio::test]
async fn an_edit_after_a_mode_change_keeps_the_new_mode() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let zone = api.a_zone(g.site, 1, "Tomatoes").await;
    let path = format!("/v1/sites/{}/zones/{zone}", g.site);
    // Still unconfirmed when the mode changes.
    api.patch_as(&path, json!({ "mode": "auto" }), &g.owner)
        .await;

    let (status, body, _) = api
        .call_as(
            "PUT",
            &format!("{path}/mode"),
            json!({ "mode": "watch" }),
            &g.owner,
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let (_, body, _) = api
        .patch_as(&path, json!({ "name": "Beans" }), &g.owner)
        .await;
    assert_eq!(body["mode"], json!("watch"));

    for cmd in commands_sent(&api, g.site).await {
        assert_eq!(cmd["detail"]["mode"], json!("watch"), "{cmd}");
    }
}

/// The app's banner and its Resume button go by these two (APP-006).
#[tokio::test]
async fn hold_and_away_are_shown_once_the_hub_has_carried_them_out() {
    let api = Api::new().await;
    let g = garden(&api).await;
    let site = format!("/v1/sites/{}", g.site);
    let now = u64::try_from(OffsetDateTime::now_utc().unix_timestamp()).unwrap();

    for (method, path, body, ok, hold, away) in [
        ("POST", "hold", json!({}), None, json!(null), false),
        ("POST", "hold", json!({}), Some(true), json!(0), false),
        ("DELETE", "hold", json!({}), Some(false), json!(0), false),
        ("DELETE", "hold", json!({}), Some(true), json!(null), false),
        (
            "POST",
            "hold",
            json!({ "until": now + 3600 }),
            Some(true),
            json!(now + 3600),
            false,
        ),
        (
            "POST",
            "hold",
            json!({ "until": now - 60 }),
            Some(true),
            json!(null),
            false,
        ),
        (
            "PUT",
            "away",
            json!({ "away": true }),
            None,
            json!(null),
            false,
        ),
        (
            "PUT",
            "away",
            json!({ "away": true }),
            Some(true),
            json!(null),
            true,
        ),
        (
            "PUT",
            "away",
            json!({ "away": false }),
            Some(true),
            json!(null),
            false,
        ),
    ] {
        let (status, answer, _) = api
            .call_as(method, &format!("{site}/{path}"), body.clone(), &g.owner)
            .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{answer}");
        if let Some(ok) = ok {
            let id = answer["command_id"].as_str().unwrap().parse().unwrap();
            tendrix_canopy_db::api::record_outcome(
                &api.pool,
                g.site,
                id,
                ok,
                None,
                OffsetDateTime::now_utc(),
            )
            .await
            .unwrap();
        }
        let (_, seen, _) = api.get_as(&site, &g.owner).await;
        assert_eq!(seen["hold_until"], hold, "{method} {path} {body} {ok:?}");
        assert_eq!(seen["away"], json!(away), "{method} {path} {body} {ok:?}");
    }
}
