//! `tendrix-hub-api` — the local REST API as a process.
//!
//! Serves HTTPS on `:8443`, advertises itself over mDNS, and keeps a view of
//! the garden by listening to the bus (HUB-060…063).
//!
//! It is the one hub service a stranger's device can reach, so its posture is
//! the conservative one: it actuates nothing, it writes only the two topics the
//! ACL allows it (`vein::acl`), and it refuses every request without a token.
//! Losing it costs the app its local path and nothing else — watering carries
//! on without it (PRD-021).

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use tendrix_cambium_svc::Store;
use tendrix_hub_api::serve::{advertise, load_or_create_identity, serve_tls, CertPaths};
use tendrix_hub_api::{routes, ApiState, Outbox, SiteIdentity, Tokens, DEFAULT_PORT};
use tendrix_hub_common::bus::{Bus, BusConfig, Qos};
use tendrix_hub_common::{config, shutdown, telemetry, watchdog, SystemClock, Topics};
use tendrix_rings::Rings;
use tracing::{error, info, warn};

#[tokio::main]
async fn main() -> ExitCode {
    if let Err(e) = telemetry::init("tendrix-hub-api") {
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
            error!("hub-api failed: {e:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> anyhow::Result<()> {
    // rustls needs a process-wide crypto provider before any configuration is
    // built. Installing it here, once, rather than relying on a feature-gated
    // default that a later dependency change could remove.
    rustls::crypto::ring::default_provider()
        .install_default()
        .map_err(|_| anyhow::anyhow!("a rustls crypto provider is already installed"))?;

    let etc = PathBuf::from(std::env::var("TENDRIX_ETC").unwrap_or_else(|_| "/etc/tendrix".into()));
    let var =
        PathBuf::from(std::env::var("TENDRIX_VAR").unwrap_or_else(|_| "/var/lib/tendrix".into()));

    let site = config::load_site(&etc.join("site.toml")).context("loading site.toml")?;
    let topics = Topics::new(&site.site_id).context("site id")?;

    let tokens_path = tendrix_hub_common::paths::api_tokens(&var);
    let tokens =
        Tokens::load(&tokens_path).with_context(|| format!("reading {}", tokens_path.display()))?;
    if tokens.is_empty() {
        // Not an error. A hub that refused to start unpaired could never be
        // paired — `trowel pair` (HUB-070) writes the first token.
        warn!(
            path = %tokens_path.display(),
            "no API tokens yet; every request will be refused until this hub is paired"
        );
    }

    let store = Store::open(&tendrix_hub_common::paths::cambium_db(&var))
        .await
        .context("opening cambium.db")?;
    let rings = Rings::open(&tendrix_hub_common::paths::rings_db(&var))
        .await
        .context("opening rings.db")?;

    let (outbox, mut outbox_rx) = Outbox::new();
    let state = ApiState::new(
        SiteIdentity::from(&site),
        store,
        rings,
        tokens,
        outbox,
        Arc::new(SystemClock),
    )
    .context("building the API state")?
    // `trowel pair` writes to this file while this process is running, so
    // the table has to be able to catch up (HUB-072).
    .with_token_file(&tokens_path)
    .with_context(|| format!("reading {}", tokens_path.display()))?;

    let bus = Bus::connect(BusConfig {
        client_id: "hub-api".to_owned(),
        host: "127.0.0.1".to_owned(),
        port: tendrix_hub_common::bus::broker_port(),
        keep_alive: Duration::from_secs(10),
        credentials: tendrix_hub_common::bus::broker_credentials("hub-api"),
    })
    .await
    .context("connecting to Vein")?;

    // Everything hub-api is allowed to read. The retained topics among these —
    // the safety state and the device info — arrive immediately on subscribe,
    // so the API is current within a round trip of starting.
    let mut inbox = bus
        .subscribe_many(
            &[
                topics.safety_state(),
                topics.any_zone_state(),
                topics.any_device_info(),
                topics.hub_action(),
            ],
            Qos::AtLeastOnce,
        )
        .await
        .context("subscribing")?;

    // One task reads the bus into the live view, another writes the outbox out.
    let listener_state = state.clone();
    tokio::spawn(async move {
        while let Some(msg) = inbox.recv().await {
            listener_state.observe(&msg.topic, &msg.payload).await;
        }
        warn!("the bus connection closed; the live view will go stale");
    });

    let publish_bus = bus.clone();
    tokio::spawn(async move {
        while let Some(out) = outbox_rx.recv().await {
            if let Err(e) = publish_bus
                .publish_raw(&out.topic, out.payload, Qos::AtLeastOnce, false)
                .await
            {
                // The person has already had their 202. Logging is all that is
                // left, and Heartwood is unaffected: an unsent command is a
                // command that did not happen, which is the safe direction.
                error!(error = %e, topic = %out.topic, "could not publish a command");
            }
        }
    });

    // A deployed hub never sets this; `make dev` and the chaos test do.
    let port = std::env::var("TENDRIX_API_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_PORT);

    let (cert, key) = load_or_create_identity(&CertPaths::under(&var), &site.site_id)
        .context("the TLS certificate")?;

    // Kept alive for as long as the service runs: dropping it withdraws the
    // advertisement. A failure here is not fatal — the app can still be given
    // an address by hand, and refusing to serve because mDNS is unavailable
    // would be the worse trade.
    let _mdns = match advertise(&site.site_id, port) {
        Ok(d) => Some(d),
        Err(e) => {
            warn!(error = ?e, "could not advertise over mDNS; the app will need an address");
            None
        }
    };

    watchdog::ready();
    tokio::spawn(watchdog::run());
    info!(port, "the local API is running");

    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    serve_tls(
        addr,
        routes::router(state),
        cert,
        key,
        shutdown::requested(),
    )
    .await
}
