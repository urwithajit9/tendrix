//! HTTPS on `:8443` and the mDNS advertisement (HUB-060, SEC-002).
//!
//! ## Why a self-signed certificate, and what it is worth
//!
//! The hub has no public name and no reachable address, so no public CA can
//! issue for it. The certificate is generated on first boot and kept; the app
//! pins it when it pairs, and after that a different certificate means a
//! different hub — which is exactly the property that matters on a network
//! where anything can claim an mDNS name.
//!
//! So TLS here buys confidentiality on the LAN and continuity of identity. It
//! does **not** buy authentication of a client, which is what the bearer token
//! is for (HUB-061), and it is not what keeps a valve shut — that is Heartwood.
//!
//! The certificate never exists as PEM. `rcgen` produces DER and `rustls`
//! consumes DER, so the private key is one fewer text file to leak into a
//! support bundle (HUB-073), and the crate that parses PEM — which is
//! unmaintained (DEVELOPMENT.md finding 20) — stays out of the dependency tree.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context as _;
use axum::Router;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

/// How long a generated certificate is valid. Ten years: a hub that stopped
/// answering because its certificate expired would look exactly like a hub
/// that had died, and renewing one needs a person on the local network.
const CERT_YEARS: i32 = 10;

/// Where the certificate and key live, under `/var/lib/tendrix`.
#[derive(Debug, Clone)]
pub struct CertPaths {
    pub cert_der: PathBuf,
    pub key_der: PathBuf,
}

impl CertPaths {
    #[must_use]
    pub fn under(var: &Path) -> Self {
        Self {
            cert_der: tendrix_hub_common::paths::api_cert(var),
            key_der: tendrix_hub_common::paths::api_key(var),
        }
    }
}

/// The certificate and key, generated on first boot and reused thereafter.
///
/// Reused rather than regenerated because a paired app has pinned it: a new
/// certificate on every restart would make every restart look like an attack,
/// and teach people to click through the warning.
///
/// # Errors
/// If the files cannot be read, generated or written.
pub fn load_or_create_identity(
    paths: &CertPaths,
    site_id: &str,
) -> anyhow::Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)> {
    if let (Ok(cert), Ok(key)) = (
        std::fs::read(&paths.cert_der),
        std::fs::read(&paths.key_der),
    ) {
        tracing::info!(path = %paths.cert_der.display(), "using the existing certificate");
        return Ok((
            vec![CertificateDer::from(cert)],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)),
        ));
    }

    tracing::info!("generating a certificate for this hub");
    let mut params =
        rcgen::CertificateParams::new(subject_names(site_id)).context("certificate parameters")?;
    params.distinguished_name = {
        let mut dn = rcgen::DistinguishedName::new();
        dn.push(rcgen::DnType::CommonName, format!("Tendrix hub {site_id}"));
        dn.push(rcgen::DnType::OrganizationName, "Tendrix");
        dn
    };
    params.not_after = rcgen::date_time_ymd(time_now_year().saturating_add(CERT_YEARS), 1, 1);
    let key = rcgen::KeyPair::generate().context("key pair")?;
    let cert = params
        .self_signed(&key)
        .context("self-signed certificate")?;

    let cert_der = cert.der().to_vec();
    let key_der = key.serialize_der();
    write_private(&paths.cert_der, &cert_der)?;
    write_private(&paths.key_der, &key_der)?;

    Ok((
        vec![CertificateDer::from(cert_der)],
        PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_der)),
    ))
}

/// Names the certificate is valid for. `.local` because that is what mDNS
/// resolves to, plus the loopback addresses so Trowel can talk to the API on
/// the hub itself without a name at all.
fn subject_names(site_id: &str) -> Vec<String> {
    vec![
        format!("{site_id}.local"),
        "tendrix.local".to_owned(),
        "localhost".to_owned(),
        "127.0.0.1".to_owned(),
        "::1".to_owned(),
    ]
}

fn time_now_year() -> i32 {
    // Good enough for a not-after ten years out; the hub's clock may not be
    // set yet on first boot, and a certificate dated 1970 would be rejected.
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let years = i32::try_from(secs / (365 * 24 * 3600)).unwrap_or(55);
    (1970 + years).max(2025)
}

fn write_private(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    use std::io::Write as _;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let tmp = path.with_extension("tmp");
    {
        let mut f =
            std::fs::File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

/// Serves `router` over HTTPS until `shutdown` resolves.
///
/// # Errors
/// If the port cannot be bound or TLS cannot be configured.
pub async fn serve_tls(
    addr: SocketAddr,
    router: Router,
    certs: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
    shutdown: impl core::future::Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    let mut config = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .context("TLS configuration")?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    let acceptor = TlsAcceptor::from(Arc::new(config));

    let listener = TcpListener::bind(addr)
        .await
        .with_context(|| format!("binding {addr}"))?;
    tracing::info!(%addr, "the local API is listening");

    let mut shutdown = Box::pin(shutdown);

    loop {
        let (stream, peer) = tokio::select! {
            () = &mut shutdown => {
                tracing::info!("the local API is shutting down");
                return Ok(());
            }
            accepted = listener.accept() => match accepted {
                Ok(v) => v,
                Err(e) => {
                    // A failed accept is one client's problem, not the
                    // service's: a hub that stopped listening because a
                    // connection was reset would be trivially deniable.
                    tracing::warn!(error = %e, "could not accept a connection");
                    continue;
                }
            },
        };

        let acceptor = acceptor.clone();
        let router = router.clone();
        tokio::spawn(async move {
            let tls = match acceptor.accept(stream).await {
                Ok(t) => t,
                Err(e) => {
                    // Debug, not warn: a browser probing the port, or the app
                    // refusing a certificate it has not pinned, is ordinary.
                    tracing::debug!(error = %e, %peer, "TLS handshake failed");
                    return;
                }
            };
            let io = hyper_util::rt::TokioIo::new(tls);
            let service = hyper_util::service::TowerToHyperService::new(router);
            if let Err(e) = hyper::server::conn::http1::Builder::new()
                .serve_connection(io, service)
                .await
            {
                tracing::debug!(error = %e, %peer, "connection ended");
            }
        });
    }
}

/// Advertises the API as `_tendrix._tcp` so the app can find the hub without
/// being told an address (HUB-060).
///
/// The returned daemon must be kept alive: dropping it withdraws the
/// advertisement.
///
/// # Errors
/// If the mDNS responder cannot be started or the service cannot be registered.
pub fn advertise(site_id: &str, port: u16) -> anyhow::Result<mdns_sd::ServiceDaemon> {
    let daemon = mdns_sd::ServiceDaemon::new().context("starting the mDNS responder")?;
    let host = format!("{site_id}.local.");
    let service = mdns_sd::ServiceInfo::new(
        crate::SERVICE_TYPE,
        site_id,
        &host,
        (),
        port,
        // TXT records, so the app knows what it found before connecting.
        &[("api", "local/v1"), ("site", site_id)][..],
    )
    .context("describing the service")?
    .enable_addr_auto();
    daemon
        .register(service)
        .context("registering the mDNS service")?;
    tracing::info!(%host, port, "advertised over mDNS");
    Ok(daemon)
}
