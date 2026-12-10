//! Canopy's background workers (spec 07 §7.1).
//!
//! Weather (P3-T09), push notifications (P3-T10), daily summaries and the
//! retention jobs (CLD-020) are still to come. What runs today is the
//! downlink: signing the commands `canopy-api` recorded and putting them
//! on the broker for a hub to act on.

pub mod downlink;
pub mod rotation;
pub mod weather;
