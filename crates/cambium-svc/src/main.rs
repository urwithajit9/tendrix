//! `tendrix-cambium` — the rules engine as a process.
//!
//! Decides what should happen and asks Heartwood, which decides whether it is
//! safe. Its heartbeat is load-bearing: Heartwood closes every valve if these
//! stop arriving (SAF-009), so a Cambium that hangs stops watering rather than
//! continuing unsupervised.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::Context as _;
use tendrix_cambium::{Cambium, SiteConfig as CambiumSite};
use tendrix_cambium_svc::quiet::{NotificationQueue, QuietHours};
use tendrix_cambium_svc::service::{Service, HEARTBEAT_S, TICK_S};
use tendrix_cambium_svc::store::Store;
use tendrix_hub_common::bus::{Bus, BusConfig, Qos};
use tendrix_hub_common::clock::{Clock as _, SystemClock};
use tendrix_hub_common::{config, shutdown, telemetry, watchdog, Topics};
use tracing::{error, info, warn};

#[tokio::main]
async fn main() -> ExitCode {
    if let Err(e) = telemetry::init("tendrix-cambium") {
        eprintln!("could not initialise logging: {e}");
    }
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // In the message, not only as a field: `tracing_journald`
            // stores fields separately, so `error = ?e` never reaches
            // `journalctl -u …` and turns up only under `-o json`. The
            // one line a person needs when a hub will not start should
            // not require knowing that.
            error!("cambium-svc failed: {e:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> anyhow::Result<()> {
    let etc = PathBuf::from(std::env::var("TENDRIX_ETC").unwrap_or_else(|_| "/etc/tendrix".into()));
    let var =
        PathBuf::from(std::env::var("TENDRIX_VAR").unwrap_or_else(|_| "/var/lib/tendrix".into()));

    let site = config::load_site(&etc.join("site.toml")).context("loading site.toml")?;
    let topics = Topics::new(&site.site_id).context("site id")?;
    let clock = SystemClock;

    let store = Store::open(&tendrix_hub_common::paths::cambium_db(&var))
        .await
        .context("opening cambium.db")?;
    let zones = store.zones().await.context("loading zones")?;
    let almanac = store.almanac().await.context("loading plant profiles")?;
    if zones.is_empty() {
        warn!("no zones configured yet; nothing will be watered until some are added");
    }

    let cambium = Cambium::new(
        CambiumSite {
            utc_offset_s: site.utc_offset_s,
            ..CambiumSite::default()
        },
        almanac,
        zones,
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
    .context("starting Cambium")?;

    let mut service = Service::new(
        cambium,
        store,
        NotificationQueue::new(QuietHours::default_hours(), site.utc_offset_s),
        topics.clone(),
    );
    service
        .load_switches()
        .await
        .context("restoring hold and away")?;

    let bus = Bus::connect(BusConfig {
        client_id: "cambium".to_owned(),
        host: "127.0.0.1".to_owned(),
        port: tendrix_hub_common::bus::broker_port(),
        keep_alive: Duration::from_secs(10),
        credentials: tendrix_hub_common::bus::broker_credentials("cambium"),
    })
    .await
    .context("connecting to Vein")?;

    let mut inbox = bus
        .subscribe_many(&service.subscriptions(), Qos::AtLeastOnce)
        .await
        .context("subscribing")?;

    watchdog::ready();
    tokio::spawn(watchdog::run());
    info!("Cambium is running");

    let mut tick = tokio::time::interval(Duration::from_secs(TICK_S));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut beat = tokio::time::interval(Duration::from_secs(HEARTBEAT_S));
    beat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            _ = beat.tick() => service.heartbeat(&bus, clock.now()).await,
            _ = tick.tick() => {
                if let Err(e) = service.tick(&bus, clock.now()).await {
                    error!(error = ?e, "tick failed");
                }
            }
            Some(msg) = inbox.recv() => {
                let now = clock.now();
                let was_command = service.receive(&bus, now, &msg).await.unwrap_or_else(|e| {
                    error!(error = ?e, "applying a command failed");
                    true
                });
                if was_command {
                    // Act on it now rather than at the next minute.
                    if let Err(e) = service.tick(&bus, now).await {
                        error!(error = ?e, "tick after a command failed");
                    }
                } else if service.absorb(now, &msg) {
                    // HUB-021: a new soil reading ticks immediately.
                    if let Err(e) = service.tick(&bus, now).await {
                        error!(error = ?e, "tick after a reading failed");
                    }
                }
            }
            () = shutdown::requested() => {
                // Heartwood notices the heartbeats stopping and closes
                // everything within engine_timeout_s (SAF-009). Nothing to undo.
                info!("stopping");
                return Ok(());
            }
        }
    }
}
