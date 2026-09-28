//! # Vein — the Grove Hub's MQTT broker
//!
//! Vein is Eclipse Mosquitto, configured and supervised by `tendrix-vein`
//! (DEC-023). It is the one hub service that is not pure Rust, and the reason is
//! access control: `rumqttd` has no publish/subscribe authorization hook, so it
//! cannot enforce PRO-030…033, and **SAF-001** depends on that enforcement.
//!
//! What this crate owns is the configuration, not the protocol:
//!
//! * [`acl`] derives the access rules from spec 06 §6.2 and renders them as
//!   Mosquitto ACL files. This is the runtime half of SAF-001.
//! * [`broker`] renders `mosquitto.conf` and the credentials, and supervises the
//!   broker process.

pub mod acl;
pub mod broker;

pub use acl::{Access, Acl, Principal, Service};
pub use broker::{BrokerError, BrokerPaths, Credentials, Listeners};
