//! `trowel pair` — issuing an API token (HUB-072).
//!
//! Pairing is how the first token reaches a hub. Until it runs, hub-api
//! refuses every request: correct, and unusable. So this is the command that
//! turns a freshly installed hub into one a phone can talk to.
//!
//! All of the token handling is [`tendrix_hub_api::Tokens`], deliberately.
//! Two crates agreeing on a file format and a hash by convention is how a hub
//! ends up issuing tokens it will not then accept — and the symptom would
//! appear during an installation, in someone's garden, with no obvious cause.

use std::path::Path;

use anyhow::Context as _;
use tendrix_hub_api::Tokens;

/// Issues a token, records its hash, and returns the token itself.
///
/// The string comes back once. Nothing stores it, so a person who loses it
/// pairs again rather than recovering it.
///
/// # Errors
/// If the table cannot be read or written.
pub fn issue(path: &Path) -> anyhow::Result<String> {
    let mut tokens = Tokens::load(path).with_context(|| format!("reading {}", path.display()))?;
    let token = tokens.issue();
    tokens
        .save(path)
        .with_context(|| format!("writing {}", path.display()))?;
    Ok(token)
}

/// The fingerprints of the tokens on file — what `trowel pair --list` shows.
///
/// # Errors
/// If the table cannot be read.
pub fn list(path: &Path) -> anyhow::Result<Vec<String>> {
    Ok(Tokens::load(path)
        .with_context(|| format!("reading {}", path.display()))?
        .fingerprints())
}

/// A short label for a token: enough to name it, not enough to be it.
#[must_use]
pub fn fingerprint(token: &str) -> String {
    tendrix_hub_api::auth::fingerprint(token)
}

/// Removes the token with this fingerprint.
///
/// # Errors
/// If the table cannot be read or written, or nothing matched — the last
/// being an error rather than a silent success, because "revoked" and "there
/// was nothing to revoke" are different answers to someone who has lost a
/// phone.
pub fn revoke(path: &Path, fingerprint: &str) -> anyhow::Result<()> {
    let mut tokens = Tokens::load(path).with_context(|| format!("reading {}", path.display()))?;
    anyhow::ensure!(
        tokens.revoke_by_fingerprint(fingerprint),
        "no token with fingerprint {fingerprint}"
    );
    tokens
        .save(path)
        .with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

/// The SHA-256 of the hub's API certificate, as `AB:CD:…`, or `None` if
/// hub-api has not created one yet.
///
/// # Errors
/// If the certificate exists but cannot be read.
pub fn hub_fingerprint(var: &Path) -> anyhow::Result<Option<String>> {
    use sha2::{Digest, Sha256};
    // The same path hub-api serves from (`CertPaths::under`).
    let path = tendrix_hub_common::paths::api_cert(var);
    let der = match std::fs::read(&path) {
        Ok(der) => der,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    Ok(Some(
        Sha256::digest(&der)
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(":"),
    ))
}
