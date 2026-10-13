//! The fault-injection control API (spec 10 §10.1).
//!
//! A deliberately tiny HTTP/1.1 handler rather than a web framework. devsim is
//! a development tool that never ships, the surface is five fixed paths on
//! loopback, and pulling `axum` and `hyper` into the tree to serve them would
//! add more dependency than it saves code. `hub-api` (P1-T12) is where the real
//! HTTP server belongs.
//!
//! Bound to loopback only. It can open valves by proxy — injecting a stuck
//! valve is, from the garden's point of view, water on the floor — so it must
//! not be reachable from the network.

use std::net::SocketAddr;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tracing::{info, warn};

use crate::{Inject, Shared};

/// Serves the control API until the process ends.
///
/// # Errors
/// If the port cannot be bound.
pub async fn serve(sim: Shared, addr: SocketAddr) -> anyhow::Result<()> {
    anyhow::ensure!(
        addr.ip().is_loopback(),
        "the devsim control API injects faults and must stay on loopback, not {addr}"
    );
    let listener = TcpListener::bind(addr).await?;
    info!(%addr, "devsim control API");
    loop {
        let (stream, _) = listener.accept().await?;
        let sim = sim.clone();
        tokio::spawn(async move {
            if let Err(e) = handle(stream, sim).await {
                warn!(error = %e, "control request failed");
            }
        });
    }
}

async fn handle(mut stream: TcpStream, sim: Shared) -> anyhow::Result<()> {
    let mut buf = [0_u8; 1024];
    let n = stream.read(&mut buf).await?;
    let request = String::from_utf8_lossy(buf.get(..n).unwrap_or_default()).into_owned();
    let line = request.lines().next().unwrap_or_default();
    let mut parts = line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));

    let (status, body) = match (method, path) {
        ("POST", "/faults/leak") => apply(&sim, Inject::Leak, "leak injected").await,
        ("POST", "/faults/stuck-valve") => {
            apply(&sim, Inject::StuckValve, "stuck valve injected").await
        }
        ("POST", "/faults/stem-offline") => apply(&sim, Inject::StemOffline, "stem offline").await,
        ("POST", "/faults/stem-online") => apply(&sim, Inject::StemOnline, "stem online").await,
        ("POST", "/repair") => apply(&sim, Inject::Repair, "repaired").await,
        ("GET", "/status") => {
            let s = sim.lock().await;
            (
                200,
                format!(
                    "{{\"now\":{},\"open_outputs\":{},\"beds\":{}}}",
                    s.now().0,
                    s.open_outputs(),
                    s.world().beds.len()
                ),
            )
        }
        _ => (404, "unknown endpoint".to_owned()),
    };

    let response = format!(
        "HTTP/1.1 {status} {}\r\n\
         content-type: application/json\r\n\
         content-length: {}\r\n\
         connection: close\r\n\r\n{body}",
        if status == 200 { "OK" } else { "Not Found" },
        body.len()
    );
    stream.write_all(response.as_bytes()).await?;
    stream.flush().await?;
    Ok(())
}

async fn apply(sim: &Shared, what: Inject, said: &str) -> (u16, String) {
    sim.lock().await.inject(what);
    (200, format!("{{\"ok\":\"{said}\"}}"))
}
