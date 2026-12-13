//! Signed commands (P3-T07, CLD-003, SEC-005, HUB-053).
//!
//! The Done-when is three refusals — unsigned, tampered, expired — and a
//! fourth that is not in the list but matters more than any of them: a
//! command whose validity window is longer than the sixty seconds SEC-005
//! allows. The hub has to enforce that window *itself*. If it trusts
//! `not_after` because the signature over it is valid, then a Canopy that
//! has been taken over can mint a command good for a year, and every hub
//! in the field will honour it.
//!
//! That is the difference between "signed by Canopy" and "signed by Canopy
//! and still within the rules", and only the second one is a safety
//! property.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use tendrix_command::{Rejected, Signer, Verifier, MAX_WINDOW_S, WINDOW_S};

const NOW: u64 = 1_792_000_000;

/// `SignedCommand.Target`, as it is on the wire.
const CAMBIUM: i32 = 1;
const HEARTWOOD: i32 = 2;

fn signer() -> Signer {
    Signer::from_seed(&[7; 32])
}

fn a_command() -> (String, Vec<u8>, u64) {
    (
        "9f3a2b10-0000-4000-8000-000000000001".to_owned(),
        b"an encoded CambiumCommand".to_vec(),
        NOW + WINDOW_S,
    )
}

/// The skew allowance has to be an allowance, not a second window. At
/// compile time, because both are constants and a failing build says so
/// sooner than a failing test.
const _: () = assert!(
    MAX_WINDOW_S >= WINDOW_S && MAX_WINDOW_S <= 2 * WINDOW_S,
    "the clock-skew allowance is not a tolerance but a second window"
);

#[test]
fn the_window_is_the_one_the_spec_gives() {
    assert_eq!(WINDOW_S, 60, "SEC-005 and HUB-053 both say sixty seconds");
}

#[test]
fn a_command_canopy_signed_verifies() {
    let signer = signer();
    let (id, command, not_after) = a_command();
    let sig = signer.sign(CAMBIUM, &id, &command, not_after);

    let verifier = Verifier::from_hex(&signer.public_key_hex()).expect("the pinned key");
    let ok = verifier.verify(CAMBIUM, &id, &command, not_after, &sig, NOW);
    assert_eq!(ok, Ok(()), "{ok:?}");
}

// --- the three refusals the Done-when asks for ---------------------------

#[test]
fn an_unsigned_command_is_refused() {
    let verifier = Verifier::from_hex(&signer().public_key_hex()).unwrap();
    let (id, command, not_after) = a_command();

    for sig in [vec![], vec![0; 64], vec![0xff; 64], vec![1; 63]] {
        assert_eq!(
            verifier.verify(CAMBIUM, &id, &command, not_after, &sig, NOW),
            Err(Rejected::Signature),
            "a {}-byte signature was accepted",
            sig.len()
        );
    }
}

/// Every field the signature covers, changed one at a time. A verifier
/// that signs only the payload and not the deadline is the subtle version
/// of this bug, and it is why `not_after` has its own case.
#[test]
fn a_tampered_command_is_refused() {
    let signer = signer();
    let verifier = Verifier::from_hex(&signer.public_key_hex()).unwrap();
    let (id, command, not_after) = a_command();
    let sig = signer.sign(CAMBIUM, &id, &command, not_after);

    let other_id = "9f3a2b10-0000-4000-8000-000000000002";
    assert_eq!(
        verifier.verify(CAMBIUM, other_id, &command, not_after, &sig, NOW),
        Err(Rejected::Signature),
        "the command id was swapped and the signature still passed"
    );

    let mut edited = command.clone();
    edited[0] ^= 0x01;
    assert_eq!(
        verifier.verify(CAMBIUM, &id, &edited, not_after, &sig, NOW),
        Err(Rejected::Signature),
        "one flipped bit in the payload and the signature still passed"
    );

    assert_eq!(
        verifier.verify(CAMBIUM, &id, &command, not_after + 1, &sig, NOW),
        Err(Rejected::Signature),
        "the deadline is not covered by the signature"
    );
}

#[test]
fn a_command_signed_by_another_key_is_refused() {
    let theirs = Signer::from_seed(&[8; 32]);
    let verifier = Verifier::from_hex(&signer().public_key_hex()).unwrap();
    let (id, command, not_after) = a_command();
    let sig = theirs.sign(CAMBIUM, &id, &command, not_after);

    assert_eq!(
        verifier.verify(CAMBIUM, &id, &command, not_after, &sig, NOW),
        Err(Rejected::Signature)
    );
}

#[test]
fn an_expired_command_is_refused() {
    let signer = signer();
    let verifier = Verifier::from_hex(&signer.public_key_hex()).unwrap();
    let (id, command, not_after) = a_command();
    let sig = signer.sign(CAMBIUM, &id, &command, not_after);

    assert_eq!(
        verifier.verify(CAMBIUM, &id, &command, not_after, &sig, not_after - 1),
        Ok(()),
        "a command one second inside its window was refused"
    );
    assert_eq!(
        verifier.verify(CAMBIUM, &id, &command, not_after, &sig, not_after),
        Err(Rejected::Expired),
        "the deadline itself must be past, not the last valid instant"
    );
    assert_eq!(
        verifier.verify(CAMBIUM, &id, &command, not_after, &sig, not_after + 3_600),
        Err(Rejected::Expired)
    );
}

// --- the refusal that is not in the Done-when ----------------------------

/// A command that is *correctly signed* and valid for a year.
///
/// Nothing about the signature is wrong — Canopy really did sign it. The
/// hub refuses it because SEC-005's sixty seconds is a rule about the
/// system, not a field in a message, and a hub that reads the deadline out
/// of the thing it is validating has not enforced anything.
#[test]
fn a_command_valid_for_longer_than_the_spec_allows_is_refused() {
    let signer = signer();
    let verifier = Verifier::from_hex(&signer.public_key_hex()).unwrap();
    let (id, command, _) = a_command();

    let a_year = NOW + 365 * 24 * 60 * 60;
    let sig = signer.sign(CAMBIUM, &id, &command, a_year);
    assert_eq!(
        verifier.verify(CAMBIUM, &id, &command, a_year, &sig, NOW),
        Err(Rejected::WindowTooLong),
        "a compromised Canopy could mint a command that never expires"
    );

    // And the boundary: the nominal window plus the skew allowance is fine.
    let edge = NOW + MAX_WINDOW_S;
    let sig = signer.sign(CAMBIUM, &id, &command, edge);
    assert_eq!(
        verifier.verify(CAMBIUM, &id, &command, edge, &sig, NOW),
        Ok(())
    );

    let over = NOW + MAX_WINDOW_S + 1;
    let sig = signer.sign(CAMBIUM, &id, &command, over);
    assert_eq!(
        verifier.verify(CAMBIUM, &id, &command, over, &sig, NOW),
        Err(Rejected::WindowTooLong)
    );
}

/// The domain separator. Without it, a signature Canopy produced over some
/// other structure that happens to serialise to the same bytes would be a
/// valid command — the classic way two protocols sharing one key eat each
/// other.
#[test]
fn a_signature_over_the_bare_fields_is_not_a_command_signature() {
    use ed25519_dalek::Signer as _;

    let signer = signer();
    let verifier = Verifier::from_hex(&signer.public_key_hex()).unwrap();
    let (id, command, not_after) = a_command();

    // The same encoding, rebuilt here, with everything except the domain
    // prefix — so this isolates the prefix and nothing else.
    //
    // Written out rather than sliced off `signing_input`'s output. Two
    // earlier versions of this test could not fail: the first also dropped
    // the length prefixes, so it was testing those instead, and the second
    // sliced the prefix off whatever `signing_input` returned, so deleting
    // the prefix from the implementation changed the test in lockstep.
    let mut naive = Vec::new();
    naive.extend_from_slice(&CAMBIUM.to_be_bytes());
    naive.extend_from_slice(&(id.len() as u32).to_be_bytes());
    naive.extend_from_slice(id.as_bytes());
    naive.extend_from_slice(&(command.len() as u32).to_be_bytes());
    naive.extend_from_slice(&command);
    naive.extend_from_slice(&not_after.to_be_bytes());

    let raw = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
    let sig = raw.sign(&naive).to_bytes();

    assert_eq!(
        verifier.verify(CAMBIUM, &id, &command, not_after, &sig, NOW),
        Err(Rejected::Signature),
        "a signature over the bare concatenation was accepted as a command"
    );
}

/// Length-prefixing, not concatenation. Without it, `id="ab"`+`cmd="c"` and
/// `id="a"`+`cmd="bc"` sign the same bytes, and a signature for one is a
/// valid signature for the other.
#[test]
fn moving_a_byte_between_fields_changes_the_signature() {
    let signer = signer();
    let verifier = Verifier::from_hex(&signer.public_key_hex()).unwrap();
    let not_after = NOW + WINDOW_S;

    let sig = signer.sign(CAMBIUM, "ab", b"c", not_after);
    assert_eq!(
        verifier.verify(CAMBIUM, "ab", b"c", not_after, &sig, NOW),
        Ok(())
    );
    assert_eq!(
        verifier.verify(CAMBIUM, "a", b"bc", not_after, &sig, NOW),
        Err(Rejected::Signature),
        "the fields are concatenated without lengths, so they run together"
    );
}

#[test]
fn a_key_that_is_not_a_key_is_refused_rather_than_guessed_at() {
    for bad in ["", "zz", &"ab".repeat(16), &"zz".repeat(32)] {
        assert!(
            Verifier::from_hex(bad).is_err(),
            "`{bad}` was accepted as a pinned key"
        );
    }
    assert!(Verifier::from_hex(&signer().public_key_hex()).is_ok());
}

/// Replay inside the window is *not* refused here, and that is deliberate.
/// Sixty seconds is the bound the spec chose; narrowing it to once-only
/// needs somewhere to remember which ids have been seen, which is the
/// hub's state and not this function's. The id is returned so the hub can
/// do it (P3-T08).
#[test]
fn the_same_command_twice_inside_the_window_is_still_valid() {
    let signer = signer();
    let verifier = Verifier::from_hex(&signer.public_key_hex()).unwrap();
    let (id, command, not_after) = a_command();
    let sig = signer.sign(CAMBIUM, &id, &command, not_after);

    assert_eq!(
        verifier.verify(CAMBIUM, &id, &command, not_after, &sig, NOW),
        Ok(())
    );
    assert_eq!(
        verifier.verify(CAMBIUM, &id, &command, not_after, &sig, NOW + 1),
        Ok(()),
        "deduplication is the hub's job, and this is the note that says so"
    );
}

/// Who it is for is signed too: the same bytes are a watering to one service
/// and a lockout reset to another (SEC-005, SAF-021).
#[test]
fn changing_the_target_changes_the_signature() {
    let signer = signer();
    let verifier = Verifier::from_hex(&signer.public_key_hex()).unwrap();
    let (id, command, not_after) = a_command();
    let sig = signer.sign(CAMBIUM, &id, &command, not_after);
    assert_eq!(
        verifier.verify(HEARTWOOD, &id, &command, not_after, &sig, NOW),
        Err(Rejected::Signature)
    );
}
