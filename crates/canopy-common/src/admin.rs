//! `/healthz` and `/metrics`, and the probe that reads them (CLD-006).
//!
//! Every container in the stack has a healthcheck, because `docker compose
//! ps` showing "healthy" for a process that is wedged is worse than showing
//! nothing. For the three Rust services the check is this module: the
//! container runs its own binary with `health`, which connects to the admin
//! address and asks.
//!
//! The probe is deliberately a few lines of HTTP over a `TcpStream` rather
//! than an HTTP client crate, and the image needs no `curl`: the healthcheck
//! is then the same code, built at the same time, as the server it checks.
//!
//! `/healthz` is liveness *and* readiness: the process is running, and the
//! dependency it registered — since P3-T02, its database — answers. A
//! service with nothing registered is simply alive, which is right for one
//! that depends on nothing. Claiming more than is checked is how a
//! healthcheck becomes decoration; so is checking less than the service
//! needs.

use std::fmt;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::{header, StatusCode};
use axum::routing::get;
use axum::Router;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::metrics::Metrics;

/// What a service checks before calling itself healthy.
type Check = Arc<
    dyn Fn() -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>> + Send + Sync + 'static,
>;

/// The dependency a service needs in order to be doing its job.
///
/// Empty until a service registers something, which is right for a process
/// that depends on nothing — but a Canopy service holds a database, and one
/// that cannot reach it is not healthy however well its own event loop is
/// turning. Without this, `docker compose ps` would show six green
/// containers around a dead PostgreSQL.
#[derive(Clone, Default)]
pub struct Readiness(Arc<Mutex<Option<Check>>>);

impl fmt::Debug for Readiness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let registered = self.0.lock().is_ok_and(|c| c.is_some());
        f.debug_struct("Readiness")
            .field("registered", &registered)
            .finish()
    }
}

impl Readiness {
    /// Register the check. Called once, by the service, as soon as it has
    /// the thing being checked.
    pub fn set<F, Fut>(&self, check: F)
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), String>> + Send + 'static,
    {
        let boxed: Check = Arc::new(move || Box::pin(check()));
        match self.0.lock() {
            Ok(mut slot) => *slot = Some(boxed),
            Err(poisoned) => *poisoned.into_inner() = Some(boxed),
        }
    }

    /// Run the check. A service with none registered is ready.
    ///
    /// # Errors
    /// Whatever the registered check said was wrong, for the response body.
    pub async fn check(&self) -> Result<(), String> {
        let check = match self.0.lock() {
            Ok(slot) => slot.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        match check {
            Some(check) => check().await,
            None => Ok(()),
        }
    }
}

/// The admin state: what to report, and what to report about.
type Admin = (Metrics, Readiness);

/// The admin router: `/healthz` and `/metrics`, and nothing else.
pub fn router(metrics: Metrics, readiness: Readiness) -> Router {
    Router::new()
        .route(
            "/healthz",
            get(
                |axum::extract::State((_, r)): axum::extract::State<Admin>| async move {
                    match r.check().await {
                        Ok(()) => (StatusCode::OK, "ok\n".to_owned()),
                        Err(why) => (StatusCode::SERVICE_UNAVAILABLE, format!("{why}\n")),
                    }
                },
            ),
        )
        .route(
            "/metrics",
            get(
                |axum::extract::State((m, _)): axum::extract::State<Admin>| async move {
                    (
                        [(
                            header::CONTENT_TYPE,
                            "text/plain; version=0.0.4; charset=utf-8",
                        )],
                        m.render(),
                    )
                },
            ),
        )
        .with_state((metrics, readiness))
}

/// Serve the admin endpoints on an already-bound listener until `shutdown`.
///
/// # Errors
/// If the accept loop fails.
pub async fn serve_on<S>(
    listener: TcpListener,
    metrics: Metrics,
    readiness: Readiness,
    shutdown: S,
) -> std::io::Result<()>
where
    S: Future<Output = ()> + Send + 'static,
{
    axum::serve(listener, router(metrics, readiness))
        .with_graceful_shutdown(shutdown)
        .await
}

/// Bind `addr` and serve the admin endpoints until `shutdown`.
///
/// # Errors
/// If the address cannot be bound, or the accept loop fails.
pub async fn serve<S>(
    addr: SocketAddr,
    metrics: Metrics,
    readiness: Readiness,
    shutdown: S,
) -> std::io::Result<()>
where
    S: Future<Output = ()> + Send + 'static,
{
    let listener = TcpListener::bind(addr).await?;
    tracing::info!(%addr, "admin endpoints on /healthz and /metrics");
    serve_on(listener, metrics, readiness, shutdown).await
}

#[derive(Debug, thiserror::Error)]
pub enum ProbeError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("timed out after {0:?}")]
    TimedOut(Duration),
    #[error("the response was not HTTP: {0:?}")]
    NotHttp(String),
    #[error("/healthz answered {0}")]
    Unhealthy(u16),
}

/// Ask a running service whether it is alive. This is the container's
/// healthcheck.
///
/// # Errors
/// If the service cannot be reached, does not answer in time, or answers
/// with anything but 200.
pub async fn probe(addr: SocketAddr, timeout: Duration) -> Result<(), ProbeError> {
    let (status, _body) = http_get(addr, "/healthz", timeout).await?;
    if status == 200 {
        Ok(())
    } else {
        Err(ProbeError::Unhealthy(status))
    }
}

/// One HTTP/1.0 POST of a JSON body, returning the status and the body.
///
/// Here rather than in an HTTP client crate for the same reason as
/// [`http_get`]: the only things Canopy speaks plain HTTP to are on its own
/// Compose network — the broker's management API and its own healthcheck —
/// and a client crate for that would bring a TLS stack for connections
/// that never leave the host.
///
/// `authorization` is the whole header value, so the caller decides the
/// scheme; this function never sees a credential it has to understand.
///
/// # Errors
/// If the connection fails, times out, or the response is not HTTP.
pub async fn http_post_json(
    host: &str,
    path: &str,
    authorization: Option<&str>,
    body: &[u8],
    timeout: Duration,
) -> Result<(u16, String), ProbeError> {
    let auth = authorization.map_or_else(String::new, |a| format!("Authorization: {a}\r\n"));
    let head = format!(
        "POST {path} HTTP/1.0\r\nHost: {host}\r\n{auth}\
         Content-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );

    let exchange = async {
        let mut stream = TcpStream::connect(host).await?;
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(body).await?;
        stream.flush().await?;
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await?;
        Ok::<_, std::io::Error>(response)
    };

    let response = tokio::time::timeout(timeout, exchange)
        .await
        .map_err(|_| ProbeError::TimedOut(timeout))??;
    parse(&String::from_utf8_lossy(&response))
}

/// One HTTP/1.0 GET, returning the status and the body.
///
/// HTTP/1.0 with `Connection: close` so the server closes when it is done and
/// the body is simply everything up to EOF — no chunked decoding, no
/// keep-alive, nothing to get subtly wrong.
///
/// # Errors
/// If the connection fails, times out, or the response is not HTTP.
pub async fn http_get(
    addr: SocketAddr,
    path: &str,
    timeout: Duration,
) -> Result<(u16, String), ProbeError> {
    let request = format!("GET {path} HTTP/1.0\r\nHost: {addr}\r\nConnection: close\r\n\r\n");

    let exchange = async {
        let mut stream = TcpStream::connect(addr).await?;
        stream.write_all(request.as_bytes()).await?;
        stream.flush().await?;
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await?;
        Ok::<_, std::io::Error>(response)
    };

    let response = tokio::time::timeout(timeout, exchange)
        .await
        .map_err(|_| ProbeError::TimedOut(timeout))??;
    parse(&String::from_utf8_lossy(&response))
}

fn parse(response: &str) -> Result<(u16, String), ProbeError> {
    let (head, body) = response
        .split_once("\r\n\r\n")
        .map_or((response, ""), |(h, b)| (h, b));
    let status_line = head.lines().next().unwrap_or_default();
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| ProbeError::NotHttp(status_line.to_owned()))?;
    Ok((status, body.to_owned()))
}
