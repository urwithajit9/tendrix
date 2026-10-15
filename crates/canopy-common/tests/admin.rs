//! `/healthz` and `/metrics` (CLD-006).
//!
//! Two endpoints that exist for machines. The healthcheck is what Compose
//! reads to decide a container is alive, and the metrics endpoint is what a
//! Prometheus will scrape — so the thing worth pinning down is not that they
//! return 200, but that they say something, and that the probe used as the
//! container's healthcheck *fails* when the service is not there.
//!
//! A healthcheck that cannot fail is the purest form of the vacuous check
//! (DEVELOPMENT.md findings 44 and 47): every container reports healthy and
//! `docker compose ps` becomes decoration.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use tendrix_canopy_common::admin::{self, probe};
use tendrix_canopy_common::metrics::Metrics;

/// Start an admin server on an ephemeral port and return its address.
async fn start(metrics: Metrics) -> (SocketAddr, tokio::sync::oneshot::Sender<()>) {
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("local addr");
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        admin::serve_on(listener, metrics, admin::Readiness::default(), async {
            let _ = rx.await;
        })
        .await
    });
    // Give the accept loop a moment to be ready.
    tokio::time::sleep(Duration::from_millis(20)).await;
    (addr, tx)
}

async fn get(addr: SocketAddr, path: &str) -> (u16, String) {
    admin::http_get(addr, path, Duration::from_secs(5))
        .await
        .expect("request")
}

#[tokio::test]
async fn healthz_answers() {
    let (addr, _stop) = start(Metrics::new("canopy-api", "0.0.0-test")).await;
    let (status, body) = get(addr, "/healthz").await;
    assert_eq!(status, 200);
    assert!(!body.trim().is_empty(), "an empty body says nothing");
}

/// The probe is the container's healthcheck. Both halves matter and only the
/// second one is ever surprising.
#[tokio::test]
async fn the_probe_succeeds_against_a_live_service() {
    let (addr, _stop) = start(Metrics::new("canopy-api", "0.0.0-test")).await;
    probe(addr, Duration::from_secs(5))
        .await
        .expect("a running service failed its own healthcheck");
}

#[tokio::test]
async fn the_probe_fails_when_nothing_is_listening() {
    // Bind and drop, so the port is almost certainly free and nothing answers.
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);

    let result = probe(addr, Duration::from_secs(2)).await;
    assert!(
        result.is_err(),
        "the healthcheck passed with no service behind it"
    );
}

#[tokio::test]
async fn an_unknown_path_is_not_found() {
    let (addr, _stop) = start(Metrics::new("canopy-api", "0.0.0-test")).await;
    let (status, _) = get(addr, "/admin").await;
    assert_eq!(status, 404);
}

// --- metrics --------------------------------------------------------------

#[tokio::test]
async fn metrics_identify_the_service_and_version() {
    let (addr, _stop) = start(Metrics::new("canopy-ingest", "1.2.3")).await;
    let (status, body) = get(addr, "/metrics").await;
    assert_eq!(status, 200);
    assert!(
        body.contains(r#"canopy_build_info{service="canopy-ingest",version="1.2.3"} 1"#),
        "a scrape that cannot tell which service it hit is not much use:\n{body}"
    );
}

/// Prometheus rejects a metric with no `# TYPE`, and silently treats an
/// unknown one as untyped — so a renderer that forgets them produces a
/// dashboard full of nothing.
#[test]
fn every_metric_is_declared_with_help_and_type() {
    let metrics = Metrics::new("canopy-workers", "0.1.0");
    let _registered = metrics.counter("canopy_readings_total", "Readings written to the database");
    let text = metrics.render();

    let mut declared_help = Vec::new();
    let mut declared_type = Vec::new();
    let mut emitted = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("# HELP ") {
            let (name, help) = rest.split_once(' ').expect("HELP has a description");
            assert!(!help.trim().is_empty(), "{name} has an empty HELP");
            declared_help.push(name.to_owned());
        } else if let Some(rest) = line.strip_prefix("# TYPE ") {
            let (name, kind) = rest.split_once(' ').expect("TYPE has a kind");
            assert!(
                ["counter", "gauge", "histogram", "summary"].contains(&kind),
                "{name} has type `{kind}`"
            );
            declared_type.push(name.to_owned());
        } else if !line.trim().is_empty() {
            let sample = line.split_once(' ').expect("a sample is `name value`").0;
            let name = sample.split_once('{').map_or(sample, |(n, _)| n);
            emitted.push(name.to_owned());
        }
    }

    assert!(!emitted.is_empty(), "nothing was emitted at all");
    for name in &emitted {
        assert!(declared_help.contains(name), "{name} has no # HELP");
        assert!(declared_type.contains(name), "{name} has no # TYPE");
    }
}

#[test]
fn a_counter_counts() {
    let metrics = Metrics::new("canopy-ingest", "0.1.0");
    let dropped = metrics.counter("canopy_dropped_total", "Messages dropped");
    assert!(metrics.render().contains("canopy_dropped_total 0"));

    dropped.incr();
    dropped.add(4);
    assert_eq!(dropped.get(), 5);
    assert!(
        metrics.render().contains("canopy_dropped_total 5"),
        "the counter moved but the exposition did not:\n{}",
        metrics.render()
    );
}

/// Registering the same name twice would emit it twice, and Prometheus
/// rejects a scrape with a duplicated sample — so the whole endpoint breaks,
/// not just the duplicate.
#[test]
fn registering_a_counter_twice_returns_the_same_one() {
    let metrics = Metrics::new("canopy-api", "0.1.0");
    let a = metrics.counter("canopy_requests_total", "Requests served");
    let b = metrics.counter("canopy_requests_total", "Requests served");
    a.incr();
    assert_eq!(b.get(), 1, "two registrations produced two counters");

    let text = metrics.render();
    assert_eq!(
        text.lines()
            .filter(|l| l.starts_with("canopy_requests_total"))
            .count(),
        1,
        "the metric is emitted twice:\n{text}"
    );
}

// --- readiness (P3-T02) ---------------------------------------------------

/// Before P3-T02 these services had nothing to depend on, so `/healthz` was
/// liveness and nothing more. Now they hold a database, and a service that
/// cannot reach its database is not healthy however well its own event loop
/// is turning — `docker compose ps` would otherwise show six green
/// containers around a dead PostgreSQL.
#[tokio::test]
async fn healthz_reports_a_failing_dependency() {
    let readiness = admin::Readiness::default();
    readiness.set(|| async { Err("the database is not answering".to_owned()) });

    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(admin::serve_on(
        listener,
        Metrics::new("canopy-api", "0.0.0-test"),
        readiness,
        async {
            let _ = rx.await;
        },
    ));
    tokio::time::sleep(Duration::from_millis(20)).await;

    let (status, body) = get(addr, "/healthz").await;
    assert_eq!(status, 503, "a broken dependency reported healthy");
    assert!(
        body.contains("not answering"),
        "the response does not say what is wrong: {body}"
    );

    // And the probe that Compose runs has to agree with it.
    assert!(
        probe(addr, Duration::from_secs(5)).await.is_err(),
        "the container healthcheck passed while the service was not ready"
    );
    drop(tx);
}

#[tokio::test]
async fn healthz_recovers_when_the_dependency_does() {
    let readiness = admin::Readiness::default();
    let healthy = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seen = std::sync::Arc::clone(&healthy);
    readiness.set(move || {
        let seen = std::sync::Arc::clone(&seen);
        async move {
            if seen.load(std::sync::atomic::Ordering::Relaxed) {
                Ok(())
            } else {
                Err("not yet".to_owned())
            }
        }
    });

    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(admin::serve_on(
        listener,
        Metrics::new("canopy-api", "0.0.0-test"),
        readiness,
        async {
            let _ = rx.await;
        },
    ));
    tokio::time::sleep(Duration::from_millis(20)).await;

    assert_eq!(get(addr, "/healthz").await.0, 503);
    healthy.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(
        get(addr, "/healthz").await.0,
        200,
        "the service never came back after its dependency did"
    );
    drop(tx);
}

/// Metrics must keep answering while the service is unready — an outage is
/// exactly when somebody is looking at the dashboard.
#[tokio::test]
async fn metrics_answer_even_when_the_service_is_not_ready() {
    let readiness = admin::Readiness::default();
    readiness.set(|| async { Err("down".to_owned()) });

    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(admin::serve_on(
        listener,
        Metrics::new("canopy-workers", "9.9.9"),
        readiness,
        async {
            let _ = rx.await;
        },
    ));
    tokio::time::sleep(Duration::from_millis(20)).await;

    let (status, body) = get(addr, "/metrics").await;
    assert_eq!(status, 200);
    assert!(body.contains(r#"version="9.9.9""#), "{body}");
    drop(tx);
}
