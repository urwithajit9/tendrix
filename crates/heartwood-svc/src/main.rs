//! `tendrix-heartwood` — the safety supervisor as a process.
//!
//! Runs under systemd with a hardware watchdog behind it (spec 02 §2.5), so a
//! hang here is a reset rather than a valve left open. It is the only process
//! permitted to publish to `dev/+/cmd` (PRO-030), which Vein enforces.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::Context as _;
use tendrix_heartwood_svc::reload;
use tendrix_heartwood_svc::service::{Service, SilentAlarm};
use tendrix_heartwood_svc::state::{Restored, StateFile};
use tendrix_hub_common::bus::{Bus, BusConfig, Qos};
use tendrix_hub_common::clock::{Clock as _, SystemClock};
use tendrix_hub_common::{config, shutdown, telemetry, watchdog, Topics};
use tokio::signal::unix::{signal, SignalKind};
use tracing::{error, info};

/// HUB-008.
const TICK: Duration = Duration::from_secs(1);

#[tokio::main]
async fn main() -> ExitCode {
    if let Err(e) = telemetry::init("tendrix-heartwood") {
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
            error!("heartwood-svc failed: {e:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> anyhow::Result<()> {
    let etc = PathBuf::from(std::env::var("TENDRIX_ETC").unwrap_or_else(|_| "/etc/tendrix".into()));
    let var =
        PathBuf::from(std::env::var("TENDRIX_VAR").unwrap_or_else(|_| "/var/lib/tendrix".into()));

    let site = config::load_site(&etc.join("site.toml")).context("loading site.toml")?;
    let setup =
        config::load_heartwood(&etc.join("heartwood.toml")).context("loading heartwood.toml")?;
    let topics = Topics::new(&site.site_id).context("site id")?;
    let clock = SystemClock;
    let now = clock.now();

    // Before anything else: what state did we come up in (HUB-012)?
    let state = StateFile::at(tendrix_hub_common::paths::heartwood_state(&var));
    let (heartwood, restore_actions) = match state
        .restore(setup.config.clone(), now)
        .context("restoring safety state")?
    {
        Restored::Fresh { heartwood } => (heartwood, Vec::new()),
        Restored::Resumed {
            heartwood, actions, ..
        } => (heartwood, actions),
        Restored::LockedOut { heartwood, actions } => {
            error!("starting locked out: the saved safety state could not be read");
            (heartwood, actions)
        }
    };

    let mut service = Service::new(
        heartwood,
        &setup,
        state,
        topics.clone(),
        Box::new(SilentAlarm),
    );

    let bus = Bus::connect(BusConfig {
        client_id: "heartwood".to_owned(),
        host: "127.0.0.1".to_owned(),
        port: tendrix_hub_common::bus::broker_port(),
        keep_alive: Duration::from_secs(10),
        credentials: tendrix_hub_common::bus::broker_credentials("heartwood"),
    })
    .await
    .context("connecting to Vein")?;

    let mut inbox = bus
        .subscribe_many(&service.subscriptions(), Qos::AtLeastOnce)
        .await
        .context("subscribing")?;

    // Whatever a previous instance left open is closed before anything new
    // is opened (DEVELOPMENT.md finding 56).
    service.start_outputs(&bus, now).await;
    service
        .announce_restore(&bus, now, &restore_actions)
        .await?;

    // Prove the state file is writable before anything depends on it. A
    // Heartwood that cannot save its safety state must fail now, loudly,
    // rather than at the first valve — by which time it is the only thing
    // standing between a lockout and a hub that has forgotten one (HUB-012).
    service
        .persist_now(now)
        .context("saving the safety state (is /var/lib/tendrix/heartwood writable?)")?;

    // Ready only once we are listening: systemd starts Cambium after this, and
    // Cambium's first command must not arrive before Heartwood can hear it.
    watchdog::ready();
    tokio::spawn(watchdog::run());
    info!("Heartwood is supervising");

    let mut ticker = tokio::time::interval(TICK);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    // HUB-010. The handler does nothing but wake the loop: reading and
    // validating a file is not work for a signal handler, and the decision
    // about *when* to apply it belongs with the hub's state, not here.
    let mut sighup = signal(SignalKind::hangup()).context("listening for SIGHUP")?;
    let heartwood_toml = etc.join("heartwood.toml");

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                let now = clock.now();
                if let Err(e) = service.tick(&bus, now).await {
                    error!(error = ?e, "tick failed");
                }
                // A reload waits for an open valve to close (HUB-010), so
                // this is checked every tick rather than only on the signal.
                let after_reload = service.poll_reload(now);
                if !after_reload.is_empty() {
                    // A quiescent hub has nothing to close, so this is a
                    // lockout being re-announced across the reload.
                    if let Err(e) = service.announce_restore(&bus, now, &after_reload).await {
                        error!("announcing the reloaded state failed: {e:#}");
                    }
                }
            }
            Some(()) = sighup.recv() => {
                // Validated now, while whoever sent the signal is watching
                // the log — not later, when the garden happens to go quiet.
                match reload::read_and_validate(&heartwood_toml) {
                    Ok(setup) => service.request_reload(setup),
                    Err(e) => error!(
                        "ignoring the new {}: {e}; the running configuration is unchanged",
                        heartwood_toml.display()
                    ),
                }
            }
            Some(msg) = inbox.recv() => {
                let now = clock.now();
                for event in service.ack_from(&msg) {
                    if let Err(e) = service.handle(&bus, now, event).await {
                        error!(error = ?e, "handling a link event failed");
                    }
                }
                if let Some(event) = service.event_from(&msg) {
                    if let Err(e) = service.handle(&bus, now, event).await {
                        error!(error = ?e, "handling an event failed");
                    }
                }
            }
            () = shutdown::requested() => {
                // Nothing to close by hand: the Stems' leases expire within 90 s
                // of us going quiet (FW-050), which is exactly the protection
                // leases exist for.
                info!("stopping; leases will close any open valve");
                return Ok(());
            }
        }
    }
}
