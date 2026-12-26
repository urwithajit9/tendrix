//! # heartwood-svc — the Heartwood process
//!
//! Wraps the `tendrix-heartwood` library in the things a running service needs:
//! events from MQTT, a one-second tick, leased commands to the Stems, and
//! safety state on disk that survives a crash.
//!
//! The library stays pure (DEC-004) and this crate holds the I/O, which is why
//! the two are separate crates rather than one.
//!
//! * [`driver`] — leases, renewals, ACK retries (HUB-005…007). Pure, so the
//!   timing rules are testable without a broker.
//! * [`outcome`] — what a person is told became of their command (CLD-031).
//! * [`state`] — atomic persistence and restore (HUB-012, SAF-010).

pub mod driver;
pub mod outcome;
pub mod reload;
pub mod service;
pub mod state;

pub use driver::{Outgoing, StemDriver};
pub use service::{LocalAlarm, Service, SilentAlarm};
pub use state::{StateError, StateFile};
