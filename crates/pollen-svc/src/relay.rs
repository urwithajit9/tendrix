//! What crosses between the two brokers.
//!
//! Pure: a message in, a decision out. The pumps in `main` do the
//! moving.

use tendrix_genome::v1 as pb;
use tendrix_hub_common::bus::Incoming;
use tendrix_hub_common::Topics;

/// The local topics worth forwarding to Canopy (HUB-051).
///
/// Actions, notifications and safety state — "actions, alarms and
/// notifications immediately" — and each zone's state. **Not readings**: `tendrix-rings`
/// records every one and `tendrix_pollen::replay` walks Rings with a
/// cursor that moves only on a confirmed publish, so Rings is both the
/// complete source and the exactly-once one. Forwarding them here as
/// well would put each reading on the wire twice, because nothing
/// would advance the cursor past the copy that went this way.
#[must_use]
pub fn subscriptions(topics: &Topics) -> Vec<String> {
    vec![
        topics.hub_action(),
        topics.notify(),
        topics.safety_state(),
        topics.any_zone_state(),
        topics.outcome(),
    ]
}

/// One local message as the event Canopy expects, or `None` if it is
/// not one this service forwards.
///
/// A payload that will not decode is dropped rather than guessed at: a
/// hub running against a newer Canopy is the ordinary cause, and half
/// a message is worse than none.
#[must_use]
pub fn event_for_canopy(topics: &Topics, msg: &Incoming) -> Option<pb::CloudEvent> {
    let event = if msg.topic == topics.hub_action() {
        pb::cloud_event::Event::Action(decode::<pb::Action>(&msg.payload)?)
    } else if msg.topic == topics.notify() {
        pb::cloud_event::Event::Notification(decode::<pb::Notification>(&msg.payload)?)
    } else if msg.topic == topics.safety_state() {
        pb::cloud_event::Event::Safety(decode::<pb::SafetyState>(&msg.payload)?)
    } else {
        return None;
    };
    Some(pb::CloudEvent { event: Some(event) })
}

/// What Heartwood or Cambium says became of a command, or `None` if this is
/// not that. Not one of [`event_for_canopy`]'s: it goes up only if the command
/// is still waited for ([`crate::waiting`]).
#[must_use]
pub fn outcome_from(topics: &Topics, msg: &Incoming) -> Option<pb::CommandOutcome> {
    if msg.topic != topics.outcome() {
        return None;
    }
    decode(&msg.payload)
}

/// A zone's state for `up/state` (spec 06 §6.7), or `None` if this is not one.
#[must_use]
pub fn state_for_canopy(topics: &Topics, msg: &Incoming) -> Option<pb::ZoneState> {
    topics.zone_in(&msg.topic)?;
    decode(&msg.payload)
}

/// Whether the upload queue, with `free` of its `size` places left, may take
/// a zone state.
///
/// While the link is down nothing reads that queue. Cambium repeats each
/// zone's state every minute, so one that is turned away costs nothing; an
/// alarm is raised once, and has to find room.
#[must_use]
pub fn room_for_state(free: usize, size: usize) -> bool {
    // More than a quarter of the queue stays free for alarms.
    free > size / 4
}

/// What became of a command Canopy sent (CLD-031).
///
/// The reason travels on a refusal. Canopy shows it to whoever pressed
/// the button, and "it did not work" is not something a person can act
/// on — `expired` is a clock to fix, `signature` is somebody forging
/// commands.
#[must_use]
pub fn outcome(command_id: &str, at: u64, result: Result<(), &str>) -> pb::CloudEvent {
    pb::CloudEvent {
        event: Some(pb::cloud_event::Event::CommandOutcome(pb::CommandOutcome {
            command_id: command_id.to_owned(),
            at,
            ok: result.is_ok(),
            reason: result.err().map(ToOwned::to_owned),
        })),
    }
}

fn decode<M: prost::Message + Default>(payload: &[u8]) -> Option<M> {
    M::decode(payload).ok()
}

/// The full topic for a command `Downlink` accepted.
///
/// `Downlink` routes relative to the site (`hub/cambium/cmd`), because
/// it has no site to route under; every topic on the hub's bus starts
/// with the site's prefix, and Vein's ACL refuses anything else. A
/// refused publish is still acknowledged under MQTT 3.1.1, so getting
/// this wrong looks like success from here.
#[must_use]
pub fn command_topic(topics: &Topics, routed: &str) -> String {
    format!("{}/{routed}", topics.prefix())
}
