//! Canopy's telemetry ingest (spec 07 §7.1).
//!
//! Serves two things: `/internal/ingest`, which EMQX's rule engine POSTs
//! every `canopy/+/up/#` message to, and the usual `/healthz` and
//! `/metrics`. Neither is published to the host.

use std::error::Error;
use std::net::SocketAddr;

use tendrix_canopy_common::service;
use tendrix_canopy_db as db;
use tendrix_canopy_ingest::ingest::{self, IngestState};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    service::run(
        "canopy-ingest",
        env!("CARGO_PKG_VERSION"),
        |config, metrics, readiness| async move {
            let listen: SocketAddr = std::env::var("CANOPY_INGEST_ADDR")
                .ok()
                .and_then(|a| a.parse().ok())
                .ok_or("CANOPY_INGEST_ADDR is not set to a socket address")?;

            let pool = db::connect(config.database_url.expose(), 8).await?;
            // canopy-api owns the migrations (CLD-007) and all three
            // containers start together, so this one waits rather than
            // crash-looping against tables that do not exist yet.
            db::wait_for_schema(&pool, std::time::Duration::from_secs(120)).await?;

            readiness.set({
                let pool = pool.clone();
                move || {
                    let pool = pool.clone();
                    async move { db::ping(&pool).await.map_err(|e| e.to_string()) }
                }
            });

            let state = IngestState::new(pool, &metrics);
            let listener = tokio::net::TcpListener::bind(listen).await?;
            tracing::info!(%listen, "ingest is listening for what EMQX forwards");
            axum::serve(listener, ingest::router(state))
                .with_graceful_shutdown(tendrix_canopy_common::shutdown_signal())
                .await?;
            Ok::<(), Box<dyn Error + Send + Sync>>(())
        },
    )
    .await?;
    Ok(())
}
