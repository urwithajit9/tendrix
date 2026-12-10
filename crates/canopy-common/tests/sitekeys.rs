//! Per-site command keys on disk (CLD-003, P6-T09).
//!
//! One key used to sign every command Canopy ever sent, and every hub
//! pinned it. Hosted, that is a single key whose leak reaches every
//! customer. Now each site has its own, and the one global key is kept
//! only for the hubs that enrolled before this existed.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::os::unix::fs::PermissionsExt as _;

use tendrix_canopy_common::sitekeys::SiteKeys;
use uuid::Uuid;

const GLOBAL: &str = "4242424242424242424242424242424242424242424242424242424242424242";

fn store() -> (tempfile::TempDir, SiteKeys) {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("command.key"), GLOBAL).expect("global key");
    let keys = SiteKeys::new(dir.path());
    (dir, keys)
}

#[test]
fn every_site_gets_a_command_key_of_its_own() {
    let (_dir, keys) = store();
    let a = keys.create(Uuid::new_v4()).expect("site a");
    let b = keys.create(Uuid::new_v4()).expect("site b");
    let global = keys.global().expect("global");

    assert_ne!(a.public_key_hex(), b.public_key_hex());
    assert_ne!(a.public_key_hex(), global.public_key_hex());
    assert_ne!(b.public_key_hex(), global.public_key_hex());
}

#[test]
fn a_site_signs_with_its_own_key_once_it_has_one() {
    let (_dir, keys) = store();
    let site = Uuid::new_v4();
    let own = keys.create(site).expect("create");
    assert!(keys.has_own(site));
    assert_eq!(
        keys.current(site).expect("current").public_key_hex(),
        own.public_key_hex()
    );
}

/// Migration: a site created before P6-T09 has hubs that pinned the global
/// key. It keeps signing with that key until it is rotated, or every one of
/// those hubs would refuse every command.
#[test]
fn a_site_from_before_per_site_keys_keeps_the_global_key() {
    let (_dir, keys) = store();
    let site = Uuid::new_v4();
    assert!(!keys.has_own(site));
    assert_eq!(
        keys.current(site).expect("current").public_key_hex(),
        keys.global().expect("global").public_key_hex()
    );
}

/// Creating is idempotent and never replaces a key: a hub may already have
/// pinned the first one, and a silent replacement is a hub nobody can
/// command again without a visit.
#[test]
fn creating_a_key_twice_keeps_the_first() {
    let (_dir, keys) = store();
    let site = Uuid::new_v4();
    let first = keys.create(site).expect("first");
    let second = keys.create(site).expect("second");
    assert_eq!(first.public_key_hex(), second.public_key_hex());
}

#[test]
fn the_private_halves_are_readable_by_their_owner_alone() {
    let (dir, keys) = store();
    let site = Uuid::new_v4();
    keys.create(site).expect("create");
    keys.begin_rotation(site).expect("rotate");
    for name in ["command.key", "command.next.key"] {
        let path = dir.path().join("sites").join(site.to_string()).join(name);
        let mode = std::fs::metadata(&path).expect(name).permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{name} is {mode:o}");
    }
}

// --- rotation, Canopy's half ---------------------------------------------

/// Until the hub has said it moved, Canopy keeps signing with the key the
/// hub still trusts. Switching first would make every command between the
/// two moments one the hub refuses.
#[test]
fn a_rotation_signs_with_the_current_key_until_it_is_promoted() {
    let (_dir, keys) = store();
    let site = Uuid::new_v4();
    let current = keys.create(site).expect("create");
    let next = keys.begin_rotation(site).expect("begin");

    assert_ne!(current.public_key_hex(), next.public_key_hex());
    assert_eq!(
        keys.current(site).expect("current").public_key_hex(),
        current.public_key_hex()
    );
    assert_eq!(
        keys.next(site).expect("next").map(|s| s.public_key_hex()),
        Some(next.public_key_hex())
    );
    assert_eq!(keys.rotating(), vec![site]);

    keys.promote(site).expect("promote");
    assert_eq!(
        keys.current(site).expect("current").public_key_hex(),
        next.public_key_hex()
    );
    assert!(keys.next(site).expect("next").is_none());
    assert!(keys.rotating().is_empty());
}

/// A second rotation while one is in flight would replace a key a hub may
/// already have moved to.
#[test]
fn a_second_rotation_is_refused_while_one_is_pending() {
    let (_dir, keys) = store();
    let site = Uuid::new_v4();
    keys.create(site).expect("create");
    keys.begin_rotation(site).expect("first");
    assert!(keys.begin_rotation(site).is_err());
}

/// The migration path: a legacy site rotates *from the global key* to a key
/// of its own, and the global key is not touched — the other legacy sites'
/// hubs still pin it.
#[test]
fn a_legacy_site_rotates_from_the_global_key_to_its_own() {
    let (_dir, keys) = store();
    let site = Uuid::new_v4();
    let next = keys.begin_rotation(site).expect("begin");
    assert_eq!(
        keys.current(site).expect("current").public_key_hex(),
        keys.global().expect("global").public_key_hex()
    );
    keys.promote(site).expect("promote");
    assert!(keys.has_own(site));
    assert_eq!(
        keys.current(site).expect("current").public_key_hex(),
        next.public_key_hex()
    );
    assert_eq!(
        keys.global().expect("global still there").public_key_hex(),
        tendrix_command::Signer::from_hex(GLOBAL)
            .expect("hex")
            .public_key_hex()
    );
}

#[test]
fn an_abandoned_rotation_leaves_the_current_key_alone() {
    let (_dir, keys) = store();
    let site = Uuid::new_v4();
    let current = keys.create(site).expect("create");
    keys.begin_rotation(site).expect("begin");
    keys.set_rotation_command(site, Uuid::new_v4())
        .expect("record");
    keys.abandon(site).expect("abandon");
    assert!(keys.next(site).expect("next").is_none());
    assert!(keys.rotation_command(site).is_none());
    assert_eq!(
        keys.current(site).expect("current").public_key_hex(),
        current.public_key_hex()
    );
}

#[test]
fn the_rotation_command_is_remembered_and_cleared_on_promotion() {
    let (_dir, keys) = store();
    let site = Uuid::new_v4();
    keys.create(site).expect("create");
    keys.begin_rotation(site).expect("begin");
    assert!(keys.rotation_command(site).is_none());
    let id = Uuid::new_v4();
    keys.set_rotation_command(site, id).expect("record");
    assert_eq!(keys.rotation_command(site), Some(id));
    keys.promote(site).expect("promote");
    assert!(keys.rotation_command(site).is_none());
}

/// A key file that is present but broken is an error, not "no key": falling
/// back to the global key for a site whose hub pinned its own would sign
/// every command with a key that hub refuses — and hide why.
#[test]
fn a_broken_site_key_is_an_error_rather_than_a_fallback() {
    let (dir, keys) = store();
    let site = Uuid::new_v4();
    keys.create(site).expect("create");
    std::fs::write(
        dir.path()
            .join("sites")
            .join(site.to_string())
            .join("command.key"),
        "garbage",
    )
    .expect("corrupt");
    assert!(keys.current(site).is_err());
}
