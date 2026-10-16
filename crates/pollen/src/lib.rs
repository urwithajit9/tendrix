//! Pollen — the hub's link to Canopy (spec 05 §5, HUB-050…055).
//!
//! Uploads telemetry, actions and state; receives signed commands and
//! forwards them to the services that can act on them; fetches the
//! weather outlook. The hub keeps watering whether or not any of this is
//! working, which is the whole reason Canopy is optional (PRD-021).
//!
//! What is here today is [`downlink`]: the decision half of HUB-053,
//! pure and testable. The MQTT session that feeds it is next, built on
//! `mqtt-protocol-core` over the workspace's own TLS stack (DEC-027).

pub mod downlink;
