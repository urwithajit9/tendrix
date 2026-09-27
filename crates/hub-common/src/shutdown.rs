//! Graceful shutdown on SIGTERM.
//!
//! systemd sends SIGTERM on stop and on restart. A hub service must use that
//! window rather than being killed mid-write: Heartwood persists its safety
//! state on every change (HUB-012), and a torn state file means the next start
//! is a `StateLost` lockout that only a person can clear.

use tracing::info;

/// Resolves on SIGTERM or SIGINT.
///
/// SIGINT is included so Ctrl-C during development behaves the same as a
/// systemd stop, rather than exercising a path nothing else uses.
pub async fn requested() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        // If the handler cannot be installed there is nothing sensible to fall
        // back to, so wait for Ctrl-C alone rather than returning immediately
        // and shutting the service down at once.
        let mut term = match signal(SignalKind::terminate()) {
            Ok(s) => s,
            Err(e) => {
                tracing::error!(error = %e, "cannot listen for SIGTERM");
                let _ = tokio::signal::ctrl_c().await;
                return;
            }
        };
        tokio::select! {
            _ = term.recv() => info!("SIGTERM received; shutting down"),
            _ = tokio::signal::ctrl_c() => info!("interrupted; shutting down"),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
        info!("interrupted; shutting down");
    }
}
