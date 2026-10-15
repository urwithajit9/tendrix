//! Canopy's telemetry ingest (spec 07 §7.1).
//!
//! Subscribes to `canopy/+/up/#` on EMQX, validates and writes to the
//! database. That is P3-T05; at P3-T02 it waits for the schema and serves
//! `/healthz` and `/metrics`.

use std::error::Error;

use tendrix_canopy_common::service;
use tendrix_canopy_db as db;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    service::run(
        "canopy-ingest",
        env!("CARGO_PKG_VERSION"),
        |config, _metrics, readiness| async move {
            let pool = db::connect(config.database_url.expose(), 8).await?;
            // canopy-api owns the migrations (CLD-007) and all three
            // containers start together, so this one waits rather than
            // crash-looping against tables that do not exist yet.
            db::wait_for_schema(&pool, std::time::Duration::from_secs(120)).await?;

            // The container's healthcheck asks this. A service holding a
            // pool that no longer connects is not healthy, however well its
            // own event loop is turning.
            readiness.set(move || {
                let pool = pool.clone();
                async move { db::ping(&pool).await.map_err(|e| e.to_string()) }
            });

            // Nothing to do yet; staying up and healthy is the honest
            // version. The task that gives this service a job replaces this.
            std::future::pending::<()>().await;
            Ok::<(), Box<dyn Error + Send + Sync>>(())
        },
    )
    .await?;
    Ok(())
}
