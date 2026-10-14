//! `tendrix-devsim` — a garden that exists only in software, talking to a real hub.
//!
//!     tendrix-devsim --scenario balcony-summer --speed 60
//!
//! Lets the app, the cloud and the hub be developed and tested before any
//! hardware exists (spec 10 §10.1), and lets a leak be injected on demand
//! rather than waited for.

use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use tendrix_devsim::{control, publish_all, Devsim, REPORT_EVERY_S};
use tendrix_hub_common::bus::{Bus, BusConfig, Qos};
use tendrix_hub_common::{shutdown, telemetry, Topics};
use tendrix_seed::time::MINUTE;
use tendrix_terrarium::scenarios;
use tokio::sync::Mutex;
use tracing::{error, info};

const STEM: &str = "stem-a";

#[tokio::main]
async fn main() -> ExitCode {
    if let Err(e) = telemetry::init("tendrix-devsim") {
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
            error!("devsim failed: {e:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> anyhow::Result<()> {
    let mut scenario = "balcony-summer".to_owned();
    let mut speed = 60_u64;
    let mut site = "home-1".to_owned();
    let mut port = 1883_u16;
    let mut control_addr: SocketAddr = "127.0.0.1:8099".parse()?;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--scenario" => scenario = args.next().context("--scenario needs a value")?,
            "--speed" => speed = args.next().context("--speed needs a value")?.parse()?,
            "--site" => site = args.next().context("--site needs a value")?,
            "--port" => port = args.next().context("--port needs a value")?.parse()?,
            "--control" => {
                control_addr = args.next().context("--control needs a value")?.parse()?
            }
            "--list" => {
                for s in scenarios::all() {
                    println!("{:<24} {}", s.key, s.title);
                }
                return Ok(());
            }
            other => anyhow::bail!("unknown argument {other:?}"),
        }
    }

    let sc = scenarios::by_key(&scenario)
        .with_context(|| format!("unknown scenario {scenario:?}; try --list"))?;
    let topics = Topics::new(&site).context("site id")?;

    let bus = Bus::connect(BusConfig {
        client_id: "devsim".to_owned(),
        host: "127.0.0.1".to_owned(),
        port,
        keep_alive: Duration::from_secs(10),
        // devsim stands in for the Grove radio, which is the service that
        // republishes battery-node telemetry (FW-071). Those are exactly the
        // permissions it needs, and no more.
        credentials: std::env::var("TENDRIX_MQTT_TOKEN")
            .ok()
            .map(|t| ("radio".to_owned(), t)),
    })
    .await
    .context("connecting to Vein")?;

    let sim = Arc::new(Mutex::new(Devsim::from_scenario(
        &sc,
        topics.clone(),
        STEM,
        MINUTE,
    )));

    let mut stem = bus
        .subscribe(&sim.lock().await.cmd_topic(), Qos::AtLeastOnce)
        .await
        .context("subscribing as the Stem")?;

    tokio::spawn(control::serve(Arc::clone(&sim), control_addr));

    // One simulated minute every `60_000 / speed` ms: ×60 means a minute a
    // second, so a day of garden passes in a day-divided-by-speed.
    let period = Duration::from_millis((60_000 / speed.max(1)).max(1));
    info!(
        scenario = %sc.key,
        speed,
        report_every_s = REPORT_EVERY_S,
        "devsim running"
    );
    let mut tick = tokio::time::interval(period);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        tokio::select! {
            _ = tick.tick() => {
                let mut s = sim.lock().await;
                let frames = s.telemetry();
                drop(s);
                publish_all(&bus, frames).await.context("publishing telemetry")?;
                sim.lock().await.step();
            }
            Some(msg) = stem.recv() => {
                let ack = sim.lock().await.on_valve_command(&msg);
                if let Some(ack) = ack {
                    use prost::Message as _;
                    bus.publish_raw(
                        &topics.device_ack(STEM),
                        ack.encode_to_vec(),
                        Qos::AtLeastOnce,
                        false,
                    )
                    .await
                    .context("acknowledging")?;
                }
            }
            () = shutdown::requested() => {
                info!("devsim stopping");
                return Ok(());
            }
        }
    }
}
