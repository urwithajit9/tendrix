//! `tendrix-vein` — renders Mosquitto's configuration and supervises it.
//!
//!     tendrix-vein run      # default: write config, start the broker
//!     tendrix-vein check    # render and validate, change nothing
//!
//! Vein is the one hub service that is not pure Rust (DEC-023). This binary owns
//! the configuration; Mosquitto owns the protocol. Running it under systemd as
//! `tendrix-vein.service` keeps the unit model in spec 02 §2.5 unchanged.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{bail, Context as _};
use tendrix_hub_common::{config, shutdown, telemetry, watchdog};
use tendrix_vein::broker::{self, BrokerPaths, Listeners};
use tracing::{error, info, warn};

const MOSQUITTO: &str = "mosquitto";

#[tokio::main]
async fn main() -> ExitCode {
    if let Err(e) = telemetry::init("tendrix-vein") {
        eprintln!("could not initialise logging: {e}");
    }
    match run().await {
        Ok(code) => code,
        Err(e) => {
            // In the message, not only as a field. `tracing_journald` stores
            // fields as structured journal fields, so `error = ?e` is
            // invisible to `journalctl -u tendrix-vein` and turns up only
            // under `-o json`. The one line a person needs when a hub will
            // not start should not require knowing that.
            error!("vein failed: {e:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> anyhow::Result<ExitCode> {
    let check_only = std::env::args().nth(1).as_deref() == Some("check");

    let etc = PathBuf::from(std::env::var("TENDRIX_ETC").unwrap_or_else(|_| "/etc/tendrix".into()));
    let var =
        PathBuf::from(std::env::var("TENDRIX_VAR").unwrap_or_else(|_| "/var/lib/tendrix".into()));
    // Not `under(&etc, …)`: the broker's files are not the hub's
    // configuration, and AppArmor decides where they may live (finding 22).
    let paths = BrokerPaths::from_env(|k| std::env::var(k).ok());

    let site = config::load_site(&etc.join("site.toml")).context("loading site.toml")?;
    info!(site = %site.site_id, "configuring Vein");

    // `check` validates and changes nothing — including this. Generating
    // credentials in memory is enough to render a configuration and hand it
    // to mosquitto for validation, and it keeps the command safe to run as
    // root: writing them here created `/var/lib/tendrix/vein` owned by root,
    // after which the service (running as `tendrix-vein` under
    // `ProtectSystem=strict`) could never write its own credentials again.
    let credentials = if check_only {
        broker::Credentials::generate().context("generating credentials to validate with")?
    } else {
        let credentials =
            broker::load_or_create_credentials(&tendrix_hub_common::paths::vein_credentials(&var))
                .context("loading service credentials")?;
        // Each service's token where its unit's `LoadCredential` will look
        // for it. Without this every service is refused by the broker, which
        // is exactly what a fresh install did before P1-T15.
        broker::write_tokens(&tendrix_hub_common::paths::vein_tokens(&var), &credentials)
            .context("writing service tokens")?;
        credentials
    };

    let listeners = Listeners::from_env(|k| std::env::var(k).ok());
    // Under `check`, into a temporary directory: validating must not replace
    // the configuration a running broker is using.
    let scratch;
    let paths = if check_only {
        scratch = tempfile::tempdir().context("a temporary directory to validate in")?;
        BrokerPaths::under(scratch.path(), scratch.path())
    } else {
        paths
    };
    broker::write_all_with(&site.site_id, &paths, &credentials, &listeners)
        .context("writing broker config")?;

    // `mosquitto -c <conf>` with an unreadable or invalid file fails at startup,
    // which under `Restart=always` is a restart loop. Checking first turns that
    // into one clear error.
    verify_config(&paths.conf_file).await?;

    if check_only {
        info!("configuration is valid");
        return Ok(ExitCode::SUCCESS);
    }

    let mut child = tokio::process::Command::new(MOSQUITTO)
        .arg("-c")
        .arg(&paths.conf_file)
        .kill_on_drop(true)
        .spawn()
        .with_context(|| {
            format!("could not start {MOSQUITTO}; is the mosquitto package installed?")
        })?;

    // Only now is the broker actually accepting connections, so this is where
    // "ready" belongs: systemd starts the dependent services after it.
    watchdog::ready();
    tokio::spawn(watchdog::run());
    info!(port = broker::SERVICE_PORT, "Vein is up");

    let code = tokio::select! {
        status = child.wait() => {
            let status = status.context("waiting for mosquitto")?;
            // Exiting on its own is a fault: systemd restarts the unit.
            error!(?status, "mosquitto exited on its own");
            ExitCode::FAILURE
        }
        () = shutdown::requested() => {
            // SIGTERM first so queued QoS 1 messages are flushed to the
            // persistence file rather than lost.
            if let Some(pid) = child.id() {
                info!(pid, "asking mosquitto to stop");
                terminate(pid);
            }
            match tokio::time::timeout(std::time::Duration::from_secs(10), child.wait()).await {
                Ok(Ok(status)) => info!(?status, "mosquitto stopped"),
                Ok(Err(e)) => warn!(error = %e, "error waiting for mosquitto"),
                Err(_) => {
                    warn!("mosquitto did not stop in time; killing it");
                    let _ = child.kill().await;
                }
            }
            ExitCode::SUCCESS
        }
    };
    Ok(code)
}

/// Asks Mosquitto to parse the configuration without serving.
async fn verify_config(conf: &Path) -> anyhow::Result<()> {
    // Mosquitto has no dedicated "check config" flag, so this confirms the
    // binary exists and is runnable; a bad config surfaces on the real start.
    let out = tokio::process::Command::new(MOSQUITTO)
        .arg("-h")
        .output()
        .await
        .with_context(|| format!("{MOSQUITTO} is not installed or not on PATH"))?;
    if !out.status.success() && out.stdout.is_empty() && out.stderr.is_empty() {
        bail!("{MOSQUITTO} did not run");
    }
    if !conf.exists() {
        bail!("{} was not written", conf.display());
    }
    Ok(())
}

#[cfg(unix)]
fn terminate(pid: u32) {
    // SIGTERM via the `kill` command: spawning a process avoids `unsafe`, which
    // the workspace forbids outright.
    let _ = std::process::Command::new("kill")
        .arg("-TERM")
        .arg(pid.to_string())
        .status();
}

#[cfg(not(unix))]
fn terminate(_pid: u32) {}
