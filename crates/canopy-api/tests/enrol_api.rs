//! Claim tokens, enrolment and what EMQX asks (P3-T04, CLD-002, CLD-003,
//! PRO-051, spec 06 §6.7).
//!
//! The Done-when for this task is two sentences, and both are about refusal:
//! a device certificate may only publish and subscribe under its own site's
//! prefix, and a claim token that is expired or already used is rejected.
//! Everything below is one of those two, or the authentication that has to
//! work for them to mean anything.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

mod harness;

use axum::http::StatusCode;
use harness::Api;
use serde_json::json;
use uuid::Uuid;

const PW: &str = "a long enough password";

/// A device's CSR, as the firmware would make one.
fn csr() -> String {
    use rcgen::{CertificateParams, KeyPair};
    let params = CertificateParams::default();
    let key = KeyPair::generate().expect("key");
    params
        .serialize_request(&key)
        .expect("csr")
        .pem()
        .expect("pem")
}

// --- claim tokens (PRO-051) ----------------------------------------------

#[tokio::test]
async fn a_claim_token_needs_a_bearer_token() {
    let api = Api::new().await;
    let site = api.a_site("owner@example.com").await;

    let (status, _, kind) = api
        .post(&format!("/v1/sites/{site}/claim-tokens"), json!({}))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(kind, "application/problem+json");
}

#[tokio::test]
async fn a_claim_token_needs_to_be_the_owner() {
    let api = Api::new().await;
    let site = api.a_site("owner@example.com").await;

    // A guest at the same site.
    let guest = api.account("guest@example.com", PW).await;
    api.add_member(site, "guest@example.com", "guest").await;
    let (status, _, _) = api
        .post_as(&format!("/v1/sites/{site}/claim-tokens"), json!({}), &guest)
        .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "a guest issued a claim token"
    );

    // Somebody with no part in this site at all.
    let stranger = api.account("stranger@example.com", PW).await;
    let (status, _, _) = api
        .post_as(
            &format!("/v1/sites/{site}/claim-tokens"),
            json!({}),
            &stranger,
        )
        .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a stranger learned that this site exists"
    );
}

#[tokio::test]
async fn an_owner_gets_a_token_that_expires_in_thirty_minutes() {
    let api = Api::new().await;
    let site = api.a_site("owner@example.com").await;
    let owner = api.login("owner@example.com", PW).await;

    let (status, body, _) = api
        .post_as(&format!("/v1/sites/{site}/claim-tokens"), json!({}), &owner)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert!(!body["claim_token"].as_str().unwrap_or_default().is_empty());
    assert_eq!(
        body["expires_in"],
        json!(1800),
        "PRO-051 says thirty minutes"
    );
}

// --- enrolment (CLD-002, CLD-003) ----------------------------------------

#[tokio::test]
async fn a_claim_token_and_a_csr_produce_a_certificate() {
    let api = Api::new().await;
    let site = api.a_site("owner@example.com").await;
    let token = api.claim_token(site).await;

    let (status, body, _) = api
        .post(
            "/v1/devices/enroll",
            json!({ "claim_token": token, "csr": csr(), "kind": "hub", "name": "Grove Hub" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    assert!(body["certificate"]
        .as_str()
        .unwrap_or_default()
        .contains("BEGIN CERTIFICATE"));
    assert!(body["chain"]
        .as_str()
        .unwrap_or_default()
        .contains("BEGIN CERTIFICATE"));

    // CLD-003: the hub pins Canopy's command-signing key here, and nowhere
    // else. Without it in this response there is no moment at which a hub
    // learns what to trust.
    let pinned = body["command_signing_key"].as_str().unwrap_or_default();
    assert_eq!(pinned.len(), 64, "no Ed25519 public key to pin: {body}");
    assert!(pinned.chars().all(|c| c.is_ascii_hexdigit()));

    // And the device exists, at the site the token named.
    let device: Uuid = body["device_id"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .expect("a device id");
    let at: Uuid = sqlx::query_scalar("select site_id from device where id = $1")
        .bind(device)
        .fetch_one(&api.pool)
        .await
        .expect("the device row");
    assert_eq!(at, site);
}

/// The authority a hub pins, delivered the one moment it can be.
///
/// `certificate` and `chain` let a hub prove who it is; neither tells it
/// who to believe. EMQX presents a leaf signed by the intermediate, and
/// a hub that trusted only the intermediate would be broken by the
/// rotation that intermediates exist to make possible — so the root is
/// what it pins, and this response is where it learns it. Enrolment
/// happens over HTTPS against a publicly-trusted certificate, which is
/// what makes handing over a trust anchor here safe.
#[tokio::test]
async fn enrolment_hands_over_the_root_to_pin() {
    let api = Api::new().await;
    let site = api.a_site("owner@example.com").await;
    let token = api.claim_token(site).await;

    let (status, body, _) = api
        .post(
            "/v1/devices/enroll",
            json!({ "claim_token": token, "csr": csr(), "kind": "hub", "name": "Grove Hub" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let root = body["root"].as_str().unwrap_or_default();
    assert!(root.contains("BEGIN CERTIFICATE"), "no root to pin: {body}");

    // And it is the root, not another copy of the chain: an intermediate
    // handed over under this name would verify today and fail the first
    // time one was reissued.
    let chain = body["chain"].as_str().unwrap_or_default();
    assert_ne!(
        root, chain,
        "the root and the intermediate are not the same"
    );
    assert_eq!(
        root.matches("BEGIN CERTIFICATE").count(),
        1,
        "one certificate, not a bundle: {root}"
    );
}

/// PRO-051: single-use. The token is a bearer credential handed over a
/// pairing session, so a second device presenting the same one must get
/// nothing.
#[tokio::test]
async fn a_claim_token_works_once() {
    let api = Api::new().await;
    let site = api.a_site("owner@example.com").await;
    let token = api.claim_token(site).await;

    let first = api
        .post(
            "/v1/devices/enroll",
            json!({ "claim_token": token.clone(), "csr": csr(), "kind": "hub", "name": "One" }),
        )
        .await;
    assert_eq!(first.0, StatusCode::CREATED);

    let second = api
        .post(
            "/v1/devices/enroll",
            json!({ "claim_token": token, "csr": csr(), "kind": "hub", "name": "Two" }),
        )
        .await;
    assert_eq!(
        second.0,
        StatusCode::UNAUTHORIZED,
        "the token enrolled twice"
    );

    let devices: i64 = sqlx::query_scalar("select count(*) from device")
        .fetch_one(&api.pool)
        .await
        .expect("count");
    assert_eq!(devices, 1);
}

/// PRO-051: thirty minutes. A token left in an app's memory overnight is
/// not a way into somebody's garden the next morning.
#[tokio::test]
async fn an_expired_claim_token_is_refused() {
    let api = Api::new().await;
    let site = api.a_site("owner@example.com").await;
    let token = api.claim_token(site).await;

    api.clock.advance(time::Duration::minutes(31));
    let (status, _, _) = api
        .post(
            "/v1/devices/enroll",
            json!({ "claim_token": token, "csr": csr(), "kind": "hub", "name": "Late" }),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "a 31-minute-old token worked"
    );
}

#[tokio::test]
async fn an_invented_claim_token_is_refused() {
    let api = Api::new().await;
    let (status, _, _) = api
        .post(
            "/v1/devices/enroll",
            json!({ "claim_token": "made up", "csr": csr(), "kind": "hub", "name": "x" }),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_bad_csr_or_an_unknown_kind_is_refused_without_spending_the_token() {
    let api = Api::new().await;
    let site = api.a_site("owner@example.com").await;
    let token = api.claim_token(site).await;

    let (status, _, _) = api
        .post(
            "/v1/devices/enroll",
            json!({ "claim_token": token.clone(), "csr": "not a csr", "kind": "hub", "name": "x" }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _, _) = api
        .post(
            "/v1/devices/enroll",
            json!({ "claim_token": token.clone(), "csr": csr(), "kind": "kettle", "name": "x" }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Neither mistake may have burned the token: a device that sent a
    // malformed request has to be able to try again without the owner
    // issuing another one.
    let (status, _, _) = api
        .post(
            "/v1/devices/enroll",
            json!({ "claim_token": token, "csr": csr(), "kind": "hub", "name": "x" }),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "a rejected request spent the token"
    );
}

// --- what EMQX asks (spec 06 §6.7) ---------------------------------------

#[tokio::test]
async fn emqx_is_told_to_allow_a_device_it_has_a_certificate_for() {
    let api = Api::new().await;
    let site = api.a_site("owner@example.com").await;
    let device = api.enrol(site, "hub", "Grove Hub").await;

    let (status, body, _) = api
        .post(
            "/internal/emqx/authn",
            json!({ "cert_common_name": device.id.to_string() }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["result"], json!("allow"));
    assert_eq!(
        body["is_superuser"],
        json!(false),
        "a device was made a superuser, which bypasses every ACL below"
    );
}

#[tokio::test]
async fn emqx_is_told_to_deny_a_name_that_is_not_a_device() {
    let api = Api::new().await;
    for name in ["", "not-a-uuid", &Uuid::new_v4().to_string()] {
        let (status, body, _) = api
            .post("/internal/emqx/authn", json!({ "cert_common_name": name }))
            .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "EMQX needs a 200 to read the answer"
        );
        assert_eq!(body["result"], json!("deny"), "`{name}` was allowed in");
    }
}

/// The Done-when, as a unit: a device certificate may publish and subscribe
/// under its own site's prefix and nowhere else.
#[tokio::test]
async fn a_device_may_only_use_its_own_sites_prefix() {
    let api = Api::new().await;
    let mine = api.a_site("owner@example.com").await;
    let theirs = api.a_site("neighbour@example.com").await;
    let device = api.enrol(mine, "hub", "Grove Hub").await;

    let allowed = [
        format!("canopy/{mine}/up/telemetry"),
        format!("canopy/{mine}/up/event"),
        format!("canopy/{mine}/down/cmd"),
        format!("canopy/{mine}/anything/at/all"),
        // A hub subscribes to its own downlink with a wildcard. Refusing
        // every `+` and `#` would be a tidy-looking rule that breaks the
        // only client this exists for.
        format!("canopy/{mine}/down/#"),
        format!("canopy/{mine}/+/telemetry"),
        format!("canopy/{mine}/#"),
    ];
    for topic in allowed {
        for action in ["publish", "subscribe"] {
            let (_, body, _) = api
                .post(
                    "/internal/emqx/authz",
                    json!({ "cert_common_name": device.id.to_string(), "topic": topic, "action": action }),
                )
                .await;
            assert_eq!(
                body["result"],
                json!("allow"),
                "{action} {topic} was denied"
            );
        }
    }

    let refused = [
        format!("canopy/{theirs}/up/telemetry"),
        format!("canopy/{theirs}/down/cmd"),
        "canopy/+/up/telemetry".to_owned(),
        "canopy/#".to_owned(),
        "#".to_owned(),
        "$SYS/#".to_owned(),
        "canopy".to_owned(),
        format!("canopy/{mine}"),
        format!("xcanopy/{mine}/up/telemetry"),
        // The one a prefix comparison gets wrong: a site id that *starts*
        // with this device's site id.
        format!("canopy/{mine}extra/up/telemetry"),
    ];
    for topic in refused {
        for action in ["publish", "subscribe"] {
            let (_, body, _) = api
                .post(
                    "/internal/emqx/authz",
                    json!({ "cert_common_name": device.id.to_string(), "topic": topic, "action": action }),
                )
                .await;
            assert_eq!(
                body["result"],
                json!("deny"),
                "{action} {topic} was allowed for a device at {mine}"
            );
        }
    }
}

#[tokio::test]
async fn an_unknown_certificate_is_denied_every_topic() {
    let api = Api::new().await;
    let site = api.a_site("owner@example.com").await;
    let (_, body, _) = api
        .post(
            "/internal/emqx/authz",
            json!({
                "cert_common_name": Uuid::new_v4().to_string(),
                "topic": format!("canopy/{site}/up/telemetry"),
                "action": "publish"
            }),
        )
        .await;
    assert_eq!(body["result"], json!("deny"));
}

/// The endpoints EMQX uses are not under `/v1`, and Caddy proxies only
/// `/v1/*`. If they ever moved, anybody on the internet could ask Canopy to
/// authorise a certificate.
#[tokio::test]
async fn the_emqx_endpoints_are_not_under_the_public_prefix() {
    let api = Api::new().await;
    for path in [
        "/v1/internal/emqx/authn",
        "/v1/emqx/authn",
        "/v1/internal/emqx/authz",
    ] {
        let (status, _, _) = api.post(path, json!({ "cert_common_name": "x" })).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "`{path}` answered");
    }
}

// --- per-site keys and authorities (P6-T09, CLD-002, CLD-003) -------------

/// Enrol one hub at a site and return the whole answer.
async fn enrolled(api: &Api, site: Uuid) -> serde_json::Value {
    let token = api.claim_token(site).await;
    let (status, body, _) = api
        .post(
            "/v1/devices/enroll",
            json!({ "claim_token": token, "csr": csr(), "kind": "hub", "name": "Hub" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    body
}

fn text(body: &serde_json::Value, field: &str) -> String {
    body[field].as_str().unwrap_or_default().to_owned()
}

fn first_cert(chain: &str) -> String {
    chain
        .split_inclusive("-----END CERTIFICATE-----")
        .next()
        .unwrap_or_default()
        .to_owned()
}

/// Hosted, two sites are two customers. The key each hub pins is its own
/// site's — not the other's, and not one key shared by every garden.
#[tokio::test]
async fn two_sites_hand_their_hubs_different_command_keys() {
    let api = Api::new().await;
    let a = api.a_site("a@example.com").await;
    let b = api.a_site("b@example.com").await;

    let pin_a = text(&enrolled(&api, a).await, "command_signing_key");
    let pin_b = text(&enrolled(&api, b).await, "command_signing_key");

    assert_eq!(pin_a.len(), 64);
    assert_ne!(pin_a, pin_b, "two sites were handed the same command key");
    assert_ne!(pin_a, api.global_command_key, "site A got the shared key");
    assert_ne!(pin_b, api.global_command_key, "site B got the shared key");
}

/// Every device at one site pins the same key — the downlink signs one
/// command per site, not per device.
#[tokio::test]
async fn devices_at_one_site_pin_the_same_key() {
    let api = Api::new().await;
    let site = api.a_site("owner@example.com").await;
    let first = text(&enrolled(&api, site).await, "command_signing_key");
    let second = text(&enrolled(&api, site).await, "command_signing_key");
    assert_eq!(first, second);
}

/// Migration. A site whose devices enrolled before P6-T09 has hubs that
/// pinned the shared key, and Canopy keeps signing that site's commands
/// with it. A device joining such a site must pin the same key, or Canopy
/// could command one of the two and not the other.
#[tokio::test]
async fn a_site_from_before_per_site_keys_keeps_handing_out_the_shared_key() {
    let api = Api::new().await;
    let site = api.a_site("owner@example.com").await;
    // A hub enrolled the old way: a device row, and no key of the site's own.
    sqlx::query("insert into device (site_id, kind, name) values ($1, 'hub', 'Old hub')")
        .bind(site)
        .execute(&api.pool)
        .await
        .expect("a legacy device");

    let pin = text(&enrolled(&api, site).await, "command_signing_key");
    assert_eq!(pin, api.global_command_key);
}

/// A device's chain runs through its own site's authority, so two sites'
/// devices are not issued by one key.
#[tokio::test]
async fn each_site_issues_its_devices_from_its_own_authority() {
    let api = Api::new().await;
    let a = api.a_site("a@example.com").await;
    let b = api.a_site("b@example.com").await;

    let chain_a = text(&enrolled(&api, a).await, "chain");
    let chain_b = text(&enrolled(&api, b).await, "chain");
    for chain in [&chain_a, &chain_b] {
        assert_eq!(
            chain.matches("BEGIN CERTIFICATE").count(),
            2,
            "site authority then intermediate: {chain}"
        );
    }
    assert_ne!(
        first_cert(&chain_a),
        first_cert(&chain_b),
        "one authority issued for two sites"
    );
}

/// The plan says "at site creation": a site made through the API has its
/// key and authority before any device asks for them.
#[tokio::test]
async fn creating_a_site_issues_its_key_and_authority() {
    let api = Api::new().await;
    let session = api.account("owner@example.com", PW).await;
    let (status, body, _) = api
        .post_as(
            "/v1/sites",
            json!({ "name": "Roof", "lat": 1.0, "lon": 2.0, "tz": "UTC", "topology": "hub" }),
            &session,
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = text(&body, "id");
    let dir = api.ca_dir.path().join("sites").join(&id);
    for name in ["command.key", "ca.pem"] {
        assert!(dir.join(name).is_file(), "{name} was not created for {id}");
    }
}
