//! `trowel logs --since 1h` (HUB-073).
//!
//! A thin wrapper over `journalctl`, because the hub's services log to the
//! journal through systemd and reimplementing log collection would mean a
//! second, worse copy of it.
//!
//! `--since` is passed through rather than parsed: `journalctl` already
//! understands "1h", "yesterday" and "2026-10-14 09:00", and re-deriving that
//! grammar here would only be a way to understand less.

use std::process::Command;

use anyhow::Context as _;

/// Every Tendrix unit, so a problem that crosses two services is visible in
/// one listing.
pub const UNITS: &[&str] = &[
    "tendrix-vein",
    "tendrix-heartwood",
    "tendrix-cambium",
    "tendrix-rings",
    "tendrix-hub-api",
    "tendrix-pollen",
];

/// Reads the journal for the Tendrix units.
///
/// # Errors
/// If `journalctl` cannot be run.
pub fn since(spec: &str) -> anyhow::Result<String> {
    let mut cmd = Command::new("journalctl");
    cmd.arg("--no-pager").arg("--since").arg(spec);
    for unit in UNITS {
        cmd.arg("-u").arg(unit);
    }
    let out = cmd
        .output()
        .context("running journalctl (is this a systemd host?)")?;
    if !out.status.success() {
        anyhow::bail!(
            "journalctl failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The same, but never fails: a bundle is still worth having from a host
/// where the journal cannot be read, and the note explains the gap.
#[must_use]
pub fn since_or_note(spec: &str) -> String {
    match since(spec) {
        Ok(text) => text,
        Err(e) => format!("(the journal could not be read: {e})\n"),
    }
}
