//! `tendrix-pollen` — the hub's link to Canopy, as a process.
//!
//! Two pumps facing each other. One is `tendrix_pollen::link::Link`,
//! which holds the mTLS session to Canopy's broker; the other is the
//! hub's own broker, which this service reaches and the link cannot.
//! Between them sit the decisions in [`relay`] and
//! `tendrix_pollen::downlink`.
//!
//! None of it touches a valve. A command from Canopy is verified, then
//! published to `hub/cmd` or `hub/cambium/cmd` for Heartwood or Cambium
//! to rule on — SAF-001 is enforced by Vein's ACL, which refuses this
//! service a device topic (HUB-055), and the rule is not restated here
//! because a second copy of it is a second thing to get wrong.

pub mod pin;
pub mod relay;
pub mod waiting;
