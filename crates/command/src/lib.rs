//! Signing and checking the commands Canopy sends a hub
//! (CLD-003, SEC-005, HUB-053, spec 06 §6.7).
//!
//! Canopy signs; the hub — and, on a Sprout site, the Stem itself —
//! checks. Both sides are here so there is one definition of what a
//! signature covers. A signing routine and a verifying routine written
//! separately agree right up until somebody adds a field to one of them.
//!
//! `no_std + alloc`, because the Solo Stem has to run the verifying half
//! on an ESP32-C6 (spec 01's Sprout tier connects to Canopy directly).
//!
//! ## What the hub refuses, and why the last one matters most
//!
//! * **Unsigned or badly signed** — the obvious case.
//! * **Tampered** — every field is covered, including the deadline.
//! * **Expired** — past `not_after`.
//! * **Valid for too long.** A correctly signed command whose window is a
//!   year is refused. SEC-005's sixty seconds is a rule about the system,
//!   not a number in a message: a hub that reads the deadline out of the
//!   thing it is validating has enforced nothing, and a Canopy that has
//!   been taken over could mint commands that never expire. The hub knows
//!   the rule and applies it to what it is handed.
//!
//! Replay *within* the window is not refused here. Sixty seconds is the
//! bound the spec chose; making it once-only needs somewhere to remember
//! which identifiers have been seen, which is the hub's state and not this
//! function's — [`Verifier::verify`] takes the id so the hub can.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use ed25519_dalek::{Signature, Signer as _, SigningKey, Verifier as _, VerifyingKey};

/// SEC-005 and HUB-053: sixty seconds.
pub const WINDOW_S: u64 = 60;

/// The longest window a hub will accept, nominal plus an allowance for two
/// clocks disagreeing. Deliberately close to [`WINDOW_S`]: a generous
/// allowance here is the sixty-second rule quietly becoming a ten-minute
/// one.
pub const MAX_WINDOW_S: u64 = WINDOW_S + 30;

/// Domain separation. Without it a signature Canopy produced over some
/// other structure that happens to serialise to the same bytes would be a
/// valid command — the classic way two protocols sharing one key eat each
/// other.
const DOMAIN: &[u8] = b"tendrix-command-v2\x00";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejected {
    /// Missing, malformed, or not this key's.
    Signature,
    /// `now` is at or past `not_after`.
    Expired,
    /// Correctly signed, but valid for longer than SEC-005 allows.
    WindowTooLong,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadKey;

/// Exactly what gets signed.
///
/// Length-prefixed, not concatenated. Without the lengths,
/// `id = "ab", command = "c"` and `id = "a", command = "bc"` produce the
/// same bytes, and a signature for one is a signature for the other.
///
/// `target` is `SignedCommand.target` as it is on the wire. It decides which
/// service reads `command`, and the same bytes mean different things to
/// different services (DEC-030).
#[must_use]
pub fn signing_input(target: i32, command_id: &str, command: &[u8], not_after: u64) -> Vec<u8> {
    let id = command_id.as_bytes();
    let mut out = Vec::with_capacity(DOMAIN.len() + id.len() + command.len() + 20);
    out.extend_from_slice(DOMAIN);
    out.extend_from_slice(&target.to_be_bytes());
    out.extend_from_slice(&(id.len() as u32).to_be_bytes());
    out.extend_from_slice(id);
    out.extend_from_slice(&(command.len() as u32).to_be_bytes());
    out.extend_from_slice(command);
    out.extend_from_slice(&not_after.to_be_bytes());
    out
}

/// Canopy's half (CLD-003). The private key never leaves `canopy-api`.
#[derive(Clone)]
pub struct Signer {
    key: SigningKey,
}

impl core::fmt::Debug for Signer {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Signer(<redacted>)")
    }
}

impl Signer {
    #[must_use]
    pub fn from_seed(seed: &[u8; 32]) -> Self {
        Self {
            key: SigningKey::from_bytes(seed),
        }
    }

    /// # Errors
    /// If the string is not 64 hexadecimal characters.
    pub fn from_hex(hex: &str) -> Result<Self, BadKey> {
        Ok(Self::from_seed(&seed_from_hex(hex)?))
    }

    /// The half a hub pins at enrolment.
    #[must_use]
    pub fn public_key_hex(&self) -> String {
        hex(&self.key.verifying_key().to_bytes())
    }

    #[must_use]
    pub fn sign(&self, target: i32, command_id: &str, command: &[u8], not_after: u64) -> [u8; 64] {
        self.key
            .sign(&signing_input(target, command_id, command, not_after))
            .to_bytes()
    }

    /// A deadline [`WINDOW_S`] from now, which is what Canopy should use.
    #[must_use]
    pub fn deadline(now: u64) -> u64 {
        now + WINDOW_S
    }
}

/// The hub's half: the pinned public key and the rules.
#[derive(Debug, Clone)]
pub struct Verifier {
    key: VerifyingKey,
}

impl Verifier {
    /// The key as it arrived in the enrolment response.
    ///
    /// # Errors
    /// If the string is not 64 hexadecimal characters, or is not a point
    /// on the curve.
    pub fn from_hex(hex: &str) -> Result<Self, BadKey> {
        let bytes = seed_from_hex(hex)?;
        Ok(Self {
            key: VerifyingKey::from_bytes(&bytes).map_err(|_| BadKey)?,
        })
    }

    /// May the hub act on this?
    ///
    /// The order is deliberate: the window is checked before the
    /// signature, so a command that breaks the rules is refused as such
    /// rather than spending a verification on it — and so the reason in
    /// the log says what was actually wrong.
    ///
    /// # Errors
    /// See [`Rejected`].
    pub fn verify(
        &self,
        target: i32,
        command_id: &str,
        command: &[u8],
        not_after: u64,
        sig: &[u8],
        now: u64,
    ) -> Result<(), Rejected> {
        if now >= not_after {
            return Err(Rejected::Expired);
        }
        if not_after - now > MAX_WINDOW_S {
            return Err(Rejected::WindowTooLong);
        }

        let sig: [u8; 64] = sig.try_into().map_err(|_| Rejected::Signature)?;
        self.key
            .verify(
                &signing_input(target, command_id, command, not_after),
                &Signature::from_bytes(&sig),
            )
            .map_err(|_| Rejected::Signature)
    }
}

fn seed_from_hex(s: &str) -> Result<[u8; 32], BadKey> {
    let s = s.trim();
    let (pairs, rest) = s.as_bytes().as_chunks::<2>();
    if s.len() != 64 || !rest.is_empty() {
        return Err(BadKey);
    }
    let mut out = [0_u8; 32];
    for (slot, pair) in out.iter_mut().zip(pairs) {
        let pair = core::str::from_utf8(pair).map_err(|_| BadKey)?;
        *slot = u8::from_str_radix(pair, 16).map_err(|_| BadKey)?;
    }
    Ok(out)
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}
