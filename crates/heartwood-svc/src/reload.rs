//! Configuration reload on SIGHUP (HUB-010).
//!
//! `heartwood.toml` decides what the hub is physically allowed to do, and it
//! is edited by a person and written by `trowel flow-test`. Re-reading it
//! without a restart is the convenience; the three rules around that are the
//! substance:
//!
//! 1. **Validate first.** A file that parses but says something impossible —
//!    `max_daily_s` below `max_run_s`, a valve on the master's output — must
//!    not replace a working configuration.
//! 2. **Apply only if valid.** A rejected reload changes nothing. A hub
//!    running half a configuration is worse than one ignoring a new file.
//! 3. **Never while a valve is open.** The valve map can change between
//!    versions. Swapping it mid-run would leave Heartwood's idea of what is
//!    open disagreeing with the hardware, which is precisely the condition
//!    SAF-022 (unexpected flow) and SAF-023 (stuck valve) exist to catch — so
//!    the hub would be manufacturing its own alarms. The reload waits.
//!
//! The decision lives here, apart from the signal and from the filesystem, so
//! that it can be tested without either. The service owns the gate and
//! decides when it is quiet enough to ask.

use std::path::Path;

use tendrix_hub_common::config::{self, ConfigError, HeartwoodSetup};

/// Reads `heartwood.toml` and validates it, changing nothing.
///
/// Separate from the gate so a bad file is refused at the moment the signal
/// arrives, while there is a person watching the log, rather than later when
/// the garden happens to go quiet.
///
/// # Errors
/// If the file cannot be read, is not valid TOML, or says something the hub
/// cannot honour. The error names the field.
pub fn read_and_validate(path: &Path) -> Result<HeartwoodSetup, ConfigError> {
    config::load_heartwood(path)
}

/// What the service should do about a pending reload.
#[derive(Debug, PartialEq)]
pub enum Decision {
    /// Nothing is waiting.
    Idle,
    /// A configuration is waiting for the garden to go quiet (rule 3).
    Deferred,
    /// Apply this one now.
    Apply(Box<HeartwoodSetup>),
}

/// Holds a validated configuration until it is safe to apply.
///
/// At most one is ever held: a second SIGHUP replaces the first, so a person
/// who sends the signal, spots a mistake, fixes the file and sends it again
/// gets what the file says now rather than what it said first.
#[derive(Debug, Default)]
pub struct ReloadGate {
    pending: Option<Box<HeartwoodSetup>>,
}

impl ReloadGate {
    /// Queues a configuration that has already been validated.
    ///
    /// Takes a `HeartwoodSetup` rather than a path so that an invalid file
    /// cannot be queued at all — [`read_and_validate`] is the only way to
    /// make one.
    pub fn request(&mut self, setup: HeartwoodSetup) {
        self.pending = Some(Box::new(setup));
    }

    /// Whether a reload is waiting, for the log line that tells a person why
    /// their new configuration has not taken effect yet.
    #[must_use]
    pub fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Asks what to do, given whether the hub is quiet enough.
    ///
    /// `quiescent` is the caller's judgement — no valve open, the supply off,
    /// nothing waiting to be acknowledged. Taking it as an argument rather
    /// than reaching for Heartwood keeps this decidable in a test.
    pub fn poll(&mut self, quiescent: bool) -> Decision {
        match (self.pending.is_some(), quiescent) {
            (false, _) => Decision::Idle,
            (true, false) => Decision::Deferred,
            (true, true) => self.pending.take().map_or(Decision::Idle, Decision::Apply),
        }
    }
}
