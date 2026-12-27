//! Canopy's telemetry ingest (spec 07 §7.1).
//!
//! EMQX holds the mTLS connection to each device and its rule engine
//! forwards every `canopy/+/up/#` message here over the Compose network.
//! The decoding is in [`decode`], which is pure; the writing and the
//! counting are in [`ingest`].

pub mod decode;
pub mod ingest;
pub mod push;
