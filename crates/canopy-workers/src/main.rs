//! Canopy's background workers (spec 07 §7.1).
//!
//! Today: the downlink (P3-T07), the weather sweep (P3-T09) and push
//! notifications (P3-T10). Daily summaries and the retention sweep later.

use std::time::Duration;

use tendrix_canopy_common::service;
use tendrix_canopy_common::sitekeys::SiteKeys;
use tendrix_canopy_db as db;
use tendrix_canopy_workers::downlink::{self, Broker};
use tendrix_canopy_workers::{push, rotation, weather};
use time::OffsetDateTime;

/// How often to look for commands to send.
///
/// A second, because somebody is standing in their kitchen with a phone
/// waiting for water, and CLD-031 promises a result in five seconds when
/// the hub is online. Polling a mostly-empty table once a second costs
/// one indexed query.
const EVERY: Duration = Duration::from_secs(1);

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    service::run(
        "canopy-workers",
        env!("CARGO_PKG_VERSION"),
        |config, _metrics, readiness| async move {
            let pool = db::connect(config.database_url.expose(), 8).await?;
            db::wait_for_schema(&pool, Duration::from_secs(120)).await?;

            readiness.set({
                let pool = pool.clone();
                move || {
                    let pool = pool.clone();
                    async move { db::ping(&pool).await.map_err(|e| e.to_string()) }
                }
            });

            let ca_dir = std::env::var("CANOPY_CA_DIR").map_err(|_| "CANOPY_CA_DIR is not set")?;
            // The keys `canopy-api` handed each site's hubs at enrolment
            // (CLD-003, P6-T09). Read from the shared CA volume rather than
            // passed through the environment, so there is one copy of each.
            let keys = SiteKeys::new(std::path::Path::new(&ca_dir));
            // The shared key is checked now: a site from before per-site
            // keys signs with it, and finding it missing on the first such
            // command is finding it out in somebody's kitchen.
            let shared = keys.global()?;
            tracing::info!(
                shared_public_key = %shared.public_key_hex(),
                "signing commands with each site's pinned key"
            );

            let broker = Broker::new(
                std::env::var("CANOPY_EMQX_API").map_err(|_| "CANOPY_EMQX_API is not set")?,
                &std::env::var("EMQX_API_USER").map_err(|_| "EMQX_API_USER is not set")?,
                &std::env::var("EMQX_API_SECRET").map_err(|_| "EMQX_API_SECRET is not set")?,
            );

            // One client, reused: Open-Meteo is a courtesy with a
            // fair-use policy, and a fresh TLS handshake per site per
            // hour would be rude as well as slow.
            let http = reqwest::Client::builder()
                .user_agent(concat!("tendrix-canopy/", env!("CARGO_PKG_VERSION")))
                .build()?;
            let mut outlooks = weather::Cache::default();

            // Its own task: a push service that is slow to answer must not
            // hold up a command somebody is waiting for.
            let mut sender = push::Sender::from_env(http.clone())?;
            tokio::spawn({
                let pool = pool.clone();
                async move {
                    let mut tick = tokio::time::interval(EVERY);
                    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                    loop {
                        tick.tick().await;
                        match push::send_due(&pool, &mut sender, OffsetDateTime::now_utc()).await {
                            Ok(0) => {}
                            Ok(n) => tracing::info!(n, "notifications sent"),
                            Err(e) => tracing::error!(error = %e, "the push pass failed"),
                        }
                    }
                }
            });

            let mut tick = tokio::time::interval(EVERY);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut hourly = tokio::time::interval(weather::SWEEP_EVERY);
            // Every minute, not every hour: what happens per site is
            // decided by `Cache::due`, which asks about each one once
            // an hour and about a site nobody has asked about yet
            // immediately. A site created just after an hourly sweep
            // would otherwise have no outlook for most of an hour.
            //
            // `Delay`, not `Burst`: a worker that was asleep must not
            // fire a run of sweeps to catch up. There is nothing to
            // catch up on — only the current forecast matters.
            hourly.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

            loop {
                tokio::select! {
                    _ = tick.tick() => {
                        // Before the send, so a rotation issued now goes
                        // out on this same pass.
                        if let Err(e) = rotation::advance(&pool, &keys, OffsetDateTime::now_utc()).await {
                            tracing::error!(error = %e, "the key-rotation pass failed");
                        }
                        match downlink::send_pending(
                            &pool, &broker, &keys, OffsetDateTime::now_utc(),
                        )
                        .await
                        {
                            Ok(0) => {}
                            Ok(n) => tracing::info!(n, "commands sent"),
                            // A pass that fails is logged and retried on
                            // the next tick. Ending the service would
                            // stop every other job this process runs,
                            // for a database blip that resolves itself.
                            Err(e) => tracing::error!(error = %e, "the downlink pass failed"),
                        }
                    }
                    _ = hourly.tick() => {
                        let now = u64::try_from(OffsetDateTime::now_utc().unix_timestamp())
                            .unwrap_or(0);
                        match weather::sweep(&pool, &broker, &mut outlooks, &http, now).await {
                            Ok(0) => tracing::debug!("no weather changed this hour"),
                            Ok(n) => tracing::info!(n, "outlooks published"),
                            Err(e) => tracing::error!(error = %e, "the weather sweep failed"),
                        }
                    }
                }
            }
        },
    )
    .await?;
    Ok(())
}
