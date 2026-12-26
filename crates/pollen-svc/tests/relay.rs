//! What crosses between the hub's broker and Canopy's (P3-T08b).
//!
//! The service is two pumps facing each other, and this is the part
//! that decides what each one passes on. Kept out of `main` because
//! the interesting cases — a topic nobody should be forwarding, a
//! command that fails its signature, an outcome for a command that was
//! refused — are all answerable without either broker.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use prost::Message as _;
use tendrix_genome::v1 as pb;
use tendrix_hub_common::bus::Incoming;
use tendrix_hub_common::Topics;
use tendrix_pollen_svc::relay::{
    command_topic, event_for_canopy, outcome, outcome_from, room_for_state, state_for_canopy,
    subscriptions,
};

const SITE: &str = "home-1";

fn topics() -> Topics {
    Topics::new(SITE).expect("site id")
}

fn on(topic: String, payload: Vec<u8>) -> Incoming {
    Incoming { topic, payload }
}

// --- what goes up (HUB-051) ----------------------------------------------

#[test]
fn an_action_becomes_a_cloud_event() {
    let t = topics();
    let action = pb::Action {
        at: 100,
        kind: Some(pb::action::Kind::SupplyOn(true)),
    };
    let got = event_for_canopy(&t, &on(t.hub_action(), action.encode_to_vec()))
        .expect("an action is worth uploading");

    assert!(matches!(
        got.event,
        Some(pb::cloud_event::Event::Action(a)) if a.at == 100
    ));
}

#[test]
fn a_notification_becomes_a_cloud_event() {
    let t = topics();
    let note = pb::Notification {
        at: 200,
        kind: Some(pb::notification::Kind::ZoneDry(pb::notification::ZoneDry {
            zone: Some(pb::ZoneId { value: 1 }),
            pct: 12.0,
        })),
    };
    let got = event_for_canopy(&t, &on(t.notify(), note.encode_to_vec()))
        .expect("a notification is worth uploading");

    assert!(matches!(
        got.event,
        Some(pb::cloud_event::Event::Notification(n)) if n.at == 200
    ));
}

#[test]
fn safety_state_becomes_a_cloud_event() {
    let t = topics();
    let state = pb::SafetyState {
        at: 300,
        ..pb::SafetyState::default()
    };
    let got = event_for_canopy(&t, &on(t.safety_state(), state.encode_to_vec()))
        .expect("safety state is worth uploading");

    assert!(matches!(
        got.event,
        Some(pb::cloud_event::Event::Safety(s)) if s.at == 300
    ));
}

/// Readings do not go this way. `tendrix-rings` records every one and
/// the replay walks Rings with a cursor that moves only on a confirmed
/// publish; forwarding them here as well would send each one twice,
/// because nothing would advance the cursor past the copy that went.
#[test]
fn a_device_reading_is_not_forwarded() {
    let t = topics();
    let telemetry = pb::Telemetry {
        at: 400,
        ..pb::Telemetry::default()
    };
    assert!(event_for_canopy(
        &t,
        &on(t.device_telemetry("root-3f9a"), telemetry.encode_to_vec())
    )
    .is_none());
}

#[test]
fn a_topic_this_service_does_not_forward_is_ignored() {
    let t = topics();
    for topic in [
        t.hub_cmd(),
        t.cambium_cmd(),
        t.weather(),
        t.cambium_heartbeat(),
    ] {
        assert!(
            event_for_canopy(&t, &on(topic.clone(), vec![1, 2, 3])).is_none(),
            "{topic} should not be forwarded"
        );
    }
}

/// A payload that will not decode is dropped, not guessed at. A hub
/// running against a newer Canopy is the ordinary cause.
#[test]
fn an_undecodable_payload_is_dropped() {
    let t = topics();
    assert!(event_for_canopy(&t, &on(t.hub_action(), vec![0xff, 0xff, 0xff])).is_none());
}

// --- what comes back (CLD-031) -------------------------------------------

#[test]
fn an_accepted_command_reports_success() {
    let event = outcome("cmd-1", 900, Ok(()));
    let Some(pb::cloud_event::Event::CommandOutcome(o)) = event.event else {
        panic!("expected an outcome");
    };
    assert_eq!(o.command_id, "cmd-1");
    assert_eq!(o.at, 900);
    assert!(o.ok);
    assert_eq!(o.reason, None);
}

/// A refusal has to say which. Canopy shows it to whoever pressed the
/// button, and "it did not work" is not an answer somebody can act on
/// — `expired` is a clock, `signature` is somebody forging commands.
#[test]
fn a_refused_command_reports_why() {
    let event = outcome("cmd-2", 901, Err("signature"));
    let Some(pb::cloud_event::Event::CommandOutcome(o)) = event.event else {
        panic!("expected an outcome");
    };
    assert_eq!(o.command_id, "cmd-2");
    assert!(!o.ok);
    assert_eq!(o.reason.as_deref(), Some("signature"));
}

// --- where an accepted command goes (HUB-053) ----------------------------

/// `Downlink` names the destination relative to the site
/// (`pollen/tests/downlink.rs` pins both). Published as it stands,
/// Vein's ACL refuses it — and MQTT 3.1.1 still acknowledges a refused
/// publish, so the hub reported "done" for a command Cambium never saw.
/// Found by `make canopy-check` running the real service (P3-T07).
#[test]
fn a_command_for_cambium_goes_to_this_sites_cambium_topic() {
    let t = topics();
    assert_eq!(command_topic(&t, "hub/cambium/cmd"), t.cambium_cmd());
}

#[test]
fn a_command_for_heartwood_goes_to_this_sites_command_topic() {
    let t = topics();
    assert_eq!(command_topic(&t, "hub/cmd"), t.hub_cmd());
}

// --- zone state (spec 06 §6.7) --------------------------------------------

/// Cambium publishes it and Canopy reads it; this is what carries it between.
#[test]
fn a_zone_state_is_subscribed_to_and_forwarded() {
    let t = topics();
    assert!(subscriptions(&t).contains(&t.any_zone_state()));

    let state = pb::ZoneState {
        zone: Some(pb::ZoneId { value: 3 }),
        watering_now: true,
        ..pb::ZoneState::default()
    };
    let msg = on(t.zone_state(tendrix_seed::ZoneId(3)), state.encode_to_vec());
    assert_eq!(state_for_canopy(&t, &msg), Some(state));
    assert!(
        event_for_canopy(&t, &msg).is_none(),
        "state is not an event"
    );
}

#[test]
fn only_a_zone_topic_carries_a_zone_state() {
    let t = topics();
    assert!(state_for_canopy(&t, &on(t.safety_state(), Vec::new())).is_none());
}

/// A zone repeats its state every minute; an alarm is raised once. During an
/// outage the queue is not read, so state must leave room for alarms.
#[test]
fn state_never_takes_the_room_alarms_need() {
    assert!(room_for_state(256, 256), "an empty queue takes state");
    assert!(!room_for_state(0, 256), "a full queue has no room");
    assert!(!room_for_state(1, 256), "the last slot is an alarm's");
    assert!(
        !room_for_state(64, 256),
        "a quarter of the queue is the least to keep for alarms"
    );
}

// --- the hub's own answer (CLD-031) ---------------------------------------

#[test]
fn an_outcome_is_subscribed_to_and_read_only_from_its_own_topic() {
    let t = topics();
    assert!(subscriptions(&t).contains(&t.outcome()));
    let o = pb::CommandOutcome {
        command_id: "cmd-1".to_owned(),
        at: 100,
        ok: false,
        reason: Some("daily_limit".to_owned()),
    };
    let on_topic = on(t.outcome(), o.encode_to_vec());
    assert_eq!(outcome_from(&t, &on_topic), Some(o.clone()));
    assert!(event_for_canopy(&t, &on_topic).is_none());
    assert!(outcome_from(&t, &on(t.notify(), o.encode_to_vec())).is_none());
}

/// The id is the envelope's, which the signature covers; one already inside
/// the command does not survive, and the command itself is unchanged.
#[test]
fn a_forwarded_command_carries_the_id_canopy_signed() {
    let command = pb::CambiumCommand {
        at: 7,
        command_id: "not-this-one".to_owned(),
        kind: Some(pb::cambium_command::Kind::Resume(
            pb::cambium_command::Resume {},
        )),
    };
    let sent = tendrix_hub_common::bus::stamp_command(command.encode_to_vec(), "cmd-1");
    assert_eq!(on(String::new(), sent.clone()).command_id(), "cmd-1");
    assert_eq!(
        pb::CambiumCommand::decode(sent.as_slice()),
        Ok(pb::CambiumCommand {
            command_id: "cmd-1".to_owned(),
            ..command
        })
    );
}
