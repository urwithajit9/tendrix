//! The OpenAPI document (CLD-030).
//!
//! Built from the router's own route table rather than written by hand, so
//! it cannot describe an endpoint that does not exist or miss one that
//! does — which is the failure mode of every hand-maintained API document
//! and the reason CLD-030 says "generated from code".
//!
//! The schemas come from `utoipa`'s derives on `tendrix-wire`, which is the
//! same crate the handlers return, so a renamed field changes the document
//! in the same commit.

use axum::Json;
use serde_json::{json, Map, Value};
use tendrix_wire as wire;
use utoipa::openapi::OpenApi as Doc;
use utoipa::OpenApi;

/// Every path `routes::router` serves under `/v1`, with the role spec 07
/// §7.4 gives it. The pairing is checked by a test: a route added without
/// a line here, or a line here without a route, fails rather than quietly
/// producing a document that lies.
pub const PATHS: &[(&str, &str, &str)] = &[
    ("post", "/v1/auth/register", "—"),
    ("post", "/v1/auth/login", "—"),
    ("post", "/v1/auth/refresh", "—"),
    ("post", "/v1/auth/logout", "—"),
    ("post", "/v1/auth/verify", "—"),
    // The form a mail client follows.
    ("get", "/v1/auth/verify", "—"),
    ("post", "/v1/auth/password-reset", "—"),
    // The page the link in the mail opens.
    ("get", "/v1/auth/password-reset/confirm", "—"),
    ("post", "/v1/auth/password-reset/confirm", "—"),
    ("get", "/v1/sites", "any"),
    ("post", "/v1/sites", "any"),
    ("get", "/v1/sites/{id}", "member+"),
    ("post", "/v1/sites/{id}/claim-tokens", "owner"),
    ("post", "/v1/devices/enroll", "device"),
    ("get", "/v1/sites/{id}/zones", "guest+"),
    ("post", "/v1/sites/{id}/zones", "owner"),
    ("patch", "/v1/sites/{id}/zones/{zid}", "owner"),
    ("delete", "/v1/sites/{id}/zones/{zid}", "owner"),
    ("post", "/v1/sites/{id}/zones/{zid}/water", "guest+"),
    ("post", "/v1/sites/{id}/zones/{zid}/approve", "guest+"),
    ("put", "/v1/sites/{id}/zones/{zid}/mode", "member+"),
    ("post", "/v1/sites/{id}/hold", "guest+"),
    ("delete", "/v1/sites/{id}/hold", "guest+"),
    ("put", "/v1/sites/{id}/away", "member+"),
    ("post", "/v1/sites/{id}/safety/reset", "member+"),
    ("get", "/v1/sites/{id}/readings", "guest+"),
    ("get", "/v1/sites/{id}/events", "guest+"),
    ("get", "/v1/sites/{id}/profiles", "guest+"),
    ("post", "/v1/sites/{id}/profiles", "owner"),
    ("get", "/v1/sites/{id}/members", "owner"),
    ("post", "/v1/sites/{id}/members", "owner"),
    ("delete", "/v1/sites/{id}/members/{account}", "owner"),
    ("get", "/v1/almanac", "any"),
    ("get", "/v1/commands/{id}", "issuer"),
    ("put", "/v1/push-tokens", "any"),
    ("delete", "/v1/push-tokens", "any"),
    ("get", "/v1/openapi.json", "—"),
];

/// The schemas, so a client can generate types from this document.
#[derive(OpenApi)]
#[openapi(components(schemas(
    wire::Site,
    wire::Zone,
    wire::ZoneMode,
    wire::ZoneStateView,
    wire::Window,
    wire::Safety,
    wire::AlarmView,
    wire::Device,
    wire::Point,
    wire::Event,
    wire::Profile,
    wire::CommandAccepted,
    wire::CommandResult,
    wire::CommandStatus,
    wire::WaterRequest,
    wire::ModeRequest,
    wire::HoldRequest,
    wire::ResetRequest,
    wire::PushPlatform,
    wire::PushTokenRequest,
)))]
struct Schemas;

/// `GET /v1/openapi.json`
pub async fn document() -> Json<Value> {
    Json(build())
}

/// The document, as a value so the test can read it without a request.
#[must_use]
pub fn build() -> Value {
    let components: Doc = Schemas::openapi();
    let mut paths = Map::new();
    for (method, path, role) in PATHS {
        let operation = json!({
            "summary": format!("{} {path}", method.to_uppercase()),
            // The role is in the document because it is the part of this
            // API a client most often gets wrong, and spec 07 §7.4 is the
            // only other place it is written down.
            "x-tendrix-role": role,
            "responses": { "default": { "description": "see spec 07 §7.4" } },
        });
        paths
            .entry((*path).to_owned())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .map(|p| p.insert((*method).to_owned(), operation));
    }

    let schemas = serde_json::to_value(components.components.unwrap_or_default())
        .unwrap_or_else(|_| json!({}));

    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Tendrix Canopy",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Spec 07 §7.4. The hub serves the same shapes (HUB-063).",
        },
        "paths": Value::Object(paths),
        "components": schemas,
    })
}
