//! The OpenAPI document against the router (CLD-030).
//!
//! "Generated from code" is only worth anything if something checks that
//! the code and the document still agree. `utoipa` gives the schemas that
//! guarantee, because they are derived from the structs the handlers
//! return; the *paths* are a list in `openapi.rs`, and a list is exactly
//! the kind of thing that rots.
//!
//! So this reads `routes.rs` and compares. A route added without a line in
//! `PATHS` fails here, and so does a line with no route — which is the
//! failure that matters, because a document describing an endpoint that
//! does not exist sends a client looking for it.

#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::collections::BTreeSet;

use tendrix_canopy_api::openapi;

/// Every `(method, path)` `routes::router` registers, read out of the
/// source. axum has no way to ask a `Router` what it serves, and the
/// alternative — probing each path and watching for a 404 — cannot find a
/// route nobody thought to probe.
fn routed() -> BTreeSet<(String, String)> {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/routes.rs"),
    )
    .expect("routes.rs");

    let mut found = BTreeSet::new();
    // `.route("<path>", get(..).post(..))`, possibly across lines.
    let flat: String = source
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join(" ");

    for piece in flat.split(".route(").skip(1) {
        let Some(path) = piece.split('"').nth(1) else {
            continue;
        };
        // The handlers for this route, up to the next `.route(`.
        let body = piece.split(')').next().unwrap_or_default();
        let tail = &piece[..piece.len().min(400)];
        for method in ["get", "post", "put", "patch", "delete"] {
            let needle = format!("{method}(");
            if tail.contains(&needle) && (body.contains(&needle) || tail.contains(&needle)) {
                found.insert((method.to_owned(), path.to_owned()));
            }
        }
    }
    found
}

fn documented() -> BTreeSet<(String, String)> {
    openapi::PATHS
        .iter()
        .map(|(m, p, _)| ((*m).to_owned(), (*p).to_owned()))
        .collect()
}

#[test]
fn every_route_is_in_the_document() {
    let routed: BTreeSet<_> = routed()
        .into_iter()
        // The endpoints EMQX uses are not part of the public API and are
        // deliberately outside `/v1` (P3-T04).
        .filter(|(_, p)| p.starts_with("/v1"))
        .collect();
    let documented = documented();

    let missing: Vec<_> = routed.difference(&documented).collect();
    assert!(
        missing.is_empty(),
        "these are served and not in the OpenAPI document: {missing:?}"
    );
}

#[test]
fn the_document_describes_nothing_that_is_not_served() {
    let routed = routed();
    let documented = documented();
    let extra: Vec<_> = documented.difference(&routed).collect();
    assert!(
        extra.is_empty(),
        "the document promises these and nothing serves them: {extra:?}"
    );
}

/// Spec 07 §7.4 gives a role for every endpoint, and the document carries
/// it. An endpoint whose role is blank is one nobody decided.
#[test]
fn every_documented_endpoint_names_who_may_call_it() {
    for (method, path, role) in openapi::PATHS {
        assert!(
            !role.trim().is_empty(),
            "{method} {path} has no role in the document"
        );
    }
}

#[test]
fn the_document_is_openapi_3_1_with_the_shared_schemas() {
    let doc = openapi::build();
    assert_eq!(doc["openapi"], serde_json::json!("3.1.0"));

    let schemas = doc["components"]["schemas"]
        .as_object()
        .expect("component schemas");
    for want in ["Site", "Zone", "Point", "CommandAccepted", "Safety"] {
        assert!(
            schemas.contains_key(want),
            "`{want}` is not in the document's schemas; a client cannot \
             generate types for it"
        );
    }
}
