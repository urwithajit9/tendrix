//! Canopy's REST API for the app and the Console (spec 07 §7.4).
//!
//! At P3-T02 it applies the migrations and serves `/healthz` and `/metrics`.
//! The API itself is P3-T06 and the accounts behind it are P3-T03.

use std::error::Error;

use tendrix_canopy_common::service;
use tendrix_canopy_db as db;

/// `canopy-api seed-demo` fills an empty Canopy with something to look at
/// (CLD-008). It is a separate command rather than a flag on startup: a
/// demo site is for a laptop, and a VPS should have to ask for it by name.
const SEED: &str = "seed-demo";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    if std::env::args().nth(1).as_deref() == Some(SEED) {
        tendrix_canopy_common::telemetry::init("canopy-api");
        let config = tendrix_canopy_common::Config::from_env("canopy-api")?;
        let pool = db::connect(config.database_url.expose(), 2).await?;
        db::migrate(&pool).await?;
        let site = db::seed::demo(&pool).await?;
        tracing::info!(%site, "the demo site is ready");
        return Ok(());
    }

    service::run(
        "canopy-api",
        env!("CARGO_PKG_VERSION"),
        |config, _metrics, readiness| async move {
            let pool = db::connect(config.database_url.expose(), 8).await?;
            // CLD-007: the schema is applied here, on every start, by the
            // service that carries it. There is no separate migration step
            // for an owner of a VPS to forget.
            db::migrate(&pool).await?;
            tracing::info!("the schema is up to date");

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
