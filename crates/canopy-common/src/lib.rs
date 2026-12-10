//! Shared plumbing for the Canopy services (spec 07, CLD-001, CLD-006).
//!
//! Canopy is three Rust binaries — `canopy-api`, `canopy-ingest` and
//! `canopy-workers` — that run in one Compose stack on one VPS. What they
//! have in common is how they are *operated*: configuration arrives as
//! environment variables, logs go to the container's stderr, and each of them
//! answers `/healthz` so Compose can tell whether it is alive and `/metrics`
//! so a Prometheus can scrape it.
//!
//! That is all this crate is. The three services' actual work lands in
//! P3-T03 and after; keeping the operational surface here means a new Canopy
//! service is health-checked and scrapeable on the day it is created rather
//! than whenever somebody remembers.
//!
//! The counterpart on the hub side is `tendrix-hub-common`, which does the
//! same job for systemd instead of Compose.

pub mod admin;
pub mod config;
pub mod metrics;
pub mod service;
pub mod sitekeys;
pub mod telemetry;

pub use config::{Config, ConfigError};
pub use metrics::Metrics;

/// Resolves when the process is asked to stop.
///
/// Docker sends `SIGTERM` and waits ten seconds before `SIGKILL`, so a
/// service that only handles Ctrl-C is killed on every single deploy — which
/// looks like a crash in the logs and loses whatever was in flight.
pub async fn shutdown_signal() {
    use tokio::signal::unix::{signal, SignalKind};

    let mut terminate = match signal(SignalKind::terminate()) {
        Ok(s) => s,
        Err(e) => {
            tracing::error!(error = %e, "cannot listen for SIGTERM");
            return;
        }
    };
    tokio::select! {
        _ = terminate.recv() => tracing::info!("SIGTERM"),
        r = tokio::signal::ctrl_c() => match r {
            Ok(()) => tracing::info!("interrupted"),
            Err(e) => tracing::error!(error = %e, "cannot listen for Ctrl-C"),
        },
    }
}
