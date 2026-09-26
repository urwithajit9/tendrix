//! # Seed
//!
//! Shared domain logic for Tendrix. Everything else grows from here: the hub
//! services (Cambium, Heartwood), the cloud (Canopy), and — through bindings —
//! the Tendrix app and Console.
//!
//! Seed is deliberately pure: no I/O, no clocks, no threads. Every function takes
//! the current time as an argument, which makes the logic deterministic and easy
//! to test and simulate (see Terrarium).
//!
//! Seed has no external dependencies. Serialization (serde / Genome protobuf)
//! will be added behind feature flags once the message contracts are frozen.
//!
//! Seed is `no_std + alloc` compatible: build with `default-features = false`
//! for firmware (Sprout Solo, DEC-012).

#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

pub mod almanac;
pub mod decide;
pub mod ids;
pub mod msg;
pub mod time;
pub mod zone;

pub use almanac::{Almanac, PlantProfile};
pub use decide::{decide_watering, Decision, HoldReason, WeatherOutlook, ZoneAlert};
pub use ids::{SensorId, ValveId, ZoneId};
pub use msg::{Action, Alarm, CloseReason, Command, CommandSource, RejectReason};
pub use time::{Secs, Ts};
pub use zone::{Mode, MoistureReading, WateringWindow, ZoneConfig, ZoneState};
