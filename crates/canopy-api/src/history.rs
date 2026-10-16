//! Readings and events (spec 07 §7.4).
//!
//! Both are "guest+": somebody with a key to the watering can see what the
//! garden has been doing. Both are bounded, because an unbounded history
//! query is a way to ask Canopy for every row it holds, and the person who
//! finds that out first will not be the owner.

use axum::extract::{Query, State};
use axum::Json;
use serde::Deserialize;
use tendrix_canopy_db::api;
use tendrix_wire as wire;
use time::{Duration, OffsetDateTime};

use crate::caller::SiteRole;
use crate::problem::Problem;
use crate::routes::AppState;

/// The most points one request can return. A day of raw readings at the
/// hub's reporting rate is a few hundred; a month of hourly is seven
/// hundred and twenty.
pub const MAX_POINTS: usize = 5_000;

/// How far back a query reaches when it does not say.
const DEFAULT_WINDOW: Duration = Duration::days(1);

#[derive(Debug, Deserialize)]
pub struct ReadingsQuery {
    pub sensor: i32,
    /// The reading kind, as `reading_kind` numbers them.
    pub kind: i16,
    pub from: Option<i64>,
    pub to: Option<i64>,
    /// `raw` or `hour`.
    #[serde(default)]
    pub res: Resolution,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Resolution {
    #[default]
    Raw,
    Hour,
}

#[derive(Debug, Deserialize)]
pub struct EventsQuery {
    pub kind: Option<String>,
    pub from: Option<i64>,
    pub to: Option<i64>,
    pub limit: Option<usize>,
}

/// `GET /v1/sites/{id}/readings`
pub async fn readings(
    State(state): State<AppState>,
    site: SiteRole,
    Query(q): Query<ReadingsQuery>,
) -> Result<Json<Vec<wire::Point>>, Problem> {
    let now = state.now();
    let (from, to) = window(q.from, q.to, now)?;
    let limit = cap(q.limit);

    let rows = match q.res {
        Resolution::Raw => {
            api::readings_raw(&state.pool, site.site, q.sensor, q.kind, from, to, limit).await
        }
        Resolution::Hour => {
            api::readings_hourly(&state.pool, site.site, q.sensor, q.kind, from, to, limit).await
        }
    }
    .map_err(|e| {
        tracing::error!(error = %e, "cannot read history");
        Problem::internal()
    })?;

    Ok(Json(rows.iter().map(point).collect()))
}

fn point(r: &api::PointRow) -> wire::Point {
    wire::Point {
        at: r.at.unix_timestamp().unsigned_abs(),
        value: r.value as f32,
        min: r.min.map(|v| v as f32),
        max: r.max.map(|v| v as f32),
        count: u32::try_from(r.count).unwrap_or(u32::MAX),
    }
}

/// `GET /v1/sites/{id}/events`
pub async fn events(
    State(state): State<AppState>,
    site: SiteRole,
    Query(q): Query<EventsQuery>,
) -> Result<Json<Vec<wire::Event>>, Problem> {
    let now = state.now();
    let (from, to) = window(q.from, q.to, now)?;
    let limit = cap(q.limit);

    let rows = api::events(&state.pool, site.site, q.kind.as_deref(), from, to, limit)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "cannot read events");
            Problem::internal()
        })?;

    Ok(Json(
        rows.iter().enumerate().map(|(n, r)| event(n, r)).collect(),
    ))
}

fn event(index: usize, r: &api::EventRow) -> wire::Event {
    use base64::Engine as _;
    wire::Event {
        // The hub numbers events from its own table; Canopy's `event` is a
        // hypertable with no surrogate key, so this is the position in the
        // page. A client uses it to tell two events in one response apart
        // and nothing else, which is all the hub's is good for either.
        id: i64::try_from(index).unwrap_or(0),
        at: r.time.unix_timestamp().unsigned_abs(),
        source: "canopy".to_owned(),
        kind: r.kind.clone(),
        // The hub puts a protobuf here and Canopy puts JSON, which is a
        // real gap in HUB-063 — a client cannot decode both the same way.
        // Carrying the JSON rather than inventing a protobuf keeps what the
        // database actually holds; see the note in docs/DEVELOPMENT.md.
        body_b64: base64::engine::general_purpose::STANDARD.encode(r.body.to_string()),
    }
}

/// A window, defaulting to the last day and refusing one that runs
/// backwards.
fn window(
    from: Option<i64>,
    to: Option<i64>,
    now: OffsetDateTime,
) -> Result<(OffsetDateTime, OffsetDateTime), Problem> {
    let to = match to {
        Some(t) => OffsetDateTime::from_unix_timestamp(t)
            .map_err(|_| Problem::bad_request("`to` is not a time"))?,
        None => now,
    };
    let from = match from {
        Some(f) => OffsetDateTime::from_unix_timestamp(f)
            .map_err(|_| Problem::bad_request("`from` is not a time"))?,
        None => to - DEFAULT_WINDOW,
    };
    if from >= to {
        return Err(Problem::bad_request("`from` is not before `to`"));
    }
    Ok((from, to))
}

/// Whatever the caller asked for, up to [`MAX_POINTS`].
fn cap(limit: Option<usize>) -> i64 {
    i64::try_from(limit.unwrap_or(MAX_POINTS).min(MAX_POINTS)).unwrap_or(1_000)
}
