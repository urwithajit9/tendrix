//! What the hub does with a command from Canopy (HUB-053, SEC-005).
//!
//! `tendrix-command` answers "is this signature good and is it still in
//! date". This answers the question after it: *should the hub act on this,
//! and where does it go?* The difference is memory — the two things this
//! adds are both about what has been seen before.
//!
//! Pure on purpose: bytes and a clock reading in, a decision out. Pollen's
//! I/O loop hands it what arrived on `down/cmd` and publishes what it
//! says. Every awkward case — a replay, a command from the future, a
//! target this build does not know — is a few lines of a test rather than
//! a broker and a packet filter.

use std::collections::BTreeMap;

use prost::Message as _;
use tendrix_command::{Rejected, Verifier, MAX_WINDOW_S};
use tendrix_genome::v1 as pb;

/// Where a command is forwarded (HUB-053 names both).
const CAMBIUM: &str = "hub/cambium/cmd";
const HEARTWOOD: &str = "hub/cmd";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// Not signed by the key this hub pinned at enrolment.
    Signature,
    /// Past its deadline.
    Expired,
    /// Correctly signed, but valid for longer than SEC-005 allows.
    WindowTooLong,
    /// Already acted on. Inside the sixty-second window a captured
    /// command can be presented again, and the deadline alone does not
    /// stop that.
    AlreadySeen,
    /// Not a `SignedCommand`.
    Malformed,
    /// Signed and in date, but addressed to a service this build does not
    /// know. Refused rather than guessed at: one of the two it *does*
    /// know is the thing that opens valves.
    UnknownTarget,
}

impl Refused {
    /// A stable name, so a log line and a counter can say which.
    ///
    /// The three that look alike mean very different things to whoever
    /// reads them: `expired` is usually a clock or a slow link,
    /// `already_seen` is a retry, and `signature` is somebody forging
    /// commands.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Signature => "signature",
            Self::Expired => "expired",
            Self::WindowTooLong => "window_too_long",
            Self::AlreadySeen => "already_seen",
            Self::Malformed => "malformed",
            Self::UnknownTarget => "unknown_target",
        }
    }
}

impl From<Rejected> for Refused {
    fn from(r: Rejected) -> Self {
        match r {
            Rejected::Signature => Self::Signature,
            Rejected::Expired => Self::Expired,
            Rejected::WindowTooLong => Self::WindowTooLong,
        }
    }
}

/// A command that survived, and where it goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Routed {
    pub command_id: String,
    pub topic: &'static str,
    /// The inner command, as the local service expects it — the envelope
    /// is Canopy's business and does not travel onto the hub's bus.
    pub payload: Vec<u8>,
}

/// Canopy asks the hub to pin a new command key (CLD-003, P6-T09).
///
/// Signed by the key the hub pins now, so the rotation needs no visit; and
/// the hub is moved only by the key it trusts, so nobody else can choose
/// its next one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repin {
    pub command_id: String,
    /// Ed25519 public key, 64 hexadecimal characters.
    pub command_key: String,
}

/// What an accepted command asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Accepted {
    /// Publish it for Cambium or Heartwood.
    Forward(Routed),
    /// Pollen's own: persist the new key, then [`Downlink::repin`].
    Repin(Repin),
}

/// The hub's side of the downlink.
#[derive(Debug)]
pub struct Downlink {
    verifier: Verifier,
    /// Command ids already acted on, with the deadline each was valid
    /// until. Keyed by id so a replay is a lookup; the deadline is what
    /// lets an entry be dropped.
    seen: BTreeMap<String, u64>,
}

impl Downlink {
    /// The id on a message, without judging anything else about it.
    ///
    /// A refusal still has a row to close out (CLD-031): Canopy is
    /// showing somebody a command that says "pending", and "refused:
    /// expired" is the answer they need. Only a message too malformed
    /// to parse has no id to report against, which is why this is an
    /// `Option` and not a `String`.
    ///
    /// Nothing here is trusted. The id is used as a label on an
    /// outcome and never as a reason to act.
    #[must_use]
    pub fn command_id(raw: &[u8]) -> Option<String> {
        let signed = pb::SignedCommand::decode(raw).ok()?;
        (!signed.command_id.is_empty()).then_some(signed.command_id)
    }

    /// # Errors
    /// If the pinned key is not 64 hexadecimal characters of a point on
    /// the curve.
    pub fn new(canopy_public_key_hex: &str) -> Result<Self, tendrix_command::BadKey> {
        Ok(Self {
            verifier: Verifier::from_hex(canopy_public_key_hex)?,
            seen: BTreeMap::new(),
        })
    }

    /// How many ids are being remembered. For the test that says the
    /// memory is bounded.
    #[must_use]
    pub fn remembered(&self) -> usize {
        self.seen.len()
    }

    /// Check a message from `down/cmd` and say where it goes.
    ///
    /// # Errors
    /// See [`Refused`]. A refusal is still an answer: Pollen reports it to
    /// Canopy, because silence leaves the person's app saying "pending"
    /// for ever.
    pub fn accept(&mut self, raw: &[u8], now: u64) -> Result<Accepted, Refused> {
        let signed = pb::SignedCommand::decode(raw).map_err(|_| Refused::Malformed)?;
        if signed.command_id.is_empty() || signed.command.is_empty() {
            return Err(Refused::Malformed);
        }

        self.verifier
            .verify(
                signed.target,
                &signed.command_id,
                &signed.command,
                signed.not_after,
                &signed.sig,
                now,
            )
            .map_err(Refused::from)?;

        // Only after the signature: an unsigned message must not be able
        // to put an entry in this map, or anybody who can reach the
        // broker could block a real command by sending its id first.
        self.forget_what_cannot_be_replayed(now);
        if self.seen.contains_key(&signed.command_id) {
            return Err(Refused::AlreadySeen);
        }

        let topic = match signed.target() {
            pb::signed_command::Target::Cambium => CAMBIUM,
            pb::signed_command::Target::Heartwood => HEARTWOOD,
            pb::signed_command::Target::Pollen => {
                let command_key = new_key(&signed.command)?;
                self.seen
                    .insert(signed.command_id.clone(), signed.not_after);
                return Ok(Accepted::Repin(Repin {
                    command_id: signed.command_id,
                    command_key,
                }));
            }
            pb::signed_command::Target::Unspecified => return Err(Refused::UnknownTarget),
        };

        self.seen
            .insert(signed.command_id.clone(), signed.not_after);
        Ok(Accepted::Forward(Routed {
            command_id: signed.command_id,
            topic,
            payload: signed.command,
        }))
    }

    /// Trust `command_key` from now on, and nothing else (P6-T09).
    ///
    /// Called by the service once it has written the key down — never by
    /// [`Downlink::accept`] itself, so a rotation the hub could not persist
    /// does not leave it obeying a key it forgets at the next restart.
    ///
    /// # Errors
    /// If the key is not 64 hexadecimal characters of a point on the curve.
    pub fn repin(&mut self, command_key: &str) -> Result<(), tendrix_command::BadKey> {
        self.verifier = Verifier::from_hex(command_key)?;
        Ok(())
    }
}

/// The key a `RotateCommandKey` names, as hex, if it is one.
fn new_key(command: &[u8]) -> Result<String, Refused> {
    let rotate = pb::RotateCommandKey::decode(command).map_err(|_| Refused::Malformed)?;
    if rotate.public_key.len() != 32 {
        return Err(Refused::Malformed);
    }
    let hex: String = rotate
        .public_key
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    // Not every 32 bytes is a point on the curve. Re-pinning to one that is
    // not would leave the hub obeying nothing.
    Verifier::from_hex(&hex).map_err(|_| Refused::Malformed)?;
    Ok(hex)
}

impl Downlink {
    /// Drop ids whose commands could no longer be replayed anyway.
    ///
    /// The deadline is what makes this safe: once `not_after` has passed,
    /// a second presentation is refused by [`Refused::Expired`] without
    /// needing to be remembered. An entry is kept until then — and a
    /// little beyond, by the skew allowance the verifier itself uses — so
    /// forgetting can never reopen the window.
    fn forget_what_cannot_be_replayed(&mut self, now: u64) {
        self.seen
            .retain(|_, not_after| *not_after + MAX_WINDOW_S > now);
    }
}

/// What Pollen tells Canopy became of a command (CLD-031).
#[must_use]
pub fn outcome(command_id: &str, result: Result<(), Refused>, at: u64) -> pb::CommandOutcome {
    pb::CommandOutcome {
        command_id: command_id.to_owned(),
        at,
        ok: result.is_ok(),
        reason: result.err().map(|r| r.as_str().to_owned()),
    }
}
