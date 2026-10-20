//! # Trowel — the installer's CLI (spec 05 §5.7)
//!
//! What someone uses while standing in a garden with a laptop: check the hub
//! is alive, pair a phone to it, measure what a zone actually flows, read the
//! logs, and package the lot up when none of that explains the problem.
//!
//! Trowel runs **on** the hub, as the service user, so it reads the hub's own
//! files rather than going through the local API — `pair` is what creates the
//! first API token, so requiring one would be circular.
//!
//! It still actuates nothing. `flow-test` asks Cambium to water a zone exactly
//! as the app does, and Heartwood applies every limit to it (SAF-033). A
//! diagnostic tool that could open a valve directly would be a hole in SAF-001
//! wearing a friendly name.

pub mod bundle;
pub mod enrol;
pub mod flow;
pub mod logs;
pub mod pair;
pub mod status;
