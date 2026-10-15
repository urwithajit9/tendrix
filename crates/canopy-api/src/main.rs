//! Canopy's REST API for the app and the Console (spec 07 §7.4).
//!
//! At P3-T01 this serves only `/healthz` and `/metrics`. The API itself is P3-T06, the accounts behind it are P3-T03, and the database it reads is P3-T02.

use tendrix_canopy_common::service;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    service::run(
        "canopy-api",
        env!("CARGO_PKG_VERSION"),
        |config, _metrics| async move {
            tracing::info!(
                admin = %config.admin_addr,
                "no API yet (P3-T06); serving health and metrics only"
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
