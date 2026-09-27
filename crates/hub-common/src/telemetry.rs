//! Logging setup (`tracing`).
//!
//! Services log to journald under systemd and to stdout when run by hand or in
//! a test. `RUST_LOG` overrides the level.
//!
//! Never log secrets (SEC-008). That is a rule about call sites, not something
//! this module can enforce, but `trowel bundle` redacts on the way out.

use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::EnvFilter;

/// Initialises logging for a service. Call once, early.
///
/// Prefers journald so `journalctl -u tendrix-heartwood` works, and falls back
/// to stdout when there is no journal (a laptop, a container, a test).
///
/// # Errors
/// If a global subscriber was already installed.
pub fn init(service: &str) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));

    match tracing_journald::layer() {
        Ok(journald) => {
            tracing_subscriber::registry()
                .with(filter)
                .with(journald.with_syslog_identifier(service.to_owned()))
                .try_init()?;
        }
        Err(_) => {
            tracing_subscriber::registry()
                .with(filter)
                .with(tracing_subscriber::fmt::layer().with_target(true))
                .try_init()?;
        }
    }
    Ok(())
}
