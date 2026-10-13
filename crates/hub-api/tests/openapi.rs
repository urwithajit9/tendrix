//! The OpenAPI document (CLD-030).
//!
//! The document is what the Home Assistant integration and the app's client
//! are generated from, so a route missing from it is a feature those clients
//! cannot use, and a route in it that does not exist is a client that breaks at
//! runtime. Both are silent failures without a test.

#![allow(clippy::expect_used, clippy::panic)]

use serde_json::Value;
use tendrix_hub_api::auth::Tokens;
use tendrix_hub_api::routes::router_and_doc;
use tendrix_hub_api::ApiState;

async fn doc() -> Value {
    let dir = tempfile::tempdir().expect("tempdir");
    let state = ApiState::for_tests("home-1", &dir.path().join("rings.db"), Tokens::new())
        .await
        .expect("state");
    let (_router, api) = router_and_doc(state);
    serde_json::from_str(&api.to_json().expect("json")).expect("value")
}

#[tokio::test]
async fn the_document_describes_every_endpoint_the_spec_lists() {
    let doc = doc().await;
    let paths = doc["paths"].as_object().expect("paths");
    for wanted in [
        "/local/v1/health",
        "/local/v1/almanac",
        "/local/v1/commands/{id}",
        "/local/v1/sites/{site}",
        "/local/v1/sites/{site}/zones",
        "/local/v1/sites/{site}/zones/{zone}",
        "/local/v1/sites/{site}/zones/{zone}/water",
        "/local/v1/sites/{site}/zones/{zone}/approve",
        "/local/v1/sites/{site}/zones/{zone}/mode",
        "/local/v1/sites/{site}/hold",
        "/local/v1/sites/{site}/away",
        "/local/v1/sites/{site}/safety/reset",
        "/local/v1/sites/{site}/readings",
        "/local/v1/sites/{site}/events",
    ] {
        assert!(
            paths.contains_key(wanted),
            "{wanted} is not in the document; it has {:?}",
            paths.keys().collect::<Vec<_>>()
        );
    }
}

/// Both methods on a shared path must be there. A `routes!` entry that lists
/// only one of them is the easy mistake, and it silently drops the other.
#[tokio::test]
async fn paths_that_take_two_methods_document_both() {
    let doc = doc().await;
    for (path, methods) in [
        ("/local/v1/sites/{site}/hold", vec!["post", "delete"]),
        ("/local/v1/sites/{site}/zones", vec!["get", "post"]),
        (
            "/local/v1/sites/{site}/zones/{zone}",
            vec!["get", "patch", "delete"],
        ),
    ] {
        for method in methods {
            assert!(
                doc["paths"][path].get(method).is_some(),
                "{method} {path} is not documented"
            );
        }
    }
}

/// Every endpoint but `/health` needs a token, and the document has to say so
/// or a generated client will not send one.
#[tokio::test]
async fn every_protected_endpoint_declares_the_bearer_scheme() {
    let doc = doc().await;
    assert!(
        doc["components"]["securitySchemes"]["bearer"].is_object(),
        "the bearer scheme is not declared"
    );
    let paths = doc["paths"].as_object().expect("paths");
    for (path, item) in paths {
        if path.ends_with("/health") {
            continue;
        }
        let operations = item.as_object().expect("path item");
        for (method, op) in operations {
            assert!(
                op.get("security").is_some(),
                "{method} {path} does not declare a security requirement"
            );
        }
    }
}

/// Clients switch between the hub and Canopy by changing the prefix, so the
/// prefix has to be exactly the one the spec gives (HUB-062).
#[tokio::test]
async fn every_path_is_under_the_local_v1_prefix() {
    let doc = doc().await;
    for path in doc["paths"].as_object().expect("paths").keys() {
        assert!(
            path.starts_with(tendrix_hub_api::routes::PREFIX),
            "{path} is outside {}",
            tendrix_hub_api::routes::PREFIX
        );
    }
}
