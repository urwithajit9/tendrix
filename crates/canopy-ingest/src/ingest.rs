//! Receiving what EMQX forwards, and writing it (spec 07 §7.1).
//!
//! EMQX's rule engine subscribes to `canopy/+/up/#` inside the broker and
//! POSTs each message here. That is spec 07 §7.1's `emqx` row — "rule
//! engine forwarding to ingest" — rather than its `canopy-ingest` row,
//! which said this service would subscribe with `rumqttc`. The two
//! disagreed and this is the half that was chosen; the spec says so now.
//!
//! The reason is dependencies rather than taste. An MQTT client here would
//! need its own TLS stack to speak to a listener that is mTLS-only, and
//! `rumqttc`'s pins a rustls old enough to carry five open advisories —
//! two of them TLS downgrade and CRL-validation vulnerabilities that
//! `cargo deny` rightly refuses. Adding a second, older TLS stack in order
//! to re-establish a connection the broker is already holding is a bad
//! trade.
//!
//! What is lost is MQTT's own delivery guarantees between broker and
//! ingest. EMQX's HTTP action buffers and retries, which covers a restart;
//! a message it gives up on is gone, and there is a counter for that.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use base64::Engine as _;
use serde::Deserialize;
use sqlx::PgPool;
use tendrix_canopy_common::Metrics;
use tendrix_canopy_db::auth;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::decode::{self, Stream};
use crate::push;

/// The counters CLD-006 asks for, and the ones the Done-when asks for.
#[derive(Debug, Clone)]
pub struct Counters {
    pub accepted: tendrix_canopy_common::metrics::Counter,
    pub readings: tendrix_canopy_common::metrics::Counter,
    pub events: tendrix_canopy_common::metrics::Counter,
    /// Whole messages refused.
    pub rejected: tendrix_canopy_common::metrics::Counter,
    /// Individual readings dropped out of an otherwise good batch.
    pub dropped_readings: tendrix_canopy_common::metrics::Counter,
    pub unknown_device: tendrix_canopy_common::metrics::Counter,
    pub site_mismatch: tendrix_canopy_common::metrics::Counter,
    /// A hub reported an outcome for a command this site never issued.
    pub orphan_outcome: tendrix_canopy_common::metrics::Counter,
}

impl Counters {
    #[must_use]
    pub fn new(metrics: &Metrics) -> Self {
        Self {
            accepted: metrics.counter(
                "canopy_ingest_messages_total",
                "Messages accepted and written",
            ),
            readings: metrics.counter("canopy_ingest_readings_total", "Readings written"),
            events: metrics.counter("canopy_ingest_events_total", "Events written"),
            rejected: metrics.counter(
                "canopy_ingest_rejected_total",
                "Messages refused and not written",
            ),
            dropped_readings: metrics.counter(
                "canopy_ingest_dropped_readings_total",
                "Readings dropped from an otherwise good batch",
            ),
            unknown_device: metrics.counter(
                "canopy_ingest_unknown_device_total",
                "Messages from a client with no device row",
            ),
            site_mismatch: metrics.counter(
                "canopy_ingest_site_mismatch_total",
                "Messages whose topic named a site the device does not belong to",
            ),
            orphan_outcome: metrics.counter(
                "canopy_ingest_orphan_outcome_total",
                "Command outcomes for a command this site never issued",
            ),
        }
    }
}

#[derive(Clone)]
pub struct IngestState {
    pub pool: PgPool,
    pub counters: Arc<Counters>,
    pub now: Arc<dyn Fn() -> OffsetDateTime + Send + Sync>,
}

impl std::fmt::Debug for IngestState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IngestState").finish_non_exhaustive()
    }
}

impl IngestState {
    #[must_use]
    pub fn new(pool: PgPool, metrics: &Metrics) -> Self {
        Self {
            pool,
            counters: Arc::new(Counters::new(metrics)),
            now: Arc::new(OffsetDateTime::now_utc),
        }
    }

    fn now(&self) -> OffsetDateTime {
        (self.now)()
    }
}

/// What EMQX's rule action sends.
#[derive(Debug, Deserialize)]
pub struct Forwarded {
    pub topic: String,
    /// Base64, because the payload is protobuf and JSON has no bytes.
    pub payload: String,
    /// The device's certificate common name: EMQX is configured with
    /// `peer_cert_as_clientid = cn`, so this is the device id Canopy issued
    /// the certificate to.
    #[serde(default)]
    pub clientid: String,
}

pub fn router(state: IngestState) -> Router {
    Router::new()
        .route("/internal/ingest", post(receive))
        .with_state(state)
}

/// Always 200 or 400, and never 5xx for bad input: EMQX retries a 5xx, and
/// retrying a message that will never decode is a loop that outlives the
/// device that sent it.
async fn receive(State(state): State<IngestState>, Json(body): Json<Forwarded>) -> StatusCode {
    match handle(&state, &body).await {
        Ok(()) => StatusCode::NO_CONTENT,
        Err(Refusal::Transient) => StatusCode::INTERNAL_SERVER_ERROR,
        Err(Refusal::Permanent) => StatusCode::BAD_REQUEST,
    }
}

enum Refusal {
    /// Worth EMQX retrying: the database was unreachable.
    Transient,
    /// Not worth retrying, ever.
    Permanent,
}

async fn handle(state: &IngestState, body: &Forwarded) -> Result<(), Refusal> {
    let counters = &state.counters;

    let Some((site, stream)) = decode::route(&body.topic) else {
        tracing::warn!(topic = %body.topic, "a message arrived on a topic ingest does not read");
        counters.rejected.incr();
        return Err(Refusal::Permanent);
    };

    let payload = base64::engine::general_purpose::STANDARD
        .decode(&body.payload)
        .map_err(|_| {
            tracing::warn!(topic = %body.topic, "the forwarded payload is not base64");
            counters.rejected.incr();
            Refusal::Permanent
        })?;

    // The broker already refused anything outside this device's own site
    // (P3-T04), so this is defence in depth rather than the boundary. It
    // earns its place by catching the other direction: a rule whose topic
    // filter was widened, or a device whose row was moved.
    let device: Option<Uuid> = body.clientid.parse().ok();
    match device {
        Some(id) => match auth::device_site(&state.pool, id).await {
            Ok(Some(owner)) if owner == site => {}
            Ok(Some(_)) => {
                tracing::warn!(%id, %site, "a device published under another site's prefix");
                counters.site_mismatch.incr();
                return Err(Refusal::Permanent);
            }
            Ok(None) => {
                tracing::warn!(%id, "a message arrived from a client with no device row");
                counters.unknown_device.incr();
                return Err(Refusal::Permanent);
            }
            Err(e) => {
                tracing::error!(error = %e, "cannot look up a device");
                return Err(Refusal::Transient);
            }
        },
        None => {
            counters.unknown_device.incr();
            return Err(Refusal::Permanent);
        }
    }

    let now = state.now();
    // Telemetry is lenient — one bad reading in a backlog of a thousand
    // must not discard the rest — and the other two are not, because they
    // carry one thing each.
    let decoded = match stream {
        Stream::Telemetry => decode::decode_lenient(stream, &payload, now),
        Stream::Event | Stream::State => decode::decode(stream, &payload, now),
    };
    let decoded = match decoded {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!(topic = %body.topic, reason = e.reason(), "a message was refused");
            counters.rejected.incr();
            return Err(Refusal::Permanent);
        }
    };
    counters.dropped_readings.add(decoded.rejected);

    let device = device.ok_or(Refusal::Permanent)?;
    write(state, site, device, &decoded).await?;

    counters.accepted.incr();
    counters
        .readings
        .add(decoded.readings.len().try_into().unwrap_or(u64::MAX));
    counters
        .events
        .add(decoded.events.len().try_into().unwrap_or(u64::MAX));
    Ok(())
}

async fn write(
    state: &IngestState,
    site: Uuid,
    device: Uuid,
    decoded: &decode::Decoded,
) -> Result<(), Refusal> {
    let transient = |e: &dyn std::fmt::Display| {
        tracing::error!(error = %e, "cannot write what was ingested");
        Refusal::Transient
    };

    if !decoded.readings.is_empty() {
        let (at, sensor, kind, value) = columns(&decoded.readings);
        tendrix_canopy_db::insert_readings(&state.pool, site, &at, &sensor, &kind, &value)
            .await
            .map_err(|e| transient(&e))?;
    }
    for event in &decoded.events {
        if event.kind == "zone_state" {
            let zone = event.body.get("zone").and_then(serde_json::Value::as_i64);
            let Some(zone) = zone.and_then(|z| i32::try_from(z).ok()) else {
                continue;
            };
            // The present, not history: it replaces the last one.
            tendrix_canopy_db::api::set_zone_state(&state.pool, site, zone, &event.body)
                .await
                .map_err(|e| transient(&e))?;
            continue;
        }
        if event.kind == "safety_state" {
            tendrix_canopy_db::api::set_site_safety(&state.pool, site, &event.body)
                .await
                .map_err(|e| transient(&e))?;
        }
        tendrix_canopy_db::insert_event(&state.pool, site, event.at, &event.kind, &event.body)
            .await
            .map_err(|e| transient(&e))?;
        if !decoded.notify {
            continue;
        }
        let now = state.now();
        if let Some(until) = push::worth_sending_until(&event.kind, event.at, now) {
            let zone = event.body.get("zone").and_then(serde_json::Value::as_i64);
            let zone = zone.and_then(|z| i32::try_from(z).ok());
            tendrix_canopy_db::push::enqueue(
                &state.pool,
                site,
                &event.kind,
                zone,
                event.at,
                now,
                until,
            )
            .await
            .map_err(|e| transient(&e))?;
        }
    }
    for outcome in &decoded.outcomes {
        let Ok(id) = outcome.command_id.parse() else {
            state.counters.orphan_outcome.incr();
            continue;
        };
        let matched = tendrix_canopy_db::api::record_outcome(
            &state.pool,
            site,
            id,
            outcome.ok,
            outcome.reason.as_deref(),
            outcome.at,
        )
        .await
        .map_err(|e| transient(&e))?;
        if !matched {
            // Either an id nobody issued, one belonging to another site,
            // or a second report of a command already closed out. None is
            // worth failing the message over, and all three are worth
            // knowing about.
            tracing::warn!(%id, %site, "an outcome arrived for no open command");
            state.counters.orphan_outcome.incr();
        }
    }

    // Whatever it said, it was heard from. A hub never reports a battery or
    // a signal of its own, and those two are kept when absent.
    tendrix_canopy_db::touch_device(
        &state.pool,
        device,
        state.now(),
        decoded.device.and_then(|d| d.battery_mv),
        decoded.device.and_then(|d| d.rssi),
    )
    .await
    .map_err(|e| transient(&e))?;
    Ok(())
}

/// Readings as four parallel arrays, which is what the one-statement
/// `unnest` insert takes. A thousand readings is one round trip rather than
/// a thousand, and that is most of the throughput the Done-when asks for.
fn columns(readings: &[decode::Reading]) -> (Vec<OffsetDateTime>, Vec<i32>, Vec<i16>, Vec<f64>) {
    let mut at = Vec::with_capacity(readings.len());
    let mut sensor = Vec::with_capacity(readings.len());
    let mut kind = Vec::with_capacity(readings.len());
    let mut value = Vec::with_capacity(readings.len());
    for r in readings {
        at.push(r.at);
        sensor.push(r.sensor_id);
        kind.push(r.kind);
        value.push(r.value);
    }
    (at, sensor, kind, value)
}
