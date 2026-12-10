//! Per-site command keys, end to end without a broker (P6-T09, CLD-003).
//!
//! Canopy's side is the real signing path (`downlink::sign_one`, with the
//! key `SiteKeys` picks for the site); the hub's side is the real
//! `tendrix_pollen::downlink::Downlink`, pinned to what enrolment handed
//! over. Nothing in between is a stand-in.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use serde_json::json;
use tendrix_canopy_common::sitekeys::SiteKeys;
use tendrix_canopy_db::api::PendingCommand;
use tendrix_canopy_workers::{downlink, rotation};
use tendrix_pollen::downlink::{Accepted, Downlink, Refused};
use time::OffsetDateTime;
use uuid::Uuid;

const GLOBAL: &str = "4242424242424242424242424242424242424242424242424242424242424242";

fn store() -> (tempfile::TempDir, SiteKeys) {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("command.key"), GLOBAL).expect("global key");
    let keys = SiteKeys::new(dir.path());
    (dir, keys)
}

fn water(site: Uuid) -> PendingCommand {
    PendingCommand {
        id: Uuid::new_v4(),
        site_id: site,
        body: json!({ "kind": "water", "detail": { "zone": 1, "duration_s": 60 } }),
    }
}

/// Sign a stored command exactly as the downlink would for its site.
fn as_canopy_sends(keys: &SiteKeys, command: &PendingCommand, now: OffsetDateTime) -> Vec<u8> {
    let signer = keys.current(command.site_id).expect("a key for the site");
    let (topic, bytes) = downlink::sign_one(command, &signer, now).expect("encodable");
    assert_eq!(topic, format!("canopy/{}/down/cmd", command.site_id));
    bytes
}

fn secs(now: OffsetDateTime) -> u64 {
    now.unix_timestamp().unsigned_abs()
}

/// P6-T09's first Done-when box. Hosted, two sites are two customers: a
/// command Canopy signed for one garden must be noise to the other's hub,
/// even if it were delivered there.
#[test]
fn two_sites_cannot_verify_each_others_commands() {
    let (_dir, keys) = store();
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    let hub_a_pins = keys.create(a).expect("a").public_key_hex();
    let hub_b_pins = keys.create(b).expect("b").public_key_hex();
    let mut hub_a = Downlink::new(&hub_a_pins).expect("pin a");
    let mut hub_b = Downlink::new(&hub_b_pins).expect("pin b");
    let now = OffsetDateTime::now_utc();

    let for_a = as_canopy_sends(&keys, &water(a), now);
    let for_b = as_canopy_sends(&keys, &water(b), now);

    assert_eq!(
        hub_a.accept(&for_b, secs(now)),
        Err(Refused::Signature),
        "site A's hub obeyed a command signed for site B"
    );
    assert_eq!(
        hub_b.accept(&for_a, secs(now)),
        Err(Refused::Signature),
        "site B's hub obeyed a command signed for site A"
    );
    // And each still obeys its own, or the refusals above prove nothing.
    assert!(matches!(
        hub_a.accept(&for_a, secs(now)),
        Ok(Accepted::Forward(_))
    ));
    assert!(matches!(
        hub_b.accept(&for_b, secs(now)),
        Ok(Accepted::Forward(_))
    ));
}

/// A hub enrolled before P6-T09 pinned the global key, and must keep
/// working: its site has no key of its own, so Canopy signs with the
/// global one.
#[test]
fn a_hub_enrolled_before_per_site_keys_still_obeys_canopy() {
    let (_dir, keys) = store();
    let legacy = Uuid::new_v4();
    let mut hub = Downlink::new(&keys.global().expect("global").public_key_hex()).expect("pin");
    let now = OffsetDateTime::now_utc();

    let raw = as_canopy_sends(&keys, &water(legacy), now);
    assert!(matches!(
        hub.accept(&raw, secs(now)),
        Ok(Accepted::Forward(_))
    ));
}

/// P6-T09's second Done-when box, end to end: Canopy starts a rotation,
/// signs the rotation command with the key the hub has, the hub re-pins,
/// Canopy promotes — and from then on the hub obeys the new key and refuses
/// the old one. Nobody touched the hub.
#[test]
fn a_rotation_moves_a_hub_to_a_new_key_without_touching_it() {
    let (_dir, keys) = store();
    let site = Uuid::new_v4();
    let old = keys.create(site).expect("create");
    let mut hub = Downlink::new(&old.public_key_hex()).expect("pinned at enrolment");
    let now = OffsetDateTime::now_utc();

    let next = keys.begin_rotation(site).expect("begin");
    let rotate = PendingCommand {
        id: Uuid::new_v4(),
        site_id: site,
        body: rotation::body(&next),
    };
    let raw = as_canopy_sends(&keys, &rotate, now);

    let Ok(Accepted::Repin(repin)) = hub.accept(&raw, secs(now)) else {
        panic!("the hub refused Canopy's rotation");
    };
    assert_eq!(repin.command_key, next.public_key_hex());
    hub.repin(&repin.command_key).expect("repin");
    keys.promote(site).expect("promote");

    let after = as_canopy_sends(&keys, &water(site), now);
    assert!(matches!(
        hub.accept(&after, secs(now)),
        Ok(Accepted::Forward(_))
    ));

    // The key the hub moved away from no longer commands it...
    let water_old = water(site);
    let (_, signed_old) = downlink::sign_one(&water_old, &old, now).expect("encodable");
    assert_eq!(hub.accept(&signed_old, secs(now)), Err(Refused::Signature));
    // ...and replaying the rotation itself is refused for the same reason.
    assert_eq!(hub.accept(&raw, secs(now)), Err(Refused::Signature));
}

/// The migration: a legacy site's hub moves from the global key to a key of
/// the site's own, by the same rotation, without a visit.
#[test]
fn a_legacy_hub_is_migrated_to_a_per_site_key_by_rotation() {
    let (_dir, keys) = store();
    let site = Uuid::new_v4();
    let mut hub = Downlink::new(&keys.global().expect("global").public_key_hex()).expect("pin");
    let now = OffsetDateTime::now_utc();

    let next = keys.begin_rotation(site).expect("begin");
    let rotate = PendingCommand {
        id: Uuid::new_v4(),
        site_id: site,
        body: rotation::body(&next),
    };
    let Ok(Accepted::Repin(repin)) = hub.accept(&as_canopy_sends(&keys, &rotate, now), secs(now))
    else {
        panic!("the legacy hub refused the migration");
    };
    hub.repin(&repin.command_key).expect("repin");
    keys.promote(site).expect("promote");

    assert!(keys.has_own(site));
    let other_legacy = Uuid::new_v4();
    assert_eq!(
        hub.accept(
            &as_canopy_sends(&keys, &water(other_legacy), now),
            secs(now)
        ),
        Err(Refused::Signature),
        "a migrated hub still obeys the global key every legacy site shares"
    );
    assert!(matches!(
        hub.accept(&as_canopy_sends(&keys, &water(site), now), secs(now)),
        Ok(Accepted::Forward(_))
    ));
}
