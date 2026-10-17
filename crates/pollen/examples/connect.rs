//! Pollen against a real broker (P3-T08, HUB-050).
//!
//! Everything else in this crate is tested against a `rustls` server and
//! a fake broker of our own making, which proves the code does what we
//! think and not that we are right about EMQX. This is the part no fake
//! can stand in for: a device certificate from P3-T04's CA, EMQX's own
//! mTLS listener, and the site ACL deciding what may be published.
//!
//! Run by `scripts/canopy-smoke-test.sh` after a device enrols. It
//! seeds a Rings database with readings, connects, and reports whether
//! the cursor moved — which it only can if the handshake, the
//! subscription and the publish all worked.
//!
//! Unlike the `mosquitto_pub` checks beside it, the server certificate
//! is verified properly. `CANOPY_MQTT_HOSTS` puts `localhost` and
//! `127.0.0.1` in it, so there is no reason to pass `--insecure` and a
//! good reason not to.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::sync::Arc;
use std::time::Duration;

use rustls::pki_types::ServerName;
use tendrix_pollen::link::{Link, ToHub};
use tendrix_pollen::tls;
use tendrix_rings::{Reading, ReadingKind, Rings};
use tendrix_seed::time::Ts;
use tendrix_seed::SensorId;
use tokio_rustls::TlsConnector;

struct Args {
    cert: String,
    key: String,
    root: String,
    host: String,
    port: u16,
    site: String,
    client_id: String,
    readings: u64,
    seconds: u64,
    expect_failure: bool,
}

/// How far the attempt got. Printed, because "it failed" is not enough
/// for a negative check: a refused certificate and a mistyped path both
/// fail, and only one of them is evidence of anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Config,
    Tcp,
    Tls,
    Session,
}

impl Stage {
    const fn name(self) -> &'static str {
        match self {
            Stage::Config => "config",
            Stage::Tcp => "tcp",
            Stage::Tls => "tls",
            Stage::Session => "session",
        }
    }
}

fn args() -> Args {
    let mut a = Args {
        cert: String::new(),
        key: String::new(),
        root: String::new(),
        host: "localhost".to_owned(),
        port: 8883,
        site: String::new(),
        client_id: "smoke-hub".to_owned(),
        readings: 5,
        seconds: 10,
        expect_failure: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut value = || it.next().expect("a value after the flag");
        match flag.as_str() {
            "--cert" => a.cert = value(),
            "--key" => a.key = value(),
            "--root" => a.root = value(),
            "--host" => a.host = value(),
            "--port" => a.port = value().parse().expect("a port"),
            "--site" => a.site = value(),
            "--client-id" => a.client_id = value(),
            "--readings" => a.readings = value().parse().expect("a count"),
            "--seconds" => a.seconds = value().parse().expect("seconds"),
            // For the negative case: the run is expected not to deliver
            // anything, and the exit code is inverted so the shell reads
            // "refused" as success.
            "--expect-failure" => a.expect_failure = true,
            other => panic!("unknown flag {other}"),
        }
    }
    a
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    let args = args();
    let (stage, delivered) = match run(&args).await {
        Ok(n) => (Stage::Session, n),
        Err((stage, e)) => {
            println!("connect: failed at {}: {e}", stage.name());
            (stage, 0)
        }
    };
    println!(
        "connect: stage={} delivered={delivered} of {}",
        stage.name(),
        args.readings
    );

    let worked = delivered == args.readings;
    if worked == args.expect_failure {
        println!(
            "connect: FAIL (expected {})",
            if args.expect_failure {
                "refusal"
            } else {
                "delivery"
            }
        );
        std::process::ExitCode::FAILURE
    } else {
        println!("connect: OK");
        std::process::ExitCode::SUCCESS
    }
}

/// Returns how many readings the broker took.
async fn run(args: &Args) -> Result<u64, (Stage, String)> {
    let read =
        |p: &str| std::fs::read_to_string(p).map_err(|e| (Stage::Config, format!("{p}: {e}")));
    let config = tls::client_config(&read(&args.cert)?, &read(&args.key)?, &read(&args.root)?)
        .map_err(|e| (Stage::Config, format!("TLS configuration: {e}")))?;

    let dir = tempfile::tempdir().map_err(|e| (Stage::Config, e.to_string()))?;
    let rings = Rings::open(&dir.path().join("rings.db"))
        .await
        .map_err(|e| (Stage::Config, e.to_string()))?;
    let base = Ts(1_792_000_000);
    for n in 0..args.readings {
        rings
            .record_reading(Reading {
                sensor: SensorId(1),
                kind: ReadingKind::Moisture,
                at: base + n,
                value: 31.5,
            })
            .await
            .map_err(|e| (Stage::Config, e.to_string()))?;
    }

    let tcp = tokio::net::TcpStream::connect((args.host.as_str(), args.port))
        .await
        .map_err(|e| (Stage::Tcp, e.to_string()))?;
    let name = ServerName::try_from(args.host.clone())
        .map_err(|e| (Stage::Config, format!("server name: {e}")))?;
    let stream = TlsConnector::from(Arc::new(config))
        .connect(name, tcp)
        .await
        .map_err(|e| (Stage::Tls, e.to_string()))?;
    println!("connect: TLS up to {}:{}", args.host, args.port);

    let mut link =
        Link::new(&args.site, &args.client_id).map_err(|e| (Stage::Session, e.to_string()))?;
    // The channels a service would own. Nothing is pushed up by hand:
    // the readings seeded above reach Canopy through Rings and the
    // replay cursor, which is the path a hub actually uses.
    let (_uploads_tx, mut uploads) = tokio::sync::mpsc::channel(16);
    let (to_hub, mut from_canopy) = tokio::sync::mpsc::channel(64);

    // The link runs until the broker goes away, which it will not; the
    // deadline is what ends this.
    let _ = tokio::time::timeout(
        Duration::from_secs(args.seconds),
        link.run(stream, &rings, &mut uploads, &to_hub),
    )
    .await;

    let mut commands = 0;
    let mut outlooks = 0;
    while let Ok(item) = from_canopy.try_recv() {
        match item {
            ToHub::Command(_) => commands += 1,
            ToHub::Outlook(_) => outlooks += 1,
        }
    }
    println!("connect: {commands} command(s), {outlooks} outlook(s) from Canopy");

    let left = rings
        .pending_readings("canopy", 1_000)
        .await
        .map_err(|e| (Stage::Session, e.to_string()))?
        .len();
    Ok(args.readings - u64::try_from(left).unwrap_or(args.readings))
}
