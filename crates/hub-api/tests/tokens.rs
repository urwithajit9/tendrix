//! Token storage (HUB-061, SEC-002).
//!
//! A token file that leaks must not hand anyone the garden, which is the one
//! property worth a test of its own: what is on disk is not what a client
//! sends.

#![allow(clippy::expect_used, clippy::panic)]

use tendrix_hub_api::auth::Tokens;

#[test]
fn what_is_written_to_disk_is_not_the_token() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("tokens");
    let mut tokens = Tokens::new();
    let issued = tokens.issue();
    tokens.save(&path).expect("save");

    let on_disk = std::fs::read_to_string(&path).expect("read");
    assert!(
        !on_disk.contains(&issued),
        "the token itself was written to {}",
        path.display()
    );
    // And nothing resembling it: no prefix long enough to be worth guessing from.
    assert!(
        !on_disk.contains(issued.get(..12).expect("a long token")),
        "a usable prefix of the token was written to disk"
    );
}

#[test]
fn a_saved_table_still_accepts_its_tokens_after_a_restart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("tokens");
    let mut tokens = Tokens::new();
    let app = tokens.issue();
    let ha = tokens.issue();
    tokens.save(&path).expect("save");

    let restored = Tokens::load(&path).expect("load");
    assert!(
        restored.accepts(&app),
        "the app was signed out by a restart"
    );
    assert!(restored.accepts(&ha), "Home Assistant was signed out");
    assert!(!restored.accepts("something-else"));
    assert_eq!(restored.len(), 2);
}

/// A hub that has never been paired has no tokens — not an error that stops it
/// starting, because then nobody could ever pair it.
#[test]
fn a_hub_that_has_never_been_paired_loads_an_empty_table() {
    let dir = tempfile::tempdir().expect("tempdir");
    let tokens = Tokens::load(&dir.path().join("never-written")).expect("load");
    assert!(tokens.is_empty());
}

/// A truncated or corrupted file must be refused rather than silently read as
/// "no tokens", which would look exactly like a factory reset.
#[test]
fn a_corrupt_token_file_is_an_error_not_an_empty_table() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("tokens");
    std::fs::write(&path, "not a hash\n").expect("write");
    assert!(
        Tokens::load(&path).is_err(),
        "a corrupt token file was read as an empty one"
    );
}

/// No access for anyone outside the hub — but its services share group
/// `tendrix`, and the table has to be readable by whichever of them serves
/// the API.
///
/// Group-readable is safe here and only here: this file holds SHA-256
/// *hashes*, and knowing one does not let you authenticate. Vein's token
/// directory, which holds tokens in the clear, stays owner-only.
#[cfg(unix)]
#[test]
fn the_token_file_is_readable_by_the_hub_and_nobody_else() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("tokens");
    let mut tokens = Tokens::new();
    let _ = tokens.issue();
    tokens.save(&path).expect("save");
    let mode = std::fs::metadata(&path)
        .expect("metadata")
        .permissions()
        .mode();
    assert_eq!(
        mode & 0o007,
        0,
        "others can reach it: mode {:o}",
        mode & 0o777
    );
    assert_ne!(
        mode & 0o040,
        0,
        "the group cannot read it: mode {:o}",
        mode & 0o777
    );
}

/// `trowel pair` runs as root; hub-api runs as `tendrix-api`. A table written
/// by the first and unreadable by the second is a hub where pairing appears
/// to work and every request is then refused — which is exactly what the
/// first real install did.
///
/// So the file takes the group of the directory it lives in, which postinst
/// created owned by the service. Same shape as `tendrix-vein check` leaving
/// root-owned credentials: a root-run command must not leave behind a file
/// the service cannot use.
#[cfg(unix)]
#[test]
fn a_table_written_by_another_user_stays_readable_by_the_services_group() {
    use std::os::unix::fs::MetadataExt as _;

    // The bug only appears when the writer's own group differs from the
    // directory's — root writing into a `tendrix-api:tendrix` directory. A
    // supplementary group of this user stands in for that; without one the
    // file would inherit the right group by accident and the test would
    // pass while proving nothing.
    let primary = nix_getgid();
    let Some(other) = nix_groups().into_iter().find(|g| *g != primary) else {
        eprintln!("skipped: this user has no supplementary group to test with");
        return;
    };

    let dir = tempfile::tempdir().expect("tempdir");
    let api = dir.path().join("api");
    std::fs::create_dir_all(&api).expect("dir");
    std::os::unix::fs::chown(&api, None, Some(other)).expect("chown the directory");

    let path = api.join("api-tokens");
    let mut tokens = Tokens::new();
    let _ = tokens.issue();
    tokens.save(&path).expect("save");

    let file = std::fs::metadata(&path).expect("metadata");
    assert_eq!(
        file.gid(),
        other,
        "the table's group is {} and its directory's is {other} — a \
         root-written table would be unreadable by the service that owns \
         the directory",
        file.gid()
    );
}

/// This process's real group id, without pulling in a libc wrapper for one
/// number: `/proc/self/status` reports it.
fn nix_getgid() -> u32 {
    read_status_field("Gid:").unwrap_or(0)
}

/// Its supplementary groups, likewise.
fn nix_groups() -> Vec<u32> {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines().find_map(|l| l.strip_prefix("Groups:")).map(|v| {
                v.split_whitespace()
                    .filter_map(|g| g.parse().ok())
                    .collect()
            })
        })
        .unwrap_or_default()
}

fn read_status_field(key: &str) -> Option<u32> {
    let text = std::fs::read_to_string("/proc/self/status").ok()?;
    text.lines()
        .find_map(|l| l.strip_prefix(key))
        .and_then(|v| v.split_whitespace().next()?.parse().ok())
}

// ---------------------------------------------------------------------------
// Pairing a running hub (HUB-072)
// ---------------------------------------------------------------------------

/// `trowel pair` writes a token to the table while hub-api is **already
/// running** — the only order the command can be used in, since the API has
/// to be up for anyone to want to pair with it. A table read once at startup
/// therefore makes pairing silently require a restart.
///
/// Found on a real install: the hub came up, `trowel pair` printed a token,
/// and the API refused it.
#[tokio::test]
async fn a_token_paired_after_startup_is_accepted() {
    use axum::body::Body;
    use axum::http::{header, Method, Request, StatusCode};
    use tendrix_hub_api::{router, ApiState};
    use tower::ServiceExt as _;

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("api-tokens");
    // An empty table, as a hub has before anyone pairs with it.
    Tokens::new().save(&path).expect("save");

    let state = ApiState::for_tests_with_token_file("home-1", &dir.path().join("rings.db"), &path)
        .await
        .expect("state");

    // Someone runs `trowel pair`.
    let mut tokens = Tokens::load(&path).expect("load");
    let issued = tokens.issue();
    tokens.save(&path).expect("save");

    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/local/v1/sites/home-1")
                .header(header::AUTHORIZATION, format!("Bearer {issued}"))
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "a token paired while the API was running was refused, so pairing \
         would need a restart (HUB-072)"
    );
}

/// Re-reading on a miss must not become a way to make the hub do disk I/O on
/// demand, and a wrong token is still a wrong token.
#[tokio::test]
async fn a_wrong_token_is_still_refused_after_a_reload() {
    use axum::body::Body;
    use axum::http::{header, Method, Request, StatusCode};
    use tendrix_hub_api::{router, ApiState};
    use tower::ServiceExt as _;

    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("api-tokens");
    let mut tokens = Tokens::new();
    let _good = tokens.issue();
    tokens.save(&path).expect("save");

    let state = ApiState::for_tests_with_token_file("home-1", &dir.path().join("rings.db"), &path)
        .await
        .expect("state");

    for _ in 0..3 {
        let response = router(state.clone())
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/local/v1/sites/home-1")
                    .header(header::AUTHORIZATION, "Bearer not-a-real-token")
                    .body(Body::empty())
                    .expect("request"),
            )
            .await
            .expect("response");
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
}
