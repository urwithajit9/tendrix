//! Pollen — the hub's link to Canopy (spec 05 §5, HUB-050…055).
//!
//! Uploads telemetry, actions and state; receives signed commands and
//! forwards them to the services that can act on them; fetches the
//! weather outlook. The hub keeps watering whether or not any of this is
//! working, which is the whole reason Canopy is optional (PRD-021).
//!
//! Three parts, none of which needs a broker to test. [`downlink`] and
//! [`uplink`] are pure — bytes and a clock reading in, a decision out —
//! covering HUB-053, HUB-051's batching and HUB-052's pacing. [`replay`]
//! is not pure and could not be: it owns the promise that a reading
//! reaches Canopy exactly once across a crash, and that promise lives in
//! Rings. The MQTT session that drives all three is next, built on
//! `mqtt-protocol-core` over the workspace's own TLS stack (DEC-027).

pub mod downlink;
pub mod link;
pub mod replay;
pub mod session;
pub mod tls;
pub mod uplink;
pub mod weather;
