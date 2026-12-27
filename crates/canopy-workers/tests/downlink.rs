//! `canopy-api` stores a command as JSON and the worker reads it back by name.
//! Nothing but these tests ties the two together (HUB-023, APP-041, APP-043).

#![allow(clippy::expect_used, clippy::panic)]

use prost::Message as _;
use serde_json::json;
use tendrix_canopy_db::api::PendingCommand;
use tendrix_canopy_workers::downlink::sign_one;
use tendrix_command::Signer;
use tendrix_genome::v1::{self as pb, cambium_command::Kind};
use tendrix_seed::zone::{Mode, WateringWindow, ZoneConfig, ZoneState};
use tendrix_seed::{Almanac, PlantProfile, ValveId, ZoneId};
use time::OffsetDateTime;
use uuid::Uuid;

/// What the hub would receive for a stored command.
fn received(kind: &str, detail: serde_json::Value) -> Kind {
    let command = PendingCommand {
        id: Uuid::new_v4(),
        site_id: Uuid::new_v4(),
        body: json!({ "kind": kind, "detail": detail }),
    };
    let signer = Signer::from_seed(&[42; 32]);
    let (_, bytes) = sign_one(&command, &signer, OffsetDateTime::UNIX_EPOCH).expect("can be sent");
    let signed = pb::SignedCommand::decode(bytes.as_slice()).expect("signed");
    assert_eq!(signed.target(), pb::signed_command::Target::Cambium);
    pb::CambiumCommand::decode(signed.command.as_slice())
        .expect("a command for Cambium")
        .kind
        .expect("a kind")
}

#[test]
fn a_zone_reaches_the_hub_as_it_was_saved() {
    let mut zone = ZoneConfig::new(ZoneId(3), "Aloe", "aloe_vera", ValveId(2))
        .with_mode(Mode::Auto)
        .outdoor();
    zone.windows = vec![WateringWindow::new(22, 4)];
    zone.pulse_s = 77;
    zone.soak_s = 78;
    zone.max_daily_s = 79;
    zone.stale_after_s = 80;
    zone.rain_skip_mm = 5.5;
    zone.heat_boost_at_c = 33.5;
    zone.heat_boost_pct = 6.5;
    zone.fallback = !zone.fallback;

    let stored = tendrix_wire::Zone::new(&zone, &ZoneState::default(), 0);
    let Kind::SetZoneConfig(got) = received("set_zone_config", json!(stored)) else {
        panic!("another command")
    };
    assert_eq!(ZoneConfig::try_from(got).expect("usable"), zone);
}

#[test]
fn a_profile_reaches_the_hub_as_it_was_saved() {
    let mut basil = Almanac::builtin().get("basil").expect("basil").clone();
    basil.moisture_low = 32.1;

    let stored = tendrix_wire::Profile::from(&basil);
    let Kind::SetProfile(got) = received("set_profile", json!(stored)) else {
        panic!("another command")
    };
    assert_eq!(PlantProfile::from(got), basil);
}
