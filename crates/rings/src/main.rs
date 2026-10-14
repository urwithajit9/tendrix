//! `tendrix-rings` — the history service (HUB-040…044).
//!
//! Listens, stores, forgets on a schedule, and writes nothing to the bus. The
//! ACL grants it read access only, so a bug here cannot reach a valve.
//!
//! Losing this service costs the charts and the Garden Report. It does not
//! stop watering — which is the right trade, and the reason it is a separate
//! process rather than part of Cambium.
//!
//! The one way it *is* near the safety path: a hub that never prunes fills its
//! disk, and a full disk stops Heartwood persisting its safety state
//! (HUB-012), which turns the next restart into a `StateLost` lockout. So the
//! retention job is not optional housekeeping, and a failure in it is logged
//! at error rather than shrugged off.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::Context as _;
use tendrix_hub_common::bus::{Bus, BusConfig, Qos};
use tendrix_hub_common::clock::{Clock as _, SystemClock};
use tendrix_hub_common::{config, shutdown, telemetry, watchdog, Topics};
use tendrix_rings::subscriber::{self, Record};
use tendrix_rings::Rings;
use tracing::{error, info, warn};

/// How often the raw rows of a finished hour are summarised. Hourly, so at
/// most one hour of raw data is ever waiting — and running it twice over the
/// same hour is harmless, which is what makes a restarting hub safe here.
const AGGREGATE_EVERY: Duration = Duration::from_secs(60 * 60);

/// How often old rows are removed (HUB-041). Daily is often enough: the
/// retention windows are 7 and 400 days.
const RETAIN_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

#[tokio::main]
async fn main() -> ExitCode {
    if let Err(e) = telemetry::init("tendrix-rings") {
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
            error!("rings failed: {e:#}");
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

    let rings = Rings::open(&tendrix_hub_common::paths::rings_db(&var))
        .await
        .context("opening rings.db")?;

    let bus = Bus::connect(BusConfig {
        client_id: "rings".to_owned(),
        host: "127.0.0.1".to_owned(),
        port: tendrix_hub_common::bus::broker_port(),
        keep_alive: Duration::from_secs(30),
        credentials: tendrix_hub_common::bus::broker_credentials("rings"),
    })
    .await
    .context("connecting to Vein")?;

    let mut inbox = bus
        .subscribe_many(&subscriber::subscriptions(&topics), Qos::AtLeastOnce)
        .await
        .context("subscribing")?;

    watchdog::ready();
    tokio::spawn(watchdog::run());
    info!("Rings is running");

    // Both jobs run once at startup. A hub that was off overnight has an
    // hour's raw rows to summarise and possibly a day's worth to prune, and
    // waiting a full interval to notice would be a day of growth on a disk
    // that Heartwood also needs (HUB-012).
    let mut aggregate = tokio::time::interval(AGGREGATE_EVERY);
    aggregate.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut retain = tokio::time::interval(RETAIN_EVERY);
    retain.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            _ = aggregate.tick() => {
                match rings.aggregate_hourly(clock.now()).await {
                    Ok(0) => {}
                    Ok(n) => info!(hours = n, "summarised"),
                    Err(e) => error!(error = ?e, "hourly aggregation failed"),
                }
            }
            _ = retain.tick() => {
                match rings.apply_retention(clock.now()).await {
                    Ok(r) if r == tendrix_rings::RetentionReport::default() => {}
                    Ok(r) => info!(
                        raw = r.raw_deleted,
                        hourly = r.hourly_deleted,
                        events = r.events_deleted,
                        "pruned"
                    ),
                    // Not a warning: a hub that stops pruning fills its disk,
                    // and a full disk is how a restart becomes a lockout.
                    Err(e) => error!(error = ?e, "retention failed; the disk will grow"),
                }
            }
            Some(msg) = inbox.recv() => {
                for record in subscriber::records_from(&topics, &msg, clock.now()) {
                    store(&rings, record).await;
                }
            }
            () = shutdown::requested() => {
                info!("stopping");
                return Ok(());
            }
        }
    }
}

/// One row. A failure is logged and dropped rather than retried: the next
/// reading is seconds away, and a service that blocked on its database would
/// stop draining the bus — which costs more than one missing point on a chart.
async fn store(rings: &Rings, record: Record) {
    let result = match record {
        Record::Reading(r) => rings.record_reading(r).await,
        Record::Event(e) => rings.record_event(&e).await.map(|_| ()),
    };
    if let Err(e) = result {
        warn!(error = %e, "could not store a row");
    }
}
