//! `trowel pair` (P1-T13, HUB-072).
//!
//! Pairing is how the first token gets onto a hub. Until it runs, hub-api
//! refuses every request — correct, and useless — so this is the command that
//! makes a freshly installed hub usable.
//!
//! The property worth testing is that it writes the table **hub-api actually
//! reads**. Two crates agreeing on a file format by convention is how a hub
//! ends up issuing tokens nobody can use, and the failure would appear during
//! an installation, in someone's garden, with no obvious cause.

#![allow(clippy::expect_used, clippy::panic)]

use tendrix_hub_api::Tokens;
use tendrix_trowel::pair;

#[test]
fn a_paired_token_is_one_hub_api_accepts() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("api-tokens");

    let issued = pair::issue(&path).expect("pair");

    // Read it back exactly as hub-api does at startup.
    let tokens = Tokens::load(&path).expect("hub-api loads the table");
    assert!(
        tokens.accepts(&issued),
        "hub-api would refuse the token trowel just issued"
    );
}

/// Each client pairs separately (HUB-063), so pairing twice must leave two
/// working tokens rather than replacing the first.
#[test]
fn pairing_again_does_not_sign_the_first_client_out() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("api-tokens");

    let app = pair::issue(&path).expect("first");
    let console = pair::issue(&path).expect("second");
    assert_ne!(app, console);

    let tokens = Tokens::load(&path).expect("load");
    assert!(
        tokens.accepts(&app),
        "the app was signed out by a later pairing"
    );
    assert!(tokens.accepts(&console));
    assert_eq!(tokens.len(), 2);
}

/// The token is shown once and never stored in the clear — the same property
/// hub-api's own tests assert, checked here because this is the code that
/// writes the file.
#[test]
fn the_issued_token_is_not_on_disk() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("api-tokens");
    let issued = pair::issue(&path).expect("pair");

    let on_disk = std::fs::read_to_string(&path).expect("read");
    assert!(
        !on_disk.contains(&issued),
        "the token was written in the clear"
    );
    assert!(
        !on_disk.contains(issued.get(..12).expect("a long token")),
        "a usable prefix of the token was written"
    );
}

/// Revoking is the other half: a lost phone has to be removable without
/// re-pairing everything else.
#[test]
fn a_token_can_be_revoked_by_its_fingerprint() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("api-tokens");
    let app = pair::issue(&path).expect("first");
    let console = pair::issue(&path).expect("second");

    let listed = pair::list(&path).expect("list");
    assert_eq!(listed.len(), 2);

    // The fingerprint is what `trowel pair --list` shows: enough to tell two
    // tokens apart, not enough to be one.
    let app_print = pair::fingerprint(&app);
    assert!(
        listed.contains(&app_print),
        "the issued token is not in the listing: {listed:?}"
    );
    assert!(
        app_print.len() < 20 && !app.contains(&app_print),
        "the fingerprint {app_print:?} is derived from the token itself"
    );

    pair::revoke(&path, &app_print).expect("revoke");
    let tokens = Tokens::load(&path).expect("load");
    assert!(!tokens.accepts(&app), "the revoked token still works");
    assert!(
        tokens.accepts(&console),
        "revoking one token removed another"
    );
}

#[test]
fn revoking_something_that_is_not_there_is_an_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("api-tokens");
    let _ = pair::issue(&path).expect("pair");
    assert!(
        pair::revoke(&path, "0000000000").is_err(),
        "revoking an unknown fingerprint reported success"
    );
}

/// Home Assistant and the Console pin the hub's self-signed certificate by
/// its SHA-256 (tendrix-ha `parse_fingerprint`). The one printed at pairing
/// must be of the certificate hub-api actually serves, or the client refuses
/// a hub that is exactly what it should be.
#[test]
fn the_hub_fingerprint_is_of_the_certificate_hub_api_serves() {
    use sha2::{Digest, Sha256};
    use tendrix_hub_api::serve::{load_or_create_identity, CertPaths};

    let dir = tempfile::tempdir().expect("tempdir");
    assert_eq!(
        pair::hub_fingerprint(dir.path()).expect("reads"),
        None,
        "a hub with no certificate yet claimed a fingerprint"
    );

    let (chain, _) = load_or_create_identity(&CertPaths::under(dir.path()), "home-1")
        .expect("hub-api creates its identity");
    let served: String = Sha256::digest(chain[0].as_ref())
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":");

    let printed = pair::hub_fingerprint(dir.path())
        .expect("reads")
        .expect("a fingerprint once the certificate exists");
    assert_eq!(printed, served);
    // The form `openssl x509 -fingerprint -sha256` prints, which every
    // client's parser accepts.
    assert_eq!(printed.len(), 32 * 3 - 1);
}
