//! What the hub does with a command from Canopy (P3-T08, HUB-053, SEC-005).
//!
//! This is the half of HUB-053 that P3-T07 could not finish: a verifier
//! nobody calls refuses nothing. Here something calls it, and decides
//! where what survives is forwarded to.
//!
//! Pure: bytes in, a decision out, no broker and no clock of its own.
//! Pollen's I/O loop hands it what arrived and acts on what it says.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use prost::Message as _;
use tendrix_command::{Signer, WINDOW_S};
use tendrix_genome::v1 as pb;
use tendrix_pollen::downlink::{Downlink, Refused, Routed};

const NOW: u64 = 1_792_000_000;

fn canopy() -> Signer {
    Signer::from_seed(&[42; 32])
}

/// What Canopy puts on `down/cmd`.
fn signed(signer: &Signer, id: &str, not_after: u64) -> Vec<u8> {
    let command = pb::CambiumCommand {
        at: NOW,
        kind: Some(pb::cambium_command::Kind::WaterNow(
            pb::cambium_command::WaterNow {
                zone: Some(pb::ZoneId { value: 1 }),
                duration_s: 120,
            },
        )),
    }
    .encode_to_vec();

    pb::SignedCommand {
        command_id: id.to_owned(),
        command: command.clone(),
        not_after,
        sig: signer.sign(id, &command, not_after).to_vec(),
        target: pb::signed_command::Target::Cambium as i32,
    }
    .encode_to_vec()
}

fn hub() -> Downlink {
    Downlink::new(&canopy().public_key_hex()).expect("the key pinned at enrolment")
}

// --- HUB-053's forwarding ------------------------------------------------

#[test]
fn a_good_command_is_forwarded_to_cambium() {
    let mut hub = hub();
    let raw = signed(&canopy(), "a1", NOW + WINDOW_S);

    let routed = hub.accept(&raw, NOW).expect("a good command");
    assert_eq!(routed.topic, "hub/cambium/cmd");
    assert_eq!(routed.command_id, "a1");
    assert!(!routed.payload.is_empty());
}

/// HUB-053 names two destinations, and clearing a lockout is Heartwood's.
/// Sending it to Cambium would be sending it to something that cannot act
/// on it, and the person would see nothing happen.
#[test]
fn a_safety_reset_goes_to_heartwood_instead() {
    let signer = canopy();
    let mut hub = hub();

    let command = pb::Command {
        at: NOW,
        kind: Some(pb::command::Kind::ResetLockout(pb::ResetLockout {})),
    }
    .encode_to_vec();
    let raw = pb::SignedCommand {
        command_id: "r1".to_owned(),
        command: command.clone(),
        not_after: NOW + WINDOW_S,
        sig: signer.sign("r1", &command, NOW + WINDOW_S).to_vec(),
        target: pb::signed_command::Target::Heartwood as i32,
    }
    .encode_to_vec();

    let routed = hub.accept(&raw, NOW).expect("a good command");
    assert_eq!(routed.topic, "hub/cmd");
}

/// A target this build does not know is refused rather than guessed at.
/// Guessing means a command arriving at the wrong service, and one of the
/// two services here is the one that opens valves.
#[test]
fn an_unknown_target_is_refused_rather_than_guessed() {
    let signer = canopy();
    let mut hub = hub();
    let command = b"whatever".to_vec();
    let raw = pb::SignedCommand {
        command_id: "u1".to_owned(),
        command: command.clone(),
        not_after: NOW + WINDOW_S,
        sig: signer.sign("u1", &command, NOW + WINDOW_S).to_vec(),
        target: 99,
    }
    .encode_to_vec();

    assert_eq!(hub.accept(&raw, NOW), Err(Refused::UnknownTarget));
}

// --- the three refusals P3-T07 could only test in the abstract ----------

#[test]
fn an_unsigned_command_is_refused() {
    let mut hub = hub();
    let command = b"a command".to_vec();
    let raw = pb::SignedCommand {
        command_id: "n1".to_owned(),
        command,
        not_after: NOW + WINDOW_S,
        sig: Vec::new(),
        target: pb::signed_command::Target::Cambium as i32,
    }
    .encode_to_vec();

    assert_eq!(hub.accept(&raw, NOW), Err(Refused::Signature));
}

#[test]
fn a_tampered_command_is_refused() {
    let mut hub = hub();
    let mut raw = signed(&canopy(), "t1", NOW + WINDOW_S);
    // Flip a bit somewhere in the middle: whatever field it lands in is
    // covered by the signature.
    let middle = raw.len() / 2;
    raw[middle] ^= 0x01;

    assert!(
        matches!(
            hub.accept(&raw, NOW),
            Err(Refused::Signature | Refused::Malformed)
        ),
        "a tampered command was accepted"
    );
}

#[test]
fn an_expired_command_is_refused() {
    let mut hub = hub();
    let raw = signed(&canopy(), "e1", NOW + WINDOW_S);
    assert_eq!(hub.accept(&raw, NOW + WINDOW_S + 1), Err(Refused::Expired));
}

#[test]
fn a_command_signed_by_another_key_is_refused() {
    let mut hub = hub();
    let raw = signed(&Signer::from_seed(&[1; 32]), "o1", NOW + WINDOW_S);
    assert_eq!(hub.accept(&raw, NOW), Err(Refused::Signature));
}

/// Correctly signed, valid for a year. The hub's own rule, not Canopy's
/// word for it.
#[test]
fn a_command_valid_for_too_long_is_refused() {
    let mut hub = hub();
    let a_year = NOW + 365 * 24 * 60 * 60;
    let raw = signed(&canopy(), "y1", a_year);
    assert_eq!(hub.accept(&raw, NOW), Err(Refused::WindowTooLong));
}

#[test]
fn bytes_that_are_not_a_command_are_refused_without_panicking() {
    let mut hub = hub();
    for junk in [b"".as_slice(), b"not protobuf", &[0xff; 200]] {
        assert!(
            hub.accept(junk, NOW).is_err(),
            "{junk:?} was accepted as a command"
        );
    }
}

// --- the piece tendrix-command deliberately left to the hub -------------

/// Sixty seconds is the bound the spec chose, but inside it a captured
/// command can be replayed. The verifier cannot stop that — it has no
/// memory — so the hub remembers.
#[test]
fn the_same_command_is_acted_on_once() {
    let mut hub = hub();
    let raw = signed(&canopy(), "d1", NOW + WINDOW_S);

    assert!(hub.accept(&raw, NOW).is_ok());
    assert_eq!(
        hub.accept(&raw, NOW + 1),
        Err(Refused::AlreadySeen),
        "a replayed command was acted on twice"
    );
}

/// The replay memory is written to *after* the signature is checked, and
/// that order is the whole of this test.
///
/// If an unverified message could put an id in the map, anybody able to
/// reach the hub's downlink could block a real command simply by sending
/// its id first — the genuine, correctly signed one would then arrive and
/// be refused as a replay of a forgery.
#[test]
fn an_unsigned_message_cannot_block_the_real_command_that_follows() {
    let mut hub = hub();

    let forged = pb::SignedCommand {
        command_id: "b1".to_owned(),
        command: b"anything".to_vec(),
        not_after: NOW + WINDOW_S,
        sig: vec![0; 64],
        target: pb::signed_command::Target::Cambium as i32,
    }
    .encode_to_vec();
    assert_eq!(hub.accept(&forged, NOW), Err(Refused::Signature));
    assert_eq!(hub.remembered(), 0, "a forgery was remembered");

    let real = signed(&canopy(), "b1", NOW + WINDOW_S);
    assert!(
        hub.accept(&real, NOW).is_ok(),
        "a forgery sent first blocked the genuine command"
    );
}

/// Two different commands are two commands, even arriving together.
#[test]
fn different_commands_are_not_confused_for_each_other() {
    let mut hub = hub();
    assert!(hub
        .accept(&signed(&canopy(), "x1", NOW + WINDOW_S), NOW)
        .is_ok());
    assert!(hub
        .accept(&signed(&canopy(), "x2", NOW + WINDOW_S), NOW)
        .is_ok());
}

/// The memory cannot grow for ever on a device that runs for years. Once
/// an id is past any window it could still be valid in, replaying it is
/// refused by the deadline anyway, so there is nothing left to remember.
#[test]
fn the_memory_of_seen_commands_does_not_grow_without_bound() {
    let mut hub = hub();
    for n in 0_u64..2_000 {
        let at = NOW + n * 10;
        let raw = signed(&canopy(), &format!("m{n}"), at + WINDOW_S);
        assert!(hub.accept(&raw, at).is_ok(), "command {n}");
    }
    assert!(
        hub.remembered() < 100,
        "the hub is remembering {} command ids after 2,000 commands",
        hub.remembered()
    );
}

/// And forgetting must not reopen the replay window. An id dropped while
/// its deadline is still in the future would be accepted a second time.
#[test]
fn an_id_is_not_forgotten_while_it_could_still_be_replayed() {
    let mut hub = hub();
    let raw = signed(&canopy(), "k1", NOW + WINDOW_S);
    assert!(hub.accept(&raw, NOW).is_ok());

    // Plenty of other traffic, but no time has passed.
    for n in 0..500 {
        let other = signed(&canopy(), &format!("f{n}"), NOW + WINDOW_S);
        let _ = hub.accept(&other, NOW);
    }

    assert_eq!(
        hub.accept(&raw, NOW + 1),
        Err(Refused::AlreadySeen),
        "the id was forgotten while the command was still live"
    );
}

/// A refusal has to say which, because the three mean different things to
/// whoever is reading the log: a clock problem, a stale retry, or somebody
/// forging commands.
#[test]
fn every_refusal_has_a_name_for_the_log() {
    for reason in [
        Refused::Signature,
        Refused::Expired,
        Refused::WindowTooLong,
        Refused::AlreadySeen,
        Refused::Malformed,
        Refused::UnknownTarget,
    ] {
        assert!(!reason.as_str().is_empty());
    }
    // And they are distinct, or a counter per reason counts nothing.
    let names: std::collections::BTreeSet<&str> = [
        Refused::Signature,
        Refused::Expired,
        Refused::WindowTooLong,
        Refused::AlreadySeen,
        Refused::Malformed,
        Refused::UnknownTarget,
    ]
    .iter()
    .map(|r| r.as_str())
    .collect();
    assert_eq!(names.len(), 6);
}

/// What Pollen reports back to Canopy (CLD-031). A refused command is
/// still an answer — silence would leave the person's app saying
/// "pending" for ever.
#[test]
fn a_refusal_still_produces_an_outcome_to_report() {
    let routed = Routed {
        command_id: "c1".to_owned(),
        topic: "hub/cambium/cmd",
        payload: vec![1, 2, 3],
    };
    assert_eq!(routed.command_id, "c1");

    let outcome = tendrix_pollen::downlink::outcome("c1", Err(Refused::Expired), NOW);
    assert_eq!(outcome.command_id, "c1");
    assert!(!outcome.ok);
    assert_eq!(outcome.reason.as_deref(), Some("expired"));

    let ok = tendrix_pollen::downlink::outcome("c2", Ok(()), NOW);
    assert!(ok.ok && ok.reason.is_none());
}

// --- closing the row out, even on a refusal (CLD-031) --------------------

/// A refused command still has a row saying "pending" on it, and
/// somebody watching that row deserves the reason.
#[test]
fn the_id_can_be_read_off_a_command_that_was_refused() {
    let raw = signed(&canopy(), "a7", NOW - 1); // expired
    let mut hub = hub();
    assert_eq!(hub.accept(&raw, NOW), Err(Refused::Expired));

    assert_eq!(
        Downlink::command_id(&raw).as_deref(),
        Some("a7"),
        "the outcome has to name the command it is about"
    );
}

/// Including one whose signature is forged. The id is a label on an
/// outcome, never a reason to act — and refusing to report leaves the
/// row pending for ever, which looks like a hub that is offline.
#[test]
fn the_id_can_be_read_off_a_forged_command() {
    let stranger = Signer::from_seed(&[9; 32]);
    let raw = signed(&stranger, "a8", NOW + WINDOW_S);
    let mut hub = hub();
    assert_eq!(hub.accept(&raw, NOW), Err(Refused::Signature));

    assert_eq!(Downlink::command_id(&raw).as_deref(), Some("a8"));
}

/// And a message too broken to parse has none to give, which the
/// caller has to be told rather than handed an empty string.
#[test]
fn bytes_that_are_not_a_command_have_no_id() {
    assert_eq!(Downlink::command_id(b"\xff\xff not a command"), None);
}

#[test]
fn a_command_with_an_empty_id_has_no_id() {
    let raw = signed(&canopy(), "", NOW + WINDOW_S);
    assert_eq!(Downlink::command_id(&raw), None);
}
