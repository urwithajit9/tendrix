//! The TLS the hub speaks to Canopy (HUB-050, SEC-002).
//!
//! One `ClientConfig`, built from what enrolment handed the hub: its own
//! certificate and key, and Canopy's root. Three things it does that the
//! defaults do not.
//!
//! **It pins Canopy's root.** Not the system trust store, not webpki's
//! bundled roots — the single authority this hub enrolled with. A
//! broker is reached by name and a name is not a secret, so a publicly
//! trusted certificate for that name would otherwise be enough to stand
//! in front of it.
//!
//! **It presents the device certificate**, which is the half of mTLS
//! that fails silently: against a broker that does not ask, a hub
//! without a client certificate connects perfectly well.
//!
//! **It reads PEM without `rustls-pemfile`**, which is unmaintained and
//! carries RUSTSEC-2025-0134 — the same reason `hub-api` keeps its
//! certificates in DER. Enrolment answers in PEM (CLD-002), so something
//! has to decode it; thirty lines here is cheaper than the advisory.

use base64::Engine as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

#[derive(Debug, thiserror::Error)]
pub enum TlsError {
    #[error("no PEM block found")]
    NoPem,
    #[error("a PEM block is not closed")]
    Unterminated,
    #[error("a PEM block is not base64: {source}")]
    Base64 {
        #[source]
        source: base64::DecodeError,
    },
    #[error("the certificate chain is empty")]
    NoCertificate,
    #[error("no private key found")]
    NoKey,
    #[error("Canopy's root is not a usable certificate: {source}")]
    Root {
        #[source]
        source: rustls::Error,
    },
    #[error("the device certificate and key are not a usable identity: {source}")]
    Identity {
        #[source]
        source: rustls::Error,
    },
}

/// Every PEM block's body, decoded, in the order they appear.
///
/// Deliberately indifferent to the label: a chain from enrolment is
/// `CERTIFICATE` blocks and a key is `PRIVATE KEY`, and the callers here
/// already know which they asked for. Text between and around blocks is
/// ignored, because issuers put human-readable summaries there.
///
/// # Errors
/// If there is no block, if one is not closed, or if a body is not
/// base64. Never an empty answer: "nothing here" is a failure, not a
/// chain of length zero that something later treats as fine.
pub fn der_from_pem(pem: &str) -> Result<Vec<Vec<u8>>, TlsError> {
    const BEGIN: &str = "-----BEGIN ";
    const END: &str = "-----END ";

    let mut out = Vec::new();
    let mut body: Option<String> = None;
    for line in pem.lines() {
        let line = line.trim();
        if line.starts_with(BEGIN) {
            // A second BEGIN before the first block closed. Resetting
            // here is what the first version did, and it means a
            // damaged certificate followed by a whole one is silently
            // reduced to the whole one — a chain quietly shorter than
            // the file it came from, and a hub presenting an identity
            // nobody chose.
            if body.is_some() {
                return Err(TlsError::Unterminated);
            }
            body = Some(String::new());
        } else if line.starts_with(END) {
            let Some(b64) = body.take() else { continue };
            let der = base64::engine::general_purpose::STANDARD
                .decode(b64.as_bytes())
                .map_err(|source| TlsError::Base64 { source })?;
            out.push(der);
        } else if let Some(b) = body.as_mut() {
            b.push_str(line);
        }
    }
    if body.is_some() {
        return Err(TlsError::Unterminated);
    }
    if out.is_empty() {
        return Err(TlsError::NoPem);
    }
    Ok(out)
}

/// The TLS the hub uses for HUB-050.
///
/// `certificate_pem` may be the leaf alone or the leaf followed by its
/// chain, which is what enrolment returns.
///
/// # Errors
/// If any of the three is not readable PEM, if Canopy's root is not a
/// certificate `rustls` will trust, or if the key does not go with the
/// certificate.
pub fn client_config(
    certificate_pem: &str,
    key_pem: &str,
    canopy_root_pem: &str,
) -> Result<rustls::ClientConfig, TlsError> {
    let chain: Vec<CertificateDer<'static>> = der_from_pem(certificate_pem)?
        .into_iter()
        .map(CertificateDer::from)
        .collect();
    if chain.is_empty() {
        return Err(TlsError::NoCertificate);
    }

    let key_der = der_from_pem(key_pem)?
        .into_iter()
        .next()
        .ok_or(TlsError::NoKey)?;
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_der));

    let mut roots = rustls::RootCertStore::empty();
    for der in der_from_pem(canopy_root_pem)? {
        roots
            .add(CertificateDer::from(der))
            .map_err(|source| TlsError::Root { source })?;
    }

    rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_client_auth_cert(chain, key)
        .map_err(|source| TlsError::Identity { source })
}
