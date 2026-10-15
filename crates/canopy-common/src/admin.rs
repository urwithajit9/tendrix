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
//! What `/healthz` means today is *liveness* — the process is running and its
//! runtime can still accept a connection and answer. It is not readiness:
//! checking that the database answers needs a database connection, which
//! arrives with P3-T02, and claiming more than is checked is how a
//! healthcheck becomes decoration.

use std::future::Future;
use std::net::SocketAddr;
use std::time::Duration;

use axum::http::header;
use axum::routing::get;
use axum::Router;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::metrics::Metrics;

/// The admin router: `/healthz` and `/metrics`, and nothing else.
pub fn router(metrics: Metrics) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok\n" }))
        .route(
            "/metrics",
            get(
                |axum::extract::State(m): axum::extract::State<Metrics>| async move {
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
        .with_state(metrics)
}

/// Serve the admin endpoints on an already-bound listener until `shutdown`.
///
/// # Errors
/// If the accept loop fails.
pub async fn serve_on<S>(
    listener: TcpListener,
    metrics: Metrics,
    shutdown: S,
) -> std::io::Result<()>
where
    S: Future<Output = ()> + Send + 'static,
{
    axum::serve(listener, router(metrics))
        .with_graceful_shutdown(shutdown)
        .await
}

/// Bind `addr` and serve the admin endpoints until `shutdown`.
///
/// # Errors
/// If the address cannot be bound, or the accept loop fails.
pub async fn serve<S>(addr: SocketAddr, metrics: Metrics, shutdown: S) -> std::io::Result<()>
where
    S: Future<Output = ()> + Send + 'static,
{
    let listener = TcpListener::bind(addr).await?;
    tracing::info!(%addr, "admin endpoints on /healthz and /metrics");
    serve_on(listener, metrics, shutdown).await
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
    let response = String::from_utf8_lossy(&response).into_owned();

    let (head, body) = response
        .split_once("\r\n\r\n")
        .map_or((response.as_str(), ""), |(h, b)| (h, b));
    let status_line = head.lines().next().unwrap_or_default();
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| ProbeError::NotHttp(status_line.to_owned()))?;

    Ok((status, body.to_owned()))
}
