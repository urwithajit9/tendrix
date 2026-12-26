//! Topic building and parsing (P1-T06, spec 06 §6.2).
//!
//! Every topic in the system is built here rather than formatted at each call
//! site. The reason is PRO-030…033: Vein's ACLs are written against these exact
//! strings, so a service that formats its own topic can drift from the ACL that
//! is supposed to constrain it. In particular only Heartwood may publish to
//! `dev/+/cmd` — if that topic were spelled two different ways, the ACL would
//! guard one of them and the other would go through.

// Test-harness helpers: `allow-expect-in-tests` and friends only cover `#[test]`
// functions, not the helpers they call.
#![allow(clippy::expect_used, clippy::panic)]

use tendrix_hub_common::Topics;
use tendrix_seed::ZoneId;

fn topics() -> Topics {
    Topics::new("home-1").expect("a plain site id is valid")
}

#[test]
fn the_prefix_is_the_one_the_spec_gives() {
    assert_eq!(topics().prefix(), "tendrix/home-1");
}

#[test]
fn every_topic_in_the_spec_table_is_built() {
    let t = topics();
    // Device topics.
    assert_eq!(
        t.device_telemetry("root-3f9a"),
        "tendrix/home-1/dev/root-3f9a/telemetry"
    );
    assert_eq!(
        t.device_info("root-3f9a"),
        "tendrix/home-1/dev/root-3f9a/info"
    );
    assert_eq!(
        t.device_cmd("stem-7c21"),
        "tendrix/home-1/dev/stem-7c21/cmd"
    );
    assert_eq!(
        t.device_ack("stem-7c21"),
        "tendrix/home-1/dev/stem-7c21/ack"
    );
    // Hub topics.
    assert_eq!(t.hub_cmd(), "tendrix/home-1/hub/cmd");
    assert_eq!(t.hub_action(), "tendrix/home-1/hub/action");
    assert_eq!(t.outcome(), "tendrix/home-1/hub/outcome");
    assert_eq!(t.cambium_cmd(), "tendrix/home-1/hub/cambium/cmd");
    assert_eq!(
        t.cambium_heartbeat(),
        "tendrix/home-1/hub/cambium/heartbeat"
    );
    assert_eq!(t.zone_state(ZoneId(3)), "tendrix/home-1/hub/zone/3/state");
    assert_eq!(t.notify(), "tendrix/home-1/hub/notify");
    assert_eq!(t.weather(), "tendrix/home-1/hub/weather");
    assert_eq!(t.safety_state(), "tendrix/home-1/hub/safety/state");
}

#[test]
fn subscription_filters_use_single_level_wildcards() {
    let t = topics();
    assert_eq!(
        t.any_device_telemetry(),
        "tendrix/home-1/dev/+/telemetry",
        "spec 06 §6.2: Heartwood and Cambium subscribe dev/+/telemetry"
    );
    assert_eq!(t.any_device_ack(), "tendrix/home-1/dev/+/ack");
    assert_eq!(t.any_device_info(), "tendrix/home-1/dev/+/info");
    assert_eq!(t.any_zone_state(), "tendrix/home-1/hub/zone/+/state");
    // `#` would also match other sites' topics if the prefix were ever wrong,
    // and it matches deeper levels than intended. Single-level only.
    for filter in [
        t.any_device_telemetry(),
        t.any_device_ack(),
        t.any_device_info(),
        t.any_zone_state(),
    ] {
        assert!(
            !filter.contains('#'),
            "{filter} uses a multi-level wildcard"
        );
    }
}

/// The topic a message arrived on is how a service learns which device sent it.
#[test]
fn a_device_id_can_be_read_back_from_its_topic() {
    let t = topics();
    assert_eq!(
        t.device_in(&t.device_telemetry("root-3f9a")),
        Some("root-3f9a")
    );
    assert_eq!(t.device_in(&t.device_ack("stem-7c21")), Some("stem-7c21"));
    assert_eq!(t.device_in(&t.device_info("guard-01")), Some("guard-01"));
}

#[test]
fn a_zone_id_can_be_read_back_from_its_topic() {
    let t = topics();
    assert_eq!(t.zone_in(&t.zone_state(ZoneId(3))), Some(ZoneId(3)));
    assert_eq!(t.zone_in(&t.zone_state(ZoneId(65535))), Some(ZoneId(65535)));
}

/// Parsing must refuse anything that is not ours. A topic from another site, or
/// a zone number that does not fit a `ZoneId`, is not a zone of this site.
#[test]
fn parsing_refuses_foreign_and_malformed_topics() {
    let t = topics();
    assert_eq!(t.device_in("tendrix/other-site/dev/root-1/telemetry"), None);
    assert_eq!(t.device_in("tendrix/home-1/hub/cmd"), None);
    assert_eq!(t.device_in("garbage"), None);
    assert_eq!(t.device_in(""), None);

    assert_eq!(t.zone_in("tendrix/other-site/hub/zone/3/state"), None);
    assert_eq!(t.zone_in("tendrix/home-1/hub/zone//state"), None);
    assert_eq!(t.zone_in("tendrix/home-1/hub/zone/notanumber/state"), None);
    assert_eq!(
        t.zone_in("tendrix/home-1/hub/zone/70000/state"),
        None,
        "70000 does not fit a ZoneId and must not wrap to zone 4464"
    );
}

/// A site id that contained a wildcard or a separator would let one site's
/// topics collide with another's, so it is rejected when the prefix is built.
#[test]
fn an_unsafe_site_id_is_refused() {
    for bad in ["", "home/1", "home+1", "home#1", "home 1"] {
        assert!(
            Topics::new(bad).is_err(),
            "site id {bad:?} should have been refused"
        );
    }
    for good in ["home-1", "home_1", "HOME1", "a", "site.1"] {
        assert!(Topics::new(good).is_ok(), "site id {good:?} should be fine");
    }
}

/// A device id goes straight into a topic, so it gets the same treatment.
#[test]
fn an_unsafe_device_id_is_refused_when_building() {
    let t = topics();
    for bad in ["", "root/1", "root+1", "root#1"] {
        assert!(
            t.try_device_telemetry(bad).is_err(),
            "device id {bad:?} should have been refused"
        );
    }
    assert!(t.try_device_telemetry("root-3f9a").is_ok());
}
