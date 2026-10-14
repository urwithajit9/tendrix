//! Logging setup (`tracing`).
//!
//! Services log to journald under systemd and to stdout when run by hand or in
//! a test. `RUST_LOG` overrides the level.
//!
//! Never log secrets (SEC-008). That is a rule about call sites, not something
//! this module can enforce, but `trowel bundle` redacts on the way out.

use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;
use tracing_subscriber::EnvFilter;

/// Whether this process was started by systemd with its output connected to
/// the journal.
///
/// `JOURNAL_STREAM` is systemd's own signal for this, and using it rather
/// than "is a journal reachable?" is the difference between
/// `tendrix-vein check` printing why it failed and printing nothing at all.
/// On a hub a journal is always reachable, so the first version of this sent
/// every hand-run command's output to `journalctl` and left the terminal
/// blank — the worst possible behaviour for a command whose entire job is to
/// say what is wrong with someone's configuration.
///
/// The variable alone is not enough either: it is **inherited**, so a shell
/// systemd started passes it to everything run from it. What it holds is the
/// `device:inode` of the journal stream, and systemd documents the test as
/// comparing that against your own stderr — which is what distinguishes
/// "systemd is capturing my output" from "something up the tree once was".
#[must_use]
pub fn under_systemd() -> bool {
    let Some(value) = std::env::var_os("JOURNAL_STREAM") else {
        return false;
    };
    let Some((dev, ino)) = value
        .to_string_lossy()
        .split_once(':')
        .map(|(d, i)| (d.parse::<u64>().ok(), i.parse::<u64>().ok()))
    else {
        return false;
    };
    let (Some(dev), Some(ino)) = (dev, ino) else {
        return false;
    };
    // Via /proc rather than fstat, because the workspace forbids `unsafe`
    // and borrowing a raw descriptor needs it. Linux-only, which a Grove Hub
    // is; anywhere else this returns false and logging goes to stderr, which
    // is the right default when in doubt.
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt as _;
        std::fs::metadata("/proc/self/fd/2").is_ok_and(|m| m.dev() == dev && m.ino() == ino)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (dev, ino);
        false
    }
}

/// Initialises logging for a service. Call once, early.
///
/// Logs to the journal when systemd started this process, and to stderr
/// otherwise — a laptop, a container, a test, or an installer running a
/// command by hand.
///
/// # Errors
/// If a global subscriber was already installed.
pub fn init(service: &str) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));

    if !under_systemd() {
        tracing_subscriber::registry()
            .with(filter)
            .with(
                tracing_subscriber::fmt::layer()
                    .with_target(true)
                    .with_writer(std::io::stderr),
            )
            .try_init()?;
        return Ok(());
    }

    match tracing_journald::layer() {
        Ok(journald) => {
            tracing_subscriber::registry()
                .with(filter)
                .with(journald.with_syslog_identifier(service.to_owned()))
                .try_init()?;
        }
        Err(_) => {
            tracing_subscriber::registry()
                .with(filter)
                .with(tracing_subscriber::fmt::layer().with_target(true))
                .try_init()?;
        }
    }
    Ok(())
}
