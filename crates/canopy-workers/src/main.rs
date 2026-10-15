//! Canopy's background workers (spec 07 §7.1).
//!
//! Weather (P3-T09), push notifications (P3-T10), daily summaries and the retention jobs (CLD-020). At P3-T01 this serves only `/healthz` and `/metrics`.

use tendrix_canopy_common::service;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    service::run(
        "canopy-workers",
        env!("CARGO_PKG_VERSION"),
        |config, _metrics| async move {
            tracing::info!(
                admin = %config.admin_addr,
                "no workers yet (P3-T09, P3-T10); serving health and metrics only"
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
