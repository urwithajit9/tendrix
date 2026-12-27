//! The local REST API (P1-T12, HUB-060…063, spec 07 §7.4).
//!
//! Two things are being protected here.
//!
//! **Authentication.** This API can water a garden and clear a safety lockout.
//! It listens on the home network, where anything — a guest's laptop, a
//! compromised television — can reach it. An unauthenticated request must get
//! nowhere, and the token comparison must not leak its answer through timing.
//!
//! **Shape.** HUB-062 says the JSON matches Canopy's API so the app and the
//! Home Assistant integration can speak to either without knowing which. A
//! field renamed here is a client broken there, and nothing else would catch it.
//!
//! The tests drive the router directly rather than over a socket: same code
//! path, no ports, no TLS handshake, and fast enough to run on every push.

// Test-harness helpers: `allow-expect-in-tests` and friends only cover `#[test]`
// functions, not the helpers they call.
#![allow(clippy::expect_used, clippy::panic)]

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::BodyExt as _;
use serde_json::{json, Value};
use tendrix_hub_api::auth::Tokens;
use tendrix_hub_api::{router, ApiState};
use tower::ServiceExt as _;

const SITE: &str = "home-1";
const TOKEN: &str = "a-test-token-that-is-long-enough-to-be-real";

async fn state() -> (ApiState, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let state = ApiState::for_tests(SITE, &dir.path().join("rings.db"), Tokens::with(&[TOKEN]))
        .await
        .expect("state");
    (state, dir)
}

async fn send(
    state: &ApiState,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(path);
    if let Some(t) = token {
        req = req.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let req = match body {
        Some(v) => req
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(v.to_string()))
            .expect("request"),
        None => req.body(Body::empty()).expect("request"),
    };
    let response = router(state.clone()).oneshot(req).await.expect("response");
    let status = response.status();
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, value)
}

async fn get(state: &ApiState, path: &str) -> (StatusCode, Value) {
    send(state, Method::GET, path, Some(TOKEN), None).await
}

// ---------------------------------------------------------------------------
// HUB-061 — authentication
// ---------------------------------------------------------------------------

/// Every endpoint that is not explicitly public must refuse an unauthenticated
/// request. Listing them out rather than testing one is deliberate: a new route
/// added without the auth layer is exactly the mistake this catches.
#[tokio::test]
async fn no_endpoint_serves_an_unauthenticated_request() {
    let (state, _dir) = state().await;
    let cases = [
        (Method::GET, format!("/local/v1/sites/{SITE}"), None),
        (Method::GET, format!("/local/v1/sites/{SITE}/zones"), None),
        (
            Method::POST,
            format!("/local/v1/sites/{SITE}/zones/1/water"),
            Some(json!({"duration_s": 300})),
        ),
        (
            Method::POST,
            format!("/local/v1/sites/{SITE}/zones/1/approve"),
            None,
        ),
        (
            Method::PUT,
            format!("/local/v1/sites/{SITE}/zones/1/mode"),
            Some(json!({"mode": "auto"})),
        ),
        (
            Method::POST,
            format!("/local/v1/sites/{SITE}/hold"),
            Some(json!({})),
        ),
        (
            Method::POST,
            format!("/local/v1/sites/{SITE}/safety/reset"),
            Some(json!({"checklist_confirmed": true})),
        ),
        (Method::GET, format!("/local/v1/sites/{SITE}/events"), None),
        (Method::GET, "/local/v1/almanac".to_owned(), None),
    ];
    for (method, path, body) in cases {
        let (status, _) = send(&state, method.clone(), &path, None, body.clone()).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "{method} {path} served an unauthenticated request"
        );
        // And a wrong token is no better than none.
        let (status, _) = send(&state, method.clone(), &path, Some("wrong"), body).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "{method} {path} accepted a wrong token"
        );
    }
}

/// Health is deliberately public: a person debugging a hub that will not
/// start should not need a token to learn it is alive. It must therefore say
/// nothing about the garden.
#[tokio::test]
async fn health_is_public_and_says_nothing_useful_to_a_stranger() {
    let (state, _dir) = state().await;
    let (status, body) = send(&state, Method::GET, "/local/v1/health", None, None).await;
    assert_eq!(status, StatusCode::OK);
    let text = body.to_string();
    for leak in [SITE, TOKEN, "zone", "valve", "moisture"] {
        assert!(
            !text.contains(leak),
            "health exposed {leak:?} to an unauthenticated caller: {text}"
        );
    }
}

/// The document is public too. It describes the API's shape, which is already
/// in the published spec — but it must stay a *schema*, with nothing about
/// this particular garden in it.
#[tokio::test]
async fn the_openapi_document_is_public_and_holds_no_site_data() {
    let (state, _dir) = state().await;
    let (status, body) = send(&state, Method::GET, "/local/v1/openapi.json", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["openapi"], "3.1.0");
    let text = body.to_string();
    for leak in [SITE, TOKEN, "Basil", "Test site"] {
        assert!(
            !text.contains(leak),
            "the document exposed {leak:?} to an unauthenticated caller"
        );
    }
}

/// A malformed header must be refused rather than parsed hopefully.
#[tokio::test]
async fn a_malformed_authorization_header_is_refused() {
    let (state, _dir) = state().await;
    for header_value in [
        TOKEN.to_owned(),                // no scheme
        format!("Basic {TOKEN}"),        // wrong scheme
        "Bearer".to_owned(),             // no token
        "Bearer ".to_owned(),            // empty token
        format!("bearer {TOKEN} extra"), // trailing junk
    ] {
        let req = Request::builder()
            .method(Method::GET)
            .uri(format!("/local/v1/sites/{SITE}"))
            .header(header::AUTHORIZATION, header_value.clone())
            .body(Body::empty())
            .expect("request");
        let response = router(state.clone()).oneshot(req).await.expect("response");
        assert_eq!(
            response.status(),
            StatusCode::UNAUTHORIZED,
            "accepted {header_value:?}"
        );
    }
}

/// A token matches itself and nothing else — in particular not a prefix of
/// itself, which is what a comparison that stops at the first differing byte
/// would effectively accept under a timing attack.
///
/// That `accepts` is *also* constant time is not asserted here, because a unit
/// test cannot show it: it follows from hashing to a fixed 32 bytes and
/// comparing with `subtle`, and is argued in `auth.rs` instead.
#[test]
fn a_token_matches_itself_and_nothing_else() {
    let tokens = Tokens::with(&[TOKEN]);
    assert!(tokens.accepts(TOKEN));
    assert!(!tokens.accepts("wrong"));
    assert!(!tokens.accepts(""));
    // A prefix must not be accepted, and nor must an extension.
    assert!(!tokens.accepts(&TOKEN[..TOKEN.len() - 1]));
    assert!(!tokens.accepts(&format!("{TOKEN}x")));
}

/// Several clients pair over time (the app, the Console, Home Assistant), so
/// more than one token is valid at once, and revoking one must not affect the
/// others.
#[test]
fn tokens_can_be_added_and_revoked_independently() {
    let mut tokens = Tokens::with(&["first-token-long-enough"]);
    tokens.add("second-token-long-enough");
    assert!(tokens.accepts("first-token-long-enough"));
    assert!(tokens.accepts("second-token-long-enough"));
    tokens.revoke("first-token-long-enough");
    assert!(!tokens.accepts("first-token-long-enough"));
    assert!(
        tokens.accepts("second-token-long-enough"),
        "revoking one token invalidated another"
    );
}

#[test]
fn a_generated_token_is_long_and_unguessable() {
    let a = Tokens::generate();
    let b = Tokens::generate();
    assert_ne!(a, b, "tokens are not random");
    assert!(a.len() >= 32, "token is only {} chars", a.len());
}

// ---------------------------------------------------------------------------
// HUB-062 — the same JSON shapes as Canopy (spec 07 §7.4)
// ---------------------------------------------------------------------------

/// The app and the HA integration are written against these names. A rename
/// here breaks them silently, and nothing else in the workspace would notice.
#[tokio::test]
async fn the_site_resource_has_the_fields_the_spec_lists() {
    let (state, _dir) = state().await;
    let (status, body) = get(&state, &format!("/local/v1/sites/{SITE}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for field in ["id", "name", "zones", "devices", "safety"] {
        assert!(
            body.get(field).is_some(),
            "site is missing {field:?}: {body}"
        );
    }
    assert!(body["zones"].is_array(), "zones must be an array: {body}");
    // Safety state is what the app's lockout screen reads (APP-009).
    for field in ["locked_out", "supply_on", "open_valves"] {
        assert!(
            body["safety"].get(field).is_some(),
            "safety is missing {field:?}: {body}"
        );
    }
}

#[tokio::test]
async fn a_zone_resource_has_the_fields_the_spec_lists() {
    let (state, _dir) = state().await;
    let (status, body) = get(&state, &format!("/local/v1/sites/{SITE}/zones")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let zones = body.as_array().expect("zones array");
    assert!(!zones.is_empty(), "the test site should have zones");
    for field in ["id", "name", "profile_key", "mode", "outdoor", "state"] {
        assert!(
            zones[0].get(field).is_some(),
            "zone is missing {field:?}: {}",
            zones[0]
        );
    }
    // Mode is a lowercase string, not an integer: the app shows it and Home
    // Assistant maps it to a `select` (APP-061).
    let mode = zones[0]["mode"].as_str().expect("mode is a string");
    assert!(
        ["watch", "ask", "auto"].contains(&mode),
        "unexpected mode {mode:?}"
    );
}

/// RFC 9457 problem details (CLD-030's sibling). The app shows `detail` to the
/// person, so an error must carry one.
#[tokio::test]
async fn errors_are_problem_details() {
    let (state, _dir) = state().await;
    let (status, body) = get(&state, &format!("/local/v1/sites/{SITE}/zones/9999")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for field in ["type", "title", "status"] {
        assert!(
            body.get(field).is_some(),
            "problem detail is missing {field:?}: {body}"
        );
    }
    assert_eq!(body["status"], 404);
}

#[tokio::test]
async fn a_request_for_another_site_is_refused() {
    let (state, _dir) = state().await;
    let (status, _) = get(&state, "/local/v1/sites/somewhere-else").await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "the hub answered for a site it does not run"
    );
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// PRD-011 bounds a manual run to 1–15 minutes. The API refuses out-of-range
/// requests rather than clamping them, so the person is told.
#[tokio::test]
async fn water_now_validates_its_duration() {
    let (state, _dir) = state().await;
    for bad in [0, 30, 59, 901, 36_000] {
        let (status, _) = send(
            &state,
            Method::POST,
            &format!("/local/v1/sites/{SITE}/zones/1/water"),
            Some(TOKEN),
            Some(json!({ "duration_s": bad })),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "{bad} s was accepted as a manual run"
        );
    }
    let (status, body) = send(
        &state,
        Method::POST,
        &format!("/local/v1/sites/{SITE}/zones/1/water"),
        Some(TOKEN),
        Some(json!({ "duration_s": 300 })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    // CLD-031: a command returns 202 with an id, because the result arrives
    // later as a Heartwood action.
    assert!(body.get("command_id").is_some(), "no command id: {body}");
}

/// SAF-021: a lockout clears only when a person confirms the checklist. The
/// API must not offer a way around that, because the app's lockout screen
/// (APP-009) is the only thing standing between a leak and watering resuming.
#[tokio::test]
async fn a_lockout_reset_requires_the_checklist() {
    let (state, _dir) = state().await;
    for body in [json!({}), json!({"checklist_confirmed": false})] {
        let (status, _) = send(
            &state,
            Method::POST,
            &format!("/local/v1/sites/{SITE}/safety/reset"),
            Some(TOKEN),
            Some(body.clone()),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "a lockout reset was accepted without the checklist: {body}"
        );
    }
    let (status, _) = send(
        &state,
        Method::POST,
        &format!("/local/v1/sites/{SITE}/safety/reset"),
        Some(TOKEN),
        Some(json!({"checklist_confirmed": true})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
}

#[tokio::test]
async fn setting_a_mode_accepts_only_the_three_modes() {
    let (state, _dir) = state().await;
    for bad in ["", "AUTO", "automatic", "off", "1"] {
        let (status, _) = send(
            &state,
            Method::PUT,
            &format!("/local/v1/sites/{SITE}/zones/1/mode"),
            Some(TOKEN),
            Some(json!({ "mode": bad })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "mode {bad:?} was accepted");
    }
    for good in ["watch", "ask", "auto"] {
        let (status, _) = send(
            &state,
            Method::PUT,
            &format!("/local/v1/sites/{SITE}/zones/1/mode"),
            Some(TOKEN),
            Some(json!({ "mode": good })),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "mode {good:?} was refused");
    }
}

#[tokio::test]
async fn hold_and_resume_are_accepted() {
    let (state, _dir) = state().await;
    let (status, _) = send(
        &state,
        Method::POST,
        &format!("/local/v1/sites/{SITE}/hold"),
        Some(TOKEN),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let (status, _) = send(
        &state,
        Method::DELETE,
        &format!("/local/v1/sites/{SITE}/hold"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
}

// ---------------------------------------------------------------------------
// History (HUB-042)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn readings_can_be_queried_at_both_resolutions() {
    let (state, _dir) = state().await;
    for res in ["raw", "hour"] {
        let (status, body) = get(
            &state,
            &format!(
                "/local/v1/sites/{SITE}/readings?sensor=1&kind=moisture&from=0&to=100000&res={res}"
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "res={res}: {body}");
        assert!(body.is_array(), "readings must be an array: {body}");
    }
    let (status, _) = get(
        &state,
        &format!("/local/v1/sites/{SITE}/readings?sensor=1&kind=moisture&from=0&to=1&res=nonsense"),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "an unknown resolution was accepted"
    );
}

#[tokio::test]
async fn the_almanac_is_served() {
    let (state, _dir) = state().await;
    let (status, body) = get(&state, "/local/v1/almanac").await;
    assert_eq!(status, StatusCode::OK);
    let profiles = body.as_array().expect("array");
    assert!(profiles.len() >= 11, "only {} profiles", profiles.len());
    for field in ["key", "name", "moisture_low", "moisture_high"] {
        assert!(profiles[0].get(field).is_some(), "missing {field:?}");
    }
}

/// CLD-031. Every command carries an id of its own to the service that carries
/// it out, and that service's answer is the one a client is given.
#[tokio::test]
async fn a_command_ends_with_what_the_hub_says_became_of_it() {
    use prost::Message as _;
    use tendrix_genome::v1;

    let (state, _dir) = state().await;
    let topics = state.topics().clone();
    let result = |id: String| {
        let state = state.clone();
        async move {
            let path = format!("/local/v1/commands/{id}");
            send(&state, Method::GET, &path, Some(TOKEN), None).await.1
        }
    };

    for (path, body, ok, reason) in [
        ("hold", json!({}), true, None),
        (
            "safety/reset",
            json!({ "checklist_confirmed": true }),
            false,
            Some("lockout"),
        ),
    ] {
        let (status, accepted) = send(
            &state,
            Method::POST,
            &format!("/local/v1/sites/{SITE}/{path}"),
            Some(TOKEN),
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
        let id = accepted["command_id"].as_str().expect("an id").to_owned();

        let sent = state
            .published()
            .await
            .and_then(|mut p| p.pop())
            .expect("a message");
        let carried = if sent.topic == topics.hub_cmd() {
            v1::Command::decode(&*sent.payload)
                .expect("a command")
                .command_id
        } else {
            v1::CambiumCommand::decode(&*sent.payload)
                .expect("a command")
                .command_id
        };
        assert_eq!(carried, id, "{path}: nobody could answer this");
        assert_eq!(result(id.clone()).await["status"], json!("pending"));

        let answer = |command_id: &str| v1::CommandOutcome {
            command_id: command_id.to_owned(),
            at: 1,
            ok,
            reason: reason.map(str::to_owned),
        };
        // Canopy's commands are answered on the same topic.
        state
            .observe(&topics.outcome(), &answer("somebody-elses").encode_to_vec())
            .await;
        assert_eq!(result(id.clone()).await["status"], json!("pending"));
        state
            .observe(&topics.outcome(), &answer(&id).encode_to_vec())
            .await;
        let seen = result(id).await;
        assert_eq!(seen["status"], json!(if ok { "done" } else { "rejected" }));
        assert_eq!(seen["detail"], json!(reason));
    }
}
