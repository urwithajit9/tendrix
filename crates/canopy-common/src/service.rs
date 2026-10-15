//! Running a Canopy service.
//!
//! All three binaries do the same thing around the edges: parse one
//! argument, read the environment, serve `/healthz` and `/metrics`, and stop
//! cleanly on `SIGTERM`. Only the middle differs, so only the middle is in
//! `canopy-api`, `canopy-ingest` and `canopy-workers`.
//!
//! The second argument form — `canopy-api health` — is the container's
//! healthcheck (CLD-006). Having the service check itself means the runtime
//! image needs no `curl` and the check cannot drift away from the server.

use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use crate::admin::{self, probe, ProbeError, Readiness};
use crate::config::{Config, ConfigError};
use crate::metrics::Metrics;
use crate::telemetry;

/// How long the healthcheck waits. Compose's own `timeout` is the real
/// limit; this is here so the process cannot hang forever if the socket
/// accepts and then goes quiet.
const HEALTH_TIMEOUT: Duration = Duration::from_secs(5);

/// What the binary was asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Run the service (the default).
    Serve,
    /// Check that a running copy of this service is alive, and exit.
    Health,
}

impl Command {
    /// Parse the arguments after the program name.
    ///
    /// # Errors
    /// Returns the offending argument if it is not a command.
    pub fn parse<I>(args: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = String>,
    {
        match args.into_iter().next() {
            None => Ok(Self::Serve),
            Some(a) if a == "serve" => Ok(Self::Serve),
            Some(a) if a == "health" => Ok(Self::Health),
            Some(other) => Err(format!(
                "`{other}` is not a command; use `serve` or `health`"
            )),
        }
    }
}

/// Where to connect in order to probe a service that is *bound* to `addr`.
///
/// `0.0.0.0` and `::` mean "every interface" to `bind` and nothing useful to
/// `connect`, so they become loopback. Anything else is left as it is.
#[must_use]
pub fn probe_target(addr: SocketAddr) -> SocketAddr {
    let ip = match addr.ip() {
        IpAddr::V4(v4) if v4.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(v6) if v6.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        other => other,
    };
    SocketAddr::new(ip, addr.port())
}

#[derive(Debug, thiserror::Error)]
pub enum ServiceError {
    #[error("{0}")]
    Usage(String),
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error("this service is not healthy: {0}")]
    Unhealthy(#[from] ProbeError),
    #[error("the admin server stopped: {0}")]
    Admin(#[source] std::io::Error),
    #[error("{0}")]
    Failed(#[source] Box<dyn std::error::Error + Send + Sync>),
}

/// The whole life of a Canopy binary.
///
/// `work` is the service's own job. It is handed a [`Readiness`] to register
/// what it depends on — since P3-T02 every Canopy service has a database, and
/// one that cannot reach it must not report healthy. It is expected not to
/// finish on its own; returning `Ok` ends the process as cleanly as a
/// `SIGTERM` would, and returning an error fails the container, which is what
/// a failed migration or an unreachable database at startup should do.
///
/// # Errors
/// If the arguments or the environment are wrong, if the health check fails,
/// if the admin server cannot bind its address, or if `work` fails.
pub async fn run<F, Fut>(
    service: &'static str,
    version: &'static str,
    work: F,
) -> Result<(), ServiceError>
where
    F: FnOnce(Config, Metrics, Readiness) -> Fut,
    Fut: Future<Output = Result<(), Box<dyn std::error::Error + Send + Sync>>>,
{
    let command = Command::parse(std::env::args().skip(1)).map_err(ServiceError::Usage)?;
    let config = Config::from_env(service)?;

    if command == Command::Health {
        // No logging setup here: the healthcheck runs every ten seconds for
        // the life of the container, and a line each time would bury the
        // service's own output.
        return Ok(probe(probe_target(config.admin_addr), HEALTH_TIMEOUT).await?);
    }

    telemetry::init(service);
    let metrics = Metrics::new(service, version);

    let readiness = Readiness::default();
    let (stop_admin, admin_stopped) = tokio::sync::watch::channel(false);
    let mut admin = Box::pin(admin::serve(
        config.admin_addr,
        metrics.clone(),
        readiness.clone(),
        {
            let mut admin_stopped = admin_stopped.clone();
            async move {
                let _ = admin_stopped.changed().await;
            }
        },
    ));

    let work = work(config, metrics, readiness);
    tokio::pin!(work);

    let outcome = tokio::select! {
        // If the admin server cannot bind, the container must fail rather
        // than run without a healthcheck anybody can read.
        result = &mut admin => return result.map_err(ServiceError::Admin),
        () = crate::shutdown_signal() => {
            tracing::info!("stopping");
            Ok(())
        }
        result = &mut work => match result {
            Ok(()) => {
                tracing::info!("the service finished");
                Ok(())
            }
            Err(e) => Err(ServiceError::Failed(e)),
        },
    };

    let _ = stop_admin.send(true);
    admin.await.map_err(ServiceError::Admin)?;
    outcome
}
