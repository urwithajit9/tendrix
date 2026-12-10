//! The command key a hub pins, across restarts (CLD-003, P6-T09).
//!
//! Enrolment writes the key into `canopy.toml`. A rotation from Canopy
//! moves the hub to a new one, and a hub that forgot that at its next
//! restart would go back to obeying the key it rotated away from — and
//! refuse every command signed with the one it was moved to.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use tendrix_pollen_svc::pin;

const ENROLLED: &str = "11111111111111111111111111111111111111111111111111111111111111aa";
const ROTATED: &str = "22222222222222222222222222222222222222222222222222222222222222bb";

#[test]
fn a_hub_that_never_rotated_pins_the_key_it_enrolled_with() {
    let var = tempfile::tempdir().expect("tempdir");
    assert_eq!(pin::pinned(var.path(), ENROLLED).expect("read"), ENROLLED);
}

#[test]
fn a_rotated_key_survives_a_restart() {
    let var = tempfile::tempdir().expect("tempdir");
    pin::persist(var.path(), ROTATED).expect("persist");
    assert_eq!(
        pin::pinned(var.path(), ENROLLED).expect("read"),
        ROTATED,
        "the hub went back to the key it rotated away from"
    );
}

#[test]
fn a_second_rotation_replaces_the_first() {
    let var = tempfile::tempdir().expect("tempdir");
    pin::persist(var.path(), ROTATED).expect("persist");
    pin::persist(var.path(), ENROLLED).expect("persist again");
    assert_eq!(pin::pinned(var.path(), "unused").expect("read"), ENROLLED);
}

/// A pin file that is there but unreadable is an error, not a reason to
/// fall back to the enrolled key: falling back is exactly the rollback a
/// rotation exists to prevent.
#[test]
fn an_unusable_pin_file_is_an_error_rather_than_a_fallback() {
    let var = tempfile::tempdir().expect("tempdir");
    pin::persist(var.path(), ROTATED).expect("persist");
    std::fs::write(
        tendrix_hub_common::paths::pollen_command_key(var.path()),
        "not a key",
    )
    .expect("corrupt it");
    assert!(pin::pinned(var.path(), ENROLLED).is_err());
}
