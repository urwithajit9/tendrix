//! `tendrix-pollen` — the hub's link to Canopy (HUB-050…055).
//!
//! Optional, and deliberately so: watering does not need it (PRD-021,
//! NFR-004). A hub that has never enrolled has no `canopy.toml`, and
//! this service says so once and exits rather than restarting in a
//! loop against a Canopy that was never configured.
//!
//! Two pumps facing each other, as two tasks. `Link` holds the mTLS
//! session to Canopy and cannot reach the hub's own broker; the relay
//! task holds the hub's broker and cannot reach Canopy. Channels join
//! them, so neither has to lock the other's state.
//!
//! It opens no valve. A command from Canopy is signature-checked by
//! `tendrix_pollen::downlink` and then **published for Heartwood or
//! Cambium to rule on** — SAF-001 is enforced by Vein's ACL, which
//! refuses this service any `dev/+/cmd` topic (HUB-055). That rule is
//! not restated in this process, because a second copy of a safety
//! rule is a second thing to get wrong.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use rustls::pki_types::ServerName;
use tendrix_hub_common::bus::{stamp_command, Bus, BusConfig, Qos};
use tendrix_hub_common::clock::{Clock as _, SystemClock};
use tendrix_hub_common::{config, paths, shutdown, telemetry, watchdog, Topics};
use tendrix_pollen::downlink::{Accepted, Downlink};
use tendrix_pollen::link::{Link, ToHub, Upload};
use tendrix_pollen::tls;
use tendrix_pollen_svc::waiting::Waiting;
use tendrix_pollen_svc::{pin, relay};
use tendrix_rings::Rings;
use tokio::sync::mpsc;
use tokio_rustls::TlsConnector;
use tracing::{debug, error, info, warn};

/// Depth of the two channels between the pumps.
///
/// Generous, because the link stops reading them while it reconnects
/// and the alarms raised during an outage are the ones worth keeping.
const QUEUE: usize = 256;

#[tokio::main]
async fn main() -> ExitCode {
    if let Err(e) = telemetry::init("tendrix-pollen") {
        eprintln!("could not initialise logging: {e}");
    }
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // In the message, not only as a field: `tracing_journald`
            // stores fields separately, so `error = ?e` never reaches
            // `journalctl -u …`.
            error!("pollen-svc failed: {e:#}");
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

    let canopy_toml = etc.join("canopy.toml");
    if !canopy_toml.exists() {
        // Not an error. A site that never talks to Canopy is a
        // supported shape, and a service that kept restarting to
        // complain about it would bury the hub's real logs.
        info!(
            path = %canopy_toml.display(),
            "this hub has not enrolled with Canopy; nothing to do"
        );
        return Ok(());
    }
    let canopy = config::load_canopy(&canopy_toml).context("loading canopy.toml")?;

    let identity = tls::client_config(
        &read(&paths::pollen_cert(&var))?,
        &read(&paths::pollen_key(&var))?,
        &read(&paths::pollen_canopy_root(&var))?,
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
    .context("the enrolled certificate")?;

    let rings = Rings::open(&paths::rings_db(&var))
        .await
        .context("opening rings.db")?;

    let bus = Bus::connect(BusConfig {
        client_id: "pollen".to_owned(),
        host: "127.0.0.1".to_owned(),
        port: tendrix_hub_common::bus::broker_port(),
        keep_alive: Duration::from_secs(10),
        credentials: tendrix_hub_common::bus::broker_credentials("pollen"),
    })
    .await
    .context("connecting to Vein")?;

    let inbox = bus
        .subscribe_many(&relay::subscriptions(&topics), Qos::AtLeastOnce)
        .await
        .context("subscribing")?;

    let pinned = pin::pinned(&var, &canopy.command_key).context("the rotated command key")?;
    let downlink = Downlink::new(&pinned)
        .map_err(|e| anyhow::anyhow!("{e:?}"))
        .context("pinning Canopy's command key (CLD-003)")?;

    let (uploads_tx, mut uploads_rx) = mpsc::channel::<Upload>(QUEUE);
    let (to_hub_tx, to_hub_rx) = mpsc::channel::<ToHub>(QUEUE);

    watchdog::ready();
    tokio::spawn(watchdog::run());
    tokio::spawn(hub_side(
        bus,
        topics,
        inbox,
        downlink,
        uploads_tx,
        to_hub_rx,
        var.clone(),
    ));

    info!(
        endpoint = %canopy.endpoint,
        site = %canopy.site_id,
        "Pollen is running"
    );

    let mut link = Link::new(&canopy.site_id, &canopy.device_id)
        .map_err(|e| anyhow::anyhow!("{e}"))
        .context("starting the session")?;
    let connector = TlsConnector::from(Arc::new(identity));

    loop {
        tokio::select! {
            () = shutdown::requested() => {
                info!("stopping");
                return Ok(());
            }
            () = one_connection(&connector, &canopy, &mut link, &rings,
                                &mut uploads_rx, &to_hub_tx) => {}
        }
        let wait = link.reconnect_delay();
        debug!(?wait, "waiting before reconnecting to Canopy");
        tokio::select! {
            () = shutdown::requested() => return Ok(()),
            () = tokio::time::sleep(wait) => {}
        }
    }
}

/// One attempt at Canopy, from TCP to the socket closing.
///
/// Every failure returns rather than propagating: a hub whose Canopy is
/// unreachable is a hub that keeps watering and keeps trying, not one
/// that exits (PRD-021).
async fn one_connection(
    connector: &TlsConnector,
    canopy: &config::CanopyConfig,
    link: &mut Link,
    rings: &Rings,
    uploads: &mut mpsc::Receiver<Upload>,
    to_hub: &mpsc::Sender<ToHub>,
) {
    let tcp = match tokio::net::TcpStream::connect((canopy.host(), canopy.port())).await {
        Ok(s) => s,
        Err(e) => {
            warn!(error = %e, endpoint = %canopy.endpoint, "cannot reach Canopy");
            return;
        }
    };
    let Ok(name) = ServerName::try_from(canopy.host().to_owned()) else {
        // Checked at load, so this needs the file to have changed under
        // a running service.
        error!(host = canopy.host(), "not a server name");
        return;
    };
    let stream = match connector.connect(name, tcp).await {
        Ok(s) => s,
        Err(e) => {
            warn!(error = %e, "Canopy's certificate was not accepted");
            return;
        }
    };
    info!("connected to Canopy");

    match link.run(stream, rings, uploads, to_hub).await {
        Ok(outcome) => info!(?outcome, "the link to Canopy ended"),
        Err(e) => error!("the link to Canopy failed: {e}"),
    }
}

/// The hub's own broker: everything up, everything down.
async fn hub_side(
    bus: Bus,
    topics: Topics,
    mut inbox: tendrix_hub_common::bus::Inbox,
    mut downlink: Downlink,
    uploads: mpsc::Sender<Upload>,
    mut to_hub: mpsc::Receiver<ToHub>,
    var: PathBuf,
) {
    let clock = SystemClock;
    let mut waiting = Waiting::default();
    let mut every_second = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            _ = every_second.tick() => {
                let now = clock.now().0;
                for id in waiting.overdue(now) {
                    warn!(command = %id, "nothing on this hub answered a command");
                    report(&uploads, &id, relay::outcome(&id, now, Err("no_answer")));
                }
            }
            Some(msg) = inbox.recv() => {
                if let Some(o) = relay::outcome_from(&topics, &msg) {
                    if waiting.answered(&o.command_id) {
                        let result = if o.ok { Ok(()) } else { Err(o.reason()) };
                        report(&uploads, &o.command_id, relay::outcome(&o.command_id, o.at, result));
                    }
                } else if let Some(state) = relay::state_for_canopy(&topics, &msg) {
                    if relay::room_for_state(uploads.capacity(), uploads.max_capacity()) {
                        let _ = uploads.try_send(Upload::State(state));
                    }
                } else if let Some(event) = relay::event_for_canopy(&topics, &msg) {
                    // Full means the link has been down long enough to
                    // fill the queue. Dropping the oldest would lose
                    // the first alarm of an outage, which is the one
                    // that explains the rest.
                    if uploads.try_send(Upload::Event(event)).is_err() {
                        warn!(topic = %msg.topic, "the upload queue is full; event dropped");
                    }
                }
            }
            Some(item) = to_hub.recv() => match item {
                ToHub::Command(bytes) => {
                    act_on(&bus, &topics, &mut downlink, &mut waiting, &uploads, &var, &bytes, clock.now().0).await;
                }
                ToHub::Outlook(bytes) => {
                    // `publish_raw`, not `publish_weather`: the bytes
                    // are Canopy's and carry the `at` HUB-027 ages the
                    // forecast by. Re-encoding from the domain type
                    // would drop it, and any field this build does not
                    // know about with it.
                    if let Err(e) = bus
                        .publish_raw(&topics.weather(), bytes, Qos::AtLeastOnce, true)
                        .await
                    {
                        warn!(error = %e, "cannot republish the weather outlook");
                    }
                }
            },
            else => return,
        }
    }
}

/// Tells Canopy what became of a command.
fn report(uploads: &mpsc::Sender<Upload>, id: &str, event: tendrix_genome::v1::CloudEvent) {
    if uploads.try_send(Upload::Event(event)).is_err() {
        warn!(command = %id, "the upload queue is full; outcome dropped");
    }
}

/// A command from Canopy: verified and forwarded.
///
/// Forwarding is not an outcome. Heartwood or Cambium reports that on
/// `hub/outcome`; only what stops here is answered here.
#[allow(clippy::too_many_arguments)]
async fn act_on(
    bus: &Bus,
    topics: &Topics,
    downlink: &mut Downlink,
    waiting: &mut Waiting,
    uploads: &mpsc::Sender<Upload>,
    var: &std::path::Path,
    raw: &[u8],
    now: u64,
) {
    let (id, event) = match downlink.accept(raw, now) {
        Ok(Accepted::Repin(repin)) => {
            let id = repin.command_id;
            // Written down before it is obeyed, and acknowledged only once
            // it is both: Canopy switches keys on this answer.
            let result = pin::persist(var, &repin.command_key)
                .map_err(|e| e.to_string())
                .and_then(|()| {
                    downlink
                        .repin(&repin.command_key)
                        .map_err(|_| "not a key".to_owned())
                });
            match result {
                Ok(()) => {
                    info!(command = %id, "Canopy rotated this hub's command key");
                    (id.clone(), relay::outcome(&id, now, Ok(())))
                }
                Err(e) => {
                    error!(command = %id, error = %e, "cannot keep the rotated command key");
                    (id.clone(), relay::outcome(&id, now, Err("not_persisted")))
                }
            }
        }
        Ok(Accepted::Forward(routed)) => {
            let id = routed.command_id.clone();
            let topic = relay::command_topic(topics, routed.topic);
            match bus
                .publish_raw(
                    &topic,
                    stamp_command(routed.payload, &id),
                    Qos::AtLeastOnce,
                    false,
                )
                .await
            {
                Ok(()) => {
                    info!(command = %id, %topic, "forwarded a command");
                    waiting.forwarded(&id, now);
                    return;
                }
                Err(e) => {
                    // The ACL refusing this is SAF-001 working, so it
                    // is reported rather than retried.
                    error!(command = %id, error = %e, "cannot forward a command");
                    (id.clone(), relay::outcome(&id, now, Err("not_delivered")))
                }
            }
        }
        Err(refused) => {
            warn!(reason = refused.as_str(), "refused a command from Canopy");
            // Without an id there is no row to close out, and a
            // malformed message has none to give.
            let Some(id) = Downlink::command_id(raw) else {
                return;
            };
            let event = relay::outcome(&id, now, Err(refused.as_str()));
            (id, event)
        }
    };
    report(uploads, &id, event);
}

fn read(path: &std::path::Path) -> anyhow::Result<String> {
    std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))
}
