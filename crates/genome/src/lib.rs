//! # Genome — the Tendrix wire types
//!
//! Generated from `genome/tendrix/v1/*.proto`, the single source of truth for
//! every message between devices, the Grove Hub services, Canopy and the apps
//! (PRO-001). Field numbers are never reused; a breaking change creates
//! `tendrix.v2` (PRO-003).
//!
//! This crate also holds the conversions between the wire types and the Seed
//! domain types. Seed stays proto-free on purpose: it is the one crate the
//! firmware, the simulator and the app bindings all compile, and it must not
//! depend on a code generator.
//!
//! Conversions run in both directions:
//!
//! * **To the wire** — infallible, `From<seed::…> for v1::…`.
//! * **From the wire** — fallible, `TryFrom<v1::…> for seed::…`, because a
//!   decoded message may carry an unknown enum value, a missing required
//!   submessage, or an id too large for the domain type. A malformed message
//!   from the network must produce an error, never a wrong valve number.

#![allow(clippy::doc_markdown)]

pub mod convert;
pub mod v1 {
    //! Generated types for `package tendrix.v1`.
    include!(concat!(env!("OUT_DIR"), "/tendrix.v1.rs"));
}

pub use convert::DecodeError;
