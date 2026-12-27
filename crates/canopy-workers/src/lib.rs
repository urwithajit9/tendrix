//! Canopy's background workers (spec 07 §7.1).
//!
//! The downlink (P3-T07), the weather sweep (P3-T09) and push notifications
//! (P3-T10). Daily summaries and the retention jobs (CLD-020) are still to
//! come.

pub mod downlink;
pub mod push;
pub mod rotation;
pub mod weather;
