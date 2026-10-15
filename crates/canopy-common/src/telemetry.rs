//! Logging.
//!
//! Containers log to stderr and Docker collects it, so there is no journald
//! here and none of the hub's detection of whether it is talking to one
//! (DEVELOPMENT.md finding 46). `RUST_LOG` chooses the level; the default is
//! `info` for Tendrix's own crates and `warn` for everything else, so a
//! dependency's debug output cannot bury a service's own.

use tracing_subscriber::filter::EnvFilter;

/// Install the global subscriber. Call once, at the top of `main`.
pub fn init(service: &str) {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("warn,tendrix=info,canopy=info"));

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(true)
        .with_writer(std::io::stderr)
        .init();

    tracing::info!(service, version = env!("CARGO_PKG_VERSION"), "starting");
}
