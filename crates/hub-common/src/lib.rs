//! # hub-common — shared plumbing for the Grove Hub services
//!
//! Everything the hub services need but that is not about watering: reading the
//! configuration, talking to the local broker, logging, the systemd watchdog,
//! shutting down cleanly, and knowing the time.
//!
//! The split matters. `seed`, `heartwood` and `cambium` are pure — no I/O, no
//! clocks, no threads (DEC-004) — which is what makes them testable and lets the
//! same code run on the Sprout Stem. This crate is where the impurity lives, so
//! it stays out of them.
//!
//! Layout, per spec 05:
//!
//! | Path | Contents |
//! |---|---|
//! | `/etc/tendrix/site.toml` | site id, name, location, UTC offset, cloud endpoint |
//! | `/etc/tendrix/heartwood.toml` | safety limits and the valve map |
//! | `/var/lib/tendrix/` | Heartwood state, `cambium.db`, `rings.db`, certificates |

pub mod bus;
pub mod clock;
pub mod config;
pub mod paths;
pub mod radio;
pub mod shutdown;
pub mod telemetry;
pub mod topics;
pub mod watchdog;

pub use bus::{Bus, BusConfig, BusError, Incoming, Qos};
pub use clock::{Clock, FakeClock, SystemClock};
pub use config::{ConfigError, HeartwoodSetup, SiteConfig};
pub use topics::Topics;
