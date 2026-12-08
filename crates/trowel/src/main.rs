//! `trowel` — the installer's CLI (HUB-070…073).
//!
//! Runs on the hub, as the service user. It reads the hub's own files rather
//! than going through the local API, because `pair` is what creates the first
//! API token and requiring one would be circular.
//!
//! It actuates nothing. `flow-test` asks Cambium for a watering run exactly as
//! the app does, and Heartwood applies every limit to it (SAF-033); the broker
//! enforces the same thing from outside, since `Service::Trowel` may write
//! `hub/cambium/cmd` and nothing else.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use anyhow::Context as _;
use clap::{Parser, Subcommand};
use tendrix_cambium_svc::Store;
use tendrix_hub_common::bus::{Bus, BusConfig, Qos};
use tendrix_hub_common::clock::{Clock as _, SystemClock};
use tendrix_hub_common::{config, telemetry, Topics};
use tendrix_seed::{ValveId, ZoneId};
use tendrix_trowel::{bundle, enrol, flow, logs, pair, status};

#[derive(Debug, Parser)]
#[command(
    name = "trowel",
    about = "Install and diagnose a Tendrix Grove Hub.",
    version
)]
struct Cli {
    /// Configuration directory.
    #[arg(long, env = "TENDRIX_ETC", default_value = "/etc/tendrix")]
    etc: PathBuf,
    /// State directory.
    #[arg(long, env = "TENDRIX_VAR", default_value = "/var/lib/tendrix")]
    var: PathBuf,
    /// Where the broker is listening. Defaults to `TENDRIX_MQTT_PORT` if set,
    /// as the services do — without that, `trowel status` on a development
    /// hub silently answers about whichever Mosquitto happens to be on 1883
    /// and reports a healthy garden as "nothing has ever published".
    #[arg(long, default_value_t = tendrix_hub_common::bus::broker_port())]
    port: u16,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Debug, Subcommand)]
enum Cmd {
    /// Services, devices, zones, readings and any lockout (HUB-070).
    Status,
    /// Issue an API token for the app, the Console or Home Assistant (HUB-072).
    Pair {
        /// Show the fingerprints of the tokens already issued.
        #[arg(long)]
        list: bool,
        /// Revoke one token by its fingerprint.
        #[arg(long, value_name = "FINGERPRINT")]
        revoke: Option<String>,
    },
    /// Run one zone and measure what it flows, then record it (HUB-071).
    FlowTest {
        zone: u16,
        /// How long to run. The default is what HUB-071 specifies.
        #[arg(long, default_value_t = flow::RUN_S)]
        run_s: u64,
        /// Measure and report without touching heartwood.toml.
        #[arg(long)]
        dry_run: bool,
    },
    /// The Tendrix services' journal (HUB-073).
    Logs {
        #[arg(long, default_value = "1h")]
        since: String,
    },
    /// Join this hub to Canopy with a claim token from the owner.
    ///
    /// Runs once. The certificate it writes stays valid at Canopy until
    /// it expires, so a second enrolment is refused rather than allowed
    /// to leave an identity nobody can account for.
    Enrol {
        /// The claim token, from the app or `POST /v1/sites/{id}/claim-tokens`.
        #[arg(long, value_name = "TOKEN")]
        claim_token: String,
        /// Canopy's REST API, e.g. https://api.tendrix.example.
        #[arg(long, value_name = "URL")]
        api: String,
        /// Canopy's MQTT listener, `host:port`. Defaults to the API's
        /// host on 8883, which is the usual deployment.
        #[arg(long, value_name = "HOST:PORT")]
        mqtt: Option<String>,
        /// What this hub is called in the app.
        #[arg(long, default_value = "Grove Hub")]
        name: String,
    },
    /// A diagnostic archive to send to support, with secrets removed (HUB-073).
    Bundle {
        #[arg(long, default_value = "tendrix-bundle.tar.gz")]
        out: PathBuf,
        #[arg(long, default_value = "24h")]
        since: String,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    // Logging to stderr at warn, so the command's own output stays readable
    // when it is piped somewhere.
    let _ = telemetry::init("trowel");
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("trowel: {e:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match &cli.command {
        Cmd::Status => status_cmd(&cli).await,
        Cmd::Pair { list, revoke } => pair_cmd(&cli, *list, revoke.as_deref()),
        Cmd::FlowTest {
            zone,
            run_s,
            dry_run,
        } => flow_cmd(&cli, ZoneId(*zone), *run_s, *dry_run).await,
        Cmd::Logs { since } => {
            print!("{}", logs::since(since)?);
            Ok(())
        }
        Cmd::Bundle { out, since } => bundle_cmd(&cli, out, since),
        Cmd::Enrol {
            claim_token,
            api,
            mqtt,
            name,
        } => enrol_cmd(&cli, claim_token, api, mqtt.as_deref(), name).await,
    }
}

/// Join this hub to Canopy (CLD-002, CLD-003).
async fn enrol_cmd(
    cli: &Cli,
    claim_token: &str,
    api: &str,
    mqtt: Option<&str>,
    name: &str,
) -> anyhow::Result<()> {
    // The broker is usually the API's host on 8883. Spelled out when it
    // is not, rather than guessed at from a URL that might be a path on
    // a shared domain.
    let endpoint = match mqtt {
        Some(m) => m.to_owned(),
        None => {
            let host = api
                .trim_start_matches("https://")
                .trim_start_matches("http://")
                .split('/')
                .next()
                .unwrap_or_default()
                .split(':')
                .next()
                .unwrap_or_default();
            anyhow::ensure!(!host.is_empty(), "{api} has no host; pass --mqtt");
            format!("{host}:8883")
        }
    };

    let (enrolled, key) = enrol::ask(api, claim_token, name)
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let site = enrolled.site_id.clone();
    let device = enrolled.device_id.clone();

    enrol::store(&cli.etc, &cli.var, &endpoint, &enrolled, &key)
        .map_err(|e| anyhow::anyhow!("{e}"))?;

    // The key is never printed. Everything else is what a person needs
    // to check against the app.
    println!("enrolled as {device} at site {site}");
    println!("  broker:  {endpoint}");
    println!("  config:  {}", cli.etc.join("canopy.toml").display());
    println!("  files:   {}", cli.var.join("pollen").display());
    println!();
    println!("Start the link with: systemctl start tendrix-pollen");
    Ok(())
}

/// The token Vein wrote for `trowel`, if this machine has one.
fn trowel_token(var: &Path) -> Option<(String, String)> {
    let path = tendrix_hub_common::paths::vein_tokens(var).join("trowel");
    let token = std::fs::read_to_string(path).ok()?;
    Some(("trowel".to_owned(), token.trim().to_owned()))
}

async fn connect(cli: &Cli, site_id: &str) -> anyhow::Result<Bus> {
    let _ = site_id;
    Bus::connect(BusConfig {
        client_id: format!("trowel-{}", std::process::id()),
        host: "127.0.0.1".to_owned(),
        port: cli.port,
        keep_alive: Duration::from_secs(10),
        // Trowel is run by a person, so there is no systemd credential in
        // the middle; it reads the token Vein leaves group-readable for
        // whoever is in the `tendrix` group.
        credentials: tendrix_hub_common::bus::broker_credentials("trowel")
            .or_else(|| trowel_token(&cli.var)),
    })
    .await
    .context("connecting to Vein (is tendrix-vein running?)")
}

async fn status_cmd(cli: &Cli) -> anyhow::Result<()> {
    let site = config::load_site(&cli.etc.join("site.toml"))?;
    let topics = Topics::new(&site.site_id)?;
    let store = Store::open(&tendrix_hub_common::paths::cambium_db(&cli.var)).await?;
    let bus = connect(cli, &site.site_id).await?;
    let report = status::gather(&bus, &topics, &store, SystemClock.now()).await?;
    println!("{report}");
    Ok(())
}

fn pair_cmd(cli: &Cli, list: bool, revoke: Option<&str>) -> anyhow::Result<()> {
    let path = tendrix_hub_common::paths::api_tokens(&cli.var);

    if let Some(fingerprint) = revoke {
        pair::revoke(&path, fingerprint)?;
        println!("revoked {fingerprint}");
        return Ok(());
    }
    if list {
        let listed = pair::list(&path)?;
        if listed.is_empty() {
            println!("no tokens issued; run `trowel pair` to issue one");
        }
        for f in listed {
            println!("{f}");
        }
        if let Some(f) = pair::hub_fingerprint(&cli.var)? {
            println!("hub certificate (SHA-256): {f}");
        }
        return Ok(());
    }

    let token = pair::issue(&path)?;
    // Printed once and never stored in the clear, so there is nowhere to go
    // and look it up later.
    println!("Pairing token (shown once — copy it now):\n\n    {token}\n");
    println!("Fingerprint: {}", pair::fingerprint(&token));
    println!(
        "Revoke with: trowel pair --revoke {}",
        pair::fingerprint(&token)
    );
    // Home Assistant and the Console pin the hub by this, since its
    // certificate is self-signed.
    match pair::hub_fingerprint(&cli.var)? {
        Some(f) => println!("\nHub certificate (SHA-256), to pin in the client:\n\n    {f}"),
        None => println!("\nhub-api has not created its certificate yet; start it, then run `trowel pair --list`"),
    }
    Ok(())
}

async fn flow_cmd(cli: &Cli, zone: ZoneId, run_s: u64, dry_run: bool) -> anyhow::Result<()> {
    let site = config::load_site(&cli.etc.join("site.toml"))?;
    let topics = Topics::new(&site.site_id)?;
    let heartwood_path = cli.etc.join("heartwood.toml");

    let store = Store::open(&tendrix_hub_common::paths::cambium_db(&cli.var)).await?;
    let zones = store.zones().await?;
    let valve: ValveId = zones
        .iter()
        .find(|z| z.id == zone)
        .map(|z| z.valve)
        .with_context(|| format!("no zone {} in cambium.db", zone.0))?;

    let bus = connect(cli, &site.site_id).await?;
    let mut inbox = bus
        .subscribe(&topics.any_device_telemetry(), Qos::AtLeastOnce)
        .await?;

    let opened_at = SystemClock.now();
    println!(
        "running zone {} (valve {}) for {run_s} s — keep clear of the bed",
        zone.0, valve.0
    );
    bus.publish_raw(
        &topics.cambium_cmd(),
        flow::water_request(zone, opened_at, run_s),
        Qos::AtLeastOnce,
        false,
    )
    .await
    .context("asking Cambium to water the zone")?;

    // A margin past the run, because the readings that matter are the ones
    // during it and the last of them arrives after it ends.
    let until = tokio::time::Instant::now() + Duration::from_secs(run_s + 10);
    let mut samples = Vec::new();
    while tokio::time::Instant::now() < until {
        let left = until.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(left, inbox.recv()).await {
            Ok(Some(msg)) => {
                if let Some(s) = flow::sample_from(&topics, &msg, SystemClock.now()) {
                    samples.push(s);
                }
            }
            Ok(None) | Err(_) => break,
        }
    }

    let measurement = flow::measure(&samples, opened_at);
    println!("{measurement}");

    let flow::Measurement::Measured { lpm, .. } = measurement else {
        // Deliberately an error exit: nothing is written, and a script that
        // ran this must not treat an inconclusive test as a measurement.
        anyhow::bail!("nothing was written to heartwood.toml");
    };

    if dry_run {
        println!("--dry-run: heartwood.toml not changed");
        return Ok(());
    }

    let before = std::fs::read_to_string(&heartwood_path)
        .with_context(|| format!("reading {}", heartwood_path.display()))?;
    let after = flow::set_expected_lpm(&before, valve, lpm)?;
    // Parsed before it is written: a heartwood.toml the hub refuses would
    // stop watering at the next restart, and the cause would be this command.
    config::parse_heartwood(&after).context("the edited heartwood.toml is not valid")?;
    std::fs::write(&heartwood_path, after)
        .with_context(|| format!("writing {}", heartwood_path.display()))?;
    println!(
        "wrote expected_lpm = {lpm:.3} for valve {} to {}",
        valve.0,
        heartwood_path.display()
    );
    println!("restart tendrix-heartwood for it to take effect");
    Ok(())
}

fn bundle_cmd(cli: &Cli, out: &Path, since: &str) -> anyhow::Result<()> {
    let paths = bundle::BundlePaths {
        etc: cli.etc.clone(),
        var: cli.var.clone(),
        mosquitto_conf: PathBuf::from("/etc/mosquitto"),
    };
    // The status is best-effort: a bundle is most wanted when something is
    // broken, which is exactly when `status` may not be able to connect.
    let status = match std::process::Command::new(std::env::current_exe()?)
        .arg("status")
        .output()
    {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).into_owned(),
        Ok(o) => format!(
            "(status failed: {})\n",
            String::from_utf8_lossy(&o.stderr).trim()
        ),
        Err(e) => format!("(status could not be run: {e})\n"),
    };
    let report = bundle::build(&paths, out, &logs::since_or_note(since), &status)?;
    print!("{}", bundle::summarise(&report, out));
    Ok(())
}
