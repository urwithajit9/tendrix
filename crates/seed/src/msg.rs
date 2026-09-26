//! Messages between Cambium (rules) and Heartwood (safety).
//!
//! These types will be generated from the Genome protobuf contracts once the
//! codegen pipeline is in place; the Rust shapes here are the reference.

use crate::ids::{SensorId, ValveId};
use crate::time::{Secs, Ts};

/// Who asked for a command. Heartwood treats all sources the same — safety
/// limits apply to users too — but the source is kept for the audit log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum CommandSource {
    Automation,
    User,
    Schedule,
}

/// A request sent *to* Heartwood. Heartwood decides whether it happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Command {
    OpenValve {
        valve: ValveId,
        duration_s: Secs,
        source: CommandSource,
    },
    CloseValve {
        valve: ValveId,
    },
    /// "Hold" in the app: close everything now.
    CloseAll,
    /// The user confirms a problem is fixed: clears a safety lockout (after
    /// a leak or unexpected flow) and any valve faults (after no-flow alarms).
    ResetLockout,
}

/// Why a valve was closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum CloseReason {
    Completed,
    Requested,
    MaxRunTime,
    DailyLimit,
    Lockout,
    NoFlow,
    TankLow,
    EngineSilent,
    Frost,
    /// The Stem driving this valve stopped answering (its lease closes the
    /// valve physically).
    Unreachable,
    /// Heartwood restarted while the valve was open.
    Restart,
}

/// Why Heartwood refused a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum RejectReason {
    /// A safety lockout is active; the user must reset it.
    Lockout,
    /// Too many valves open at once for the water supply.
    Busy,
    DailyLimit,
    Frost,
    TankLow,
    /// Pump-fed site and no recent tank level reading.
    TankUnknown,
    UnknownValve,
    ZeroDuration,
    AlreadyOpen,
    /// This valve had a no-flow fault; the user must confirm it is fixed.
    ValveFault,
    /// The Stem driving this valve is not answering.
    ValveUnreachable,
    /// Every leak sensor (Guard) of the site is offline: no new watering.
    LeakSensingOffline,
}

/// A safety condition that needs the user's attention.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Alarm {
    /// A leak sensor is wet. Everything is shut off and locked out.
    Leak { sensor: SensorId },
    /// Water is flowing while no valve should be open (stuck valve or burst line).
    UnexpectedFlow { lpm: f32 },
    /// A valve is open but no water is flowing (supply off, clogged filter).
    NoFlow { valve: ValveId },
    /// Tank too low to run the pump safely.
    TankLow { pct: f32 },
    /// Cambium stopped sending heartbeats; watering stopped as a precaution.
    EngineSilent,
    /// Too cold to water safely (lines may freeze).
    Frost { temp_c: f32 },
    /// A Stem stopped answering; the valve is treated as closed.
    StemUnreachable { valve: ValveId },
    /// A leak sensor missed its heartbeats.
    GuardOffline { sensor: SensorId },
    /// Heartwood could not read its saved safety state and started locked
    /// out. The user must check the garden and reset.
    StateLost,
}

impl Alarm {
    /// Alarms that lock out all watering until the user resets them.
    #[must_use]
    pub fn locks_out(&self) -> bool {
        matches!(
            self,
            Alarm::Leak { .. } | Alarm::UnexpectedFlow { .. } | Alarm::StateLost
        )
    }
}

/// What Heartwood actually did. Drivers apply these to hardware; Cambium uses
/// them to keep its view of the garden in sync.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Action {
    /// Turn the water supply on (open the master valve and/or start the pump).
    /// Always emitted before the first zone valve opens.
    SupplyOn,
    /// Turn the water supply off. Always emitted after the last zone valve closes.
    SupplyOff,
    OpenValve {
        valve: ValveId,
        until: Ts,
    },
    CloseValve {
        valve: ValveId,
        reason: CloseReason,
        ran_s: Secs,
    },
    Rejected {
        valve: Option<ValveId>,
        reason: RejectReason,
    },
    Alarm(Alarm),
    LockoutCleared,
}
