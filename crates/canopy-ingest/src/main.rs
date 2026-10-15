//! Canopy's telemetry ingest (spec 07 §7.1).
//!
//! Subscribes to `canopy/+/up/#` on EMQX, validates and writes to the database. That is P3-T05; at P3-T01 this serves only `/healthz` and `/metrics`.

use tendrix_canopy_common::service;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    service::run(
        "canopy-ingest",
        env!("CARGO_PKG_VERSION"),
        |config, _metrics| async move {
            tracing::info!(
                admin = %config.admin_addr,
                "no ingest yet (P3-T05); serving health and metrics only"
            );
            // Nothing to do yet, and saying so by staying up is the honest
            // version: the container is healthy, the stack is complete, and
            // the task that gives this service a job replaces this line.
            std::future::pending::<()>().await;
        },
    )
    .await?;
    Ok(())
}
