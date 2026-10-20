//! `trowel enrol` — joining a hub to Canopy (CLD-002, CLD-003, HUB-050).
//!
//! One POST and four files. The POST is the easy half; what matters is
//! what the hub keeps, because it is the hub's identity and the list of
//! who it believes, and both are quiet when wrong. A key readable by
//! every service on the box works perfectly. A hub that trusts the
//! public roots connects happily to whoever holds a certificate for the
//! broker's name.
//!
//! Enrolment is also the only moment a hub can safely learn a trust
//! anchor: the call goes to Canopy's REST API over HTTPS, authenticated
//! by the public web PKI, so the root that comes back is as trustworthy
//! as that connection. Afterwards there is no such moment — which is
//! why nothing here will overwrite an identity that already exists.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// What `POST /v1/devices/enroll` answers.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Enrolled {
    pub device_id: String,
    pub site_id: String,
    /// The leaf, in PEM.
    pub certificate: String,
    /// The intermediate that signed it.
    pub chain: String,
    /// The authority to pin (HUB-050).
    pub root: String,
    /// CLD-003, Ed25519, hex.
    pub command_signing_key: String,
}

#[derive(Debug, thiserror::Error)]
pub enum EnrolError {
    #[error("this hub has already enrolled; {0} exists")]
    Already(String),
    #[error("Canopy's answer has no {0}")]
    Missing(&'static str),
    #[error("Canopy's answer is not usable: {0}")]
    Unusable(String),
    #[error("{path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
}

/// Writes everything a hub needs to reach Canopy, and nothing if any of
/// it is unusable.
///
/// Checked before the first file is written, so a reply that cannot be
/// used leaves no half-enrolled hub behind — the state that is hardest
/// to reason about later, because `canopy.toml` exists and the
/// certificate beside it does not.
///
/// # Errors
/// If the hub has already enrolled, if the reply is missing or malformed,
/// or if a file cannot be written.
pub fn store(
    etc: &Path,
    var: &Path,
    endpoint: &str,
    reply: &Enrolled,
    private_key_pem: &str,
) -> Result<(), EnrolError> {
    let config = etc.join("canopy.toml");
    if config.exists() {
        // The old certificate stays valid at Canopy until it expires,
        // so overwriting would leave an identity nobody can account
        // for. Refusing makes "has this hub enrolled?" answerable.
        return Err(EnrolError::Already(config.display().to_string()));
    }

    check(&reply.certificate, "certificate")?;
    check(&reply.chain, "chain")?;
    check(&reply.root, "root")?;
    if !private_key_pem.contains("-----BEGIN") {
        return Err(EnrolError::Missing("private key"));
    }
    let toml = format!(
        "# Written by `trowel enrol`. Every value came from Canopy.\n\
         endpoint = {}\n\
         site_id = {}\n\
         device_id = {}\n\
         command_key = {}\n",
        quoted(endpoint),
        quoted(&reply.site_id),
        quoted(&reply.device_id),
        quoted(&reply.command_signing_key),
    );
    // Validated before anything is written, so a value that would stop
    // Pollen starting is found now rather than on the next boot — and
    // by the same code that will load it.
    //
    // This is the only check on the contents, deliberately. An earlier
    // version also tested the command key here and a mutation check
    // found it dead: `parse_canopy` already refuses a key that is not
    // 64 hex characters, so the second copy could only ever disagree
    // with the first, and the one that decides whether Pollen starts
    // is this one.
    tendrix_hub_common::config::parse_canopy(&toml)
        .map_err(|e| EnrolError::Unusable(e.to_string()))?;

    let dir = var.join("pollen");
    // Leaf first, then the intermediate: the order a verifier walks.
    // The root is deliberately not here — it is what the hub believes,
    // not what it presents, and a trust anchor sent to the broker on
    // every connection is both useless and confusing.
    write(
        &dir.join("device.crt"),
        &format!("{}{}", reply.certificate, reply.chain),
        0o644,
    )?;
    write(&dir.join("canopy-root.crt"), &reply.root, 0o644)?;
    // The hub's identity. Anything that can read this can be this hub.
    write(&dir.join("device.key"), private_key_pem, 0o600)?;
    write(&config, &toml, 0o640)?;
    Ok(())
}

fn check(pem: &str, what: &'static str) -> Result<(), EnrolError> {
    if pem.contains("-----BEGIN CERTIFICATE-----") {
        Ok(())
    } else {
        Err(EnrolError::Missing(what))
    }
}

/// A TOML string, with the few characters that would end it escaped.
///
/// Every value here came from Canopy over TLS, so this is not a trust
/// boundary — but a site name with a quote in it would produce a file
/// that does not parse, and the hub would fail to start with a syntax
/// error nobody could place.
fn quoted(value: &str) -> String {
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

fn write(path: &Path, body: &str, mode: u32) -> Result<(), EnrolError> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;

    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(mode)
        .open(path)
        .map_err(|source| EnrolError::Io {
            path: path.display().to_string(),
            source,
        })?;
    file.write_all(body.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|source| EnrolError::Io {
            path: path.display().to_string(),
            source,
        })
}

// ---------------------------------------------------------------------------
// The call
// ---------------------------------------------------------------------------

/// Whether this URL may be used to enrol.
///
/// HTTPS, or plain HTTP to this machine. Enrolment carries a claim
/// token one way and a trust anchor the other, and substituting the
/// anchor is not a subtle attack: every connection the hub makes
/// afterwards is checked against whatever it was told here. Over plain
/// HTTP to a remote host, anyone on the path can supply it.
///
/// Loopback is the exception because there is no path to be on, and
/// `make canopy-dev` serves Caddy on `localhost:8080` — the same
/// reasoning browsers use in treating localhost as a secure context.
///
/// # Errors
/// If the scheme is not `https` and the host is not loopback.
pub fn check_api_url(url: &str) -> Result<(), EnrolError> {
    if url.starts_with("https://") {
        return Ok(());
    }
    let Some(rest) = url.strip_prefix("http://") else {
        return Err(EnrolError::Unusable(format!("{url} is not an http(s) URL")));
    };
    // The authority, without any path, and without the port.
    let authority = rest.split('/').next().unwrap_or_default();
    let host = match authority.strip_prefix('[') {
        // An IPv6 literal, where the colons are part of the address.
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => authority.split(':').next().unwrap_or_default(),
    };
    // Whole-host comparison, not a prefix: `localhost.evil.example` is
    // somebody else's machine.
    if matches!(host, "localhost" | "127.0.0.1" | "::1") {
        return Ok(());
    }
    Err(EnrolError::Unusable(format!(
        "{url} is plain HTTP to a remote host; enrolment carries a claim \
         token and the authority this hub will pin, so it needs https"
    )))
}

/// Makes a key and a CSR, asks Canopy for a certificate, and returns
/// both halves.
///
/// HTTPS, verified against the platform's trust store: this is the one
/// Tendrix connection authenticated by somebody else's PKI, and it is
/// what makes the root that comes back worth pinning. A hub that
/// skipped the check here would accept an authority from anyone on the
/// path, and everything after enrolment would be built on it.
///
/// # Errors
/// If the key cannot be made, Canopy cannot be reached, or it refuses.
pub async fn ask(
    api_base: &str,
    claim_token: &str,
    name: &str,
) -> Result<(Enrolled, String), EnrolError> {
    check_api_url(api_base)?;
    let key = rcgen::KeyPair::generate()
        .map_err(|e| EnrolError::Unusable(format!("cannot make a key: {e}")))?;
    let csr = rcgen::CertificateParams::default()
        .serialize_request(&key)
        .and_then(|r| r.pem())
        .map_err(|e| EnrolError::Unusable(format!("cannot make a CSR: {e}")))?;

    let body = serde_json::json!({
        "claim_token": claim_token,
        "csr": csr,
        "kind": "hub",
        "name": name,
    });
    let body = serde_json::to_vec(&body).map_err(|e| EnrolError::Unusable(e.to_string()))?;

    let answer = post_json(api_base, "/v1/devices/enroll", &body).await?;
    let enrolled: Enrolled = serde_json::from_slice(&answer)
        .map_err(|e| EnrolError::Unusable(format!("{e}: {}", String::from_utf8_lossy(&answer))))?;

    // The key never goes to Canopy and never leaves this function
    // except to be written with mode 600.
    Ok((enrolled, key.serialize_pem()))
}

/// One JSON POST over HTTPS, with the answer's body on success.
///
/// `reqwest` with `rustls-tls-native-roots` — the platform's trust
/// store, because Canopy's REST API is behind Caddy with a
/// publicly-trusted certificate. This is the only place in Tendrix
/// that trusts the public PKI, and it is the right place: the device
/// CA cannot authenticate a hub's *first* call, since learning that CA
/// is what the call is for.
async fn post_json(api_base: &str, path: &str, body: &[u8]) -> Result<Vec<u8>, EnrolError> {
    let url = format!("{}{path}", api_base.trim_end_matches('/'));
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|e| EnrolError::Unusable(e.to_string()))?;

    let answer = client
        .post(&url)
        .header("content-type", "application/json")
        .body(body.to_vec())
        .send()
        .await
        .map_err(|e| EnrolError::Unusable(format!("{url}: {e}")))?;

    let status = answer.status();
    let bytes = answer
        .bytes()
        .await
        .map_err(|e| EnrolError::Unusable(e.to_string()))?;
    if !status.is_success() {
        // The body is an RFC 9457 problem, which says which of
        // "expired", "already used" and "not a CSR" it was. Passed
        // through rather than summarised: the person running this is
        // standing next to the hub and can act on the difference.
        return Err(EnrolError::Unusable(format!(
            "Canopy answered {status}: {}",
            String::from_utf8_lossy(&bytes)
        )));
    }
    Ok(bytes.to_vec())
}
