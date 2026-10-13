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

#[cfg(unix)]
#[test]
fn the_token_file_is_not_readable_by_other_users() {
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
    assert_eq!(mode & 0o077, 0, "mode is {:o}", mode & 0o777);
}
