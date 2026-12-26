//! The endpoints (HUB-062, spec 07 §7.4), under `/local/v1`.
//!
//! Two structural decisions are load-bearing.
//!
//! **Authentication is a layer over a sub-router, not a check inside each
//! handler.** A handler that forgets its check compiles and ships; a route
//! added to the wrong router is the same mistake, but the contract test walks
//! every path and would catch it. Only `/health` and `/openapi.json` are
//! outside it, and neither says anything about the garden.
//!
//! **The site id in the path is verified.** This hub runs exactly one site, so
//! a request naming another is a client talking to the wrong hub, and
//! answering it with this garden's data would be the wrong answer dressed up
//! as the right one.

use axum::extract::{FromRequest, OptionalFromRequest, Path, Query, State};
use axum::http::{header, Request, StatusCode};
use axum::middleware::{from_fn_with_state, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use prost::Message as _;
use serde::Deserialize;
use tendrix_cambium_svc::commands::{MANUAL_MAX_S, MANUAL_MIN_S};
use tendrix_genome::v1;
use tendrix_rings::{ReadingKind, Resolution};
use tendrix_seed::time::Ts;
use tendrix_seed::{SensorId, ValveId, ZoneId};
use utoipa::OpenApi as _;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::dto;
use crate::problem::ApiError;
use crate::ApiState;

/// The prefix every resource lives under (HUB-062). Canopy serves the same
/// paths at `/v1`, so a client changes one string to switch between them.
pub const PREFIX: &str = "/local/v1";

type ApiResult<T> = Result<T, ApiError>;

/// A JSON body whose rejections are problem details.
///
/// Axum's own rejection is a plain-text 400, which would make malformed JSON
/// the one error in this API that does not look like the others.
#[derive(Debug, Clone, Copy)]
pub struct Body<T>(pub T);

impl<S, T> FromRequest<S> for Body<T>
where
    T: serde::de::DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(
        req: Request<axum::body::Body>,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        <Json<T> as FromRequest<S>>::from_request(req, state)
            .await
            .map(|Json(v)| Self(v))
            .map_err(|e| ApiError::bad_request(e.body_text()))
    }
}

/// Lets a handler take `Option<Body<T>>`, so a command with nothing to say —
/// `POST /hold` with no fields — may be sent with no body at all.
impl<S, T> OptionalFromRequest<S> for Body<T>
where
    T: serde::de::DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(
        req: Request<axum::body::Body>,
        state: &S,
    ) -> Result<Option<Self>, Self::Rejection> {
        let has_body = req
            .headers()
            .get(header::CONTENT_TYPE)
            .is_some_and(|v| v.as_bytes().starts_with(b"application/json"));
        if !has_body {
            return Ok(None);
        }
        <Self as FromRequest<S>>::from_request(req, state)
            .await
            .map(Some)
    }
}

/// The whole API, ready to serve or to call directly in a test.
///
/// Built with [`OpenApiRouter`] so the axum routes and the OpenAPI document
/// come from the same registrations (CLD-030): a path cannot appear in one and
/// not the other, which is the way a hand-written document always ends up
/// wrong.
pub fn router(state: ApiState) -> Router {
    router_and_doc(state).0
}

/// The router and the document it describes.
pub fn router_and_doc(state: ApiState) -> (Router, utoipa::openapi::OpenApi) {
    let authed = OpenApiRouter::new()
        .routes(routes!(site))
        .routes(routes!(zones, put_zone))
        .routes(routes!(zone, patch_zone, delete_zone))
        .routes(routes!(water))
        .routes(routes!(approve))
        .routes(routes!(set_mode))
        .routes(routes!(hold, resume))
        .routes(routes!(set_away))
        .routes(routes!(reset_lockout))
        .routes(routes!(readings))
        .routes(routes!(events))
        .routes(routes!(almanac))
        .routes(routes!(command))
        .layer(from_fn_with_state(state.clone(), require_token));

    let public = OpenApiRouter::new().routes(routes!(health));

    let (router, doc) = OpenApiRouter::with_openapi(crate::openapi::ApiDoc::openapi())
        .nest(PREFIX, authed.merge(public))
        .split_for_parts();

    let _ = DOCUMENT.set(doc.to_json().unwrap_or_else(|_| String::from("{}")));
    // The document describes itself too, but it is not a `routes!` entry: the
    // handler needs the finished document, so registering it would be circular.
    let router = router
        .route(&format!("{PREFIX}/openapi.json"), get(openapi))
        .with_state(state);
    (router, doc)
}

// ---------------------------------------------------------------------------
// HUB-061 — authentication
// ---------------------------------------------------------------------------

/// Refuses anything without a current bearer token.
///
/// The refusal is identical whatever went wrong — no header, the wrong scheme,
/// a revoked token — because the differences are only useful to someone
/// guessing.
async fn require_token(
    State(state): State<ApiState>,
    req: Request<axum::body::Body>,
    next: Next,
) -> Response {
    let presented = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(crate::auth::bearer_token);
    let Some(token) = presented else {
        return ApiError::Unauthorized.into_response();
    };
    if !state.accepts_token(token).await {
        tracing::warn!(path = %req.uri().path(), "rejected an unknown API token");
        return ApiError::Unauthorized.into_response();
    }
    next.run(req).await
}

// ---------------------------------------------------------------------------
// public
// ---------------------------------------------------------------------------

/// Liveness. The one endpoint that needs no token, and so says nothing about
/// the garden.
#[utoipa::path(
    get, path = "/health", tag = "site",
    responses((status = 200, body = crate::dto::Health))
)]
async fn health(State(state): State<ApiState>) -> Json<dto::Health> {
    Json(dto::Health {
        status: "ok".to_owned(),
        api: "local/v1".to_owned(),
        uptime_s: state.uptime_s(),
    })
}

/// Filled in by [`router_and_doc`]. The document describes a fixed set of
/// routes, so every router produces the same bytes and racing to set it is
/// harmless.
static DOCUMENT: std::sync::OnceLock<String> = std::sync::OnceLock::new();

async fn openapi() -> impl IntoResponse {
    let body = DOCUMENT
        .get()
        .cloned()
        .unwrap_or_else(|| r#"{"openapi":"3.1.0"}"#.to_owned());
    ([(header::CONTENT_TYPE, "application/json")], body)
}

// ---------------------------------------------------------------------------
// site and zones
// ---------------------------------------------------------------------------

/// This hub serves one site. Anything else is a client pointed at the wrong
/// hub, and must not be answered with this garden's data.
fn check_site(state: &ApiState, asked: &str) -> ApiResult<()> {
    if asked == state.site().id {
        Ok(())
    } else {
        Err(ApiError::not_found(format!("site {asked:?}")))
    }
}

async fn zone_view(
    state: &ApiState,
    config: &tendrix_seed::zone::ZoneConfig,
    now: u64,
) -> dto::Zone {
    // Cambium's live publication is more current than the database, which is
    // written when a decision changes something rather than on every reading.
    let live = state.live().await.zone_state(config.id).cloned();
    let stored = match live {
        Some(s) => Some(s),
        None => state.store().state(config.id).await.ok().flatten(),
    };
    dto::Zone::new(config, &stored.unwrap_or_default(), now)
}

/// The whole site in one request: zones, devices and safety state.
#[utoipa::path(
    get, path = "/sites/{site}", tag = "site",
    params(("site" = String, Path, description = "This hub's site id")),
    responses((status = 200, description = "The site, its zones, devices and safety state", body = crate::dto::Site), (status = 401, description = "Missing or unknown bearer token", body = crate::problem::Problem), (status = 404, description = "No such site or zone", body = crate::problem::Problem)),
    security(("bearer" = []))
)]
async fn site(
    State(state): State<ApiState>,
    Path(site): Path<String>,
) -> ApiResult<Json<dto::Site>> {
    check_site(&state, &site)?;
    let now = state.now().0;
    let configs = state.store().zones().await?;
    let mut zones = Vec::with_capacity(configs.len());
    for c in &configs {
        zones.push(zone_view(&state, c, now).await);
    }
    let live = state.live().await;
    Ok(Json(dto::Site {
        id: state.site().id.clone(),
        name: state.site().name.clone(),
        lat: state.site().lat,
        lon: state.site().lon,
        utc_offset_s: state.site().utc_offset_s,
        hold_until: state.store().hold().await?.map(|t| t.0),
        away: state.store().away().await?,
        zones,
        devices: live.devices(now),
        safety: live.safety(),
    }))
}

/// Every zone.
#[utoipa::path(
    get, path = "/sites/{site}/zones", tag = "site",
    params(("site" = String, Path, description = "This hub's site id")),
    responses((status = 200, body = Vec<crate::dto::Zone>), (status = 401, description = "Missing or unknown bearer token", body = crate::problem::Problem), (status = 404, description = "No such site or zone", body = crate::problem::Problem)),
    security(("bearer" = []))
)]
async fn zones(
    State(state): State<ApiState>,
    Path(site): Path<String>,
) -> ApiResult<Json<Vec<dto::Zone>>> {
    check_site(&state, &site)?;
    let now = state.now().0;
    let configs = state.store().zones().await?;
    let mut out = Vec::with_capacity(configs.len());
    for c in &configs {
        out.push(zone_view(&state, c, now).await);
    }
    Ok(Json(out))
}

async fn find_zone(state: &ApiState, zone: u16) -> ApiResult<tendrix_seed::zone::ZoneConfig> {
    state
        .store()
        .zones()
        .await?
        .into_iter()
        .find(|z| z.id == ZoneId(zone))
        .ok_or_else(|| ApiError::not_found(format!("zone {zone}")))
}

/// One zone.
#[utoipa::path(
    get, path = "/sites/{site}/zones/{zone}", tag = "site",
    params(("site" = String, Path, description = "This hub's site id"), ("zone" = u16, Path, description = "Zone id")),
    responses((status = 200, body = crate::dto::Zone), (status = 401, description = "Missing or unknown bearer token", body = crate::problem::Problem), (status = 404, description = "No such site or zone", body = crate::problem::Problem)),
    security(("bearer" = []))
)]
async fn zone(
    State(state): State<ApiState>,
    Path((site, id)): Path<(String, u16)>,
) -> ApiResult<Json<dto::Zone>> {
    check_site(&state, &site)?;
    let config = find_zone(&state, id).await?;
    let now = state.now().0;
    Ok(Json(zone_view(&state, &config, now).await))
}

/// Create or replace a zone's configuration.
///
/// Goes through Cambium rather than writing `cambium.db` directly: Cambium owns
/// that database, and two writers would race over the daily watering counter.
/// Create or replace a zone configuration.
#[utoipa::path(
    post, path = "/sites/{site}/zones", tag = "site",
    params(("site" = String, Path, description = "This hub's site id")),
    responses((status = 202, description = "Queued; the outcome arrives as an Action (CLD-031)", body = crate::dto::CommandAccepted), (status = 401, description = "Missing or unknown bearer token", body = crate::problem::Problem), (status = 400, description = "The request cannot be honoured", body = crate::problem::Problem)),
    security(("bearer" = []))
)]
async fn put_zone(
    State(state): State<ApiState>,
    Path(site): Path<String>,
    Body(config): Body<dto::Zone>,
) -> ApiResult<Response> {
    save_zone(state, &site, config).await
}

/// Update one zone. The body replaces the whole configuration, which is what
/// the app sends — it edits a zone it already has in full.
#[utoipa::path(
    patch, path = "/sites/{site}/zones/{zone}", tag = "site",
    params(("site" = String, Path, description = "This hub's site id"), ("zone" = u16, Path, description = "Zone id")),
    responses(
        (status = 202, description = "Queued; the outcome arrives as an Action (CLD-031)", body = crate::dto::CommandAccepted),
        (status = 401, description = "Missing or unknown bearer token", body = crate::problem::Problem),
        (status = 400, description = "The request cannot be honoured", body = crate::problem::Problem)
    ),
    security(("bearer" = []))
)]
async fn patch_zone(
    State(state): State<ApiState>,
    Path((site, id)): Path<(String, u16)>,
    Body(mut config): Body<dto::Zone>,
) -> ApiResult<Response> {
    check_site(&state, &site)?;
    find_zone(&state, id).await?;
    // The path is what names the zone; a body saying otherwise is a client
    // bug that would otherwise create a second zone quietly.
    config.id = id;
    save_zone(state, &site, config).await
}

async fn save_zone(state: ApiState, site: &str, config: dto::Zone) -> ApiResult<Response> {
    check_site(&state, site)?;
    let wire = v1::ZoneConfig::from(zone_config_from(&config)?);
    let command_id = publish_cambium(
        &state,
        v1::cambium_command::Kind::SetZoneConfig(wire),
        "set_zone_config",
        None,
    )
    .await;
    Ok(accepted(&state, command_id))
}

/// Remove a zone.
#[utoipa::path(
    delete, path = "/sites/{site}/zones/{zone}", tag = "site",
    params(("site" = String, Path, description = "This hub's site id"), ("zone" = u16, Path, description = "Zone id")),
    responses((status = 204, description = "Removed"), (status = 401, description = "Missing or unknown bearer token", body = crate::problem::Problem), (status = 404, description = "No such site or zone", body = crate::problem::Problem)),
    security(("bearer" = []))
)]
async fn delete_zone(
    State(state): State<ApiState>,
    Path((site, id)): Path<(String, u16)>,
) -> ApiResult<Response> {
    check_site(&state, &site)?;
    find_zone(&state, id).await?;
    state.store().delete_zone(ZoneId(id)).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

fn zone_config_from(z: &dto::Zone) -> ApiResult<tendrix_seed::zone::ZoneConfig> {
    use tendrix_seed::zone::{WateringWindow, ZoneConfig};
    if z.id == 0 {
        return Err(ApiError::bad_request("id must be greater than zero"));
    }
    if z.name.trim().is_empty() {
        return Err(ApiError::bad_request("name must not be empty"));
    }
    let mut c = ZoneConfig::new(ZoneId(z.id), &z.name, &z.profile_key, ValveId(z.valve));
    c.mode = z.mode.into();
    c.outdoor = z.outdoor;
    c.windows = z
        .windows
        .iter()
        .map(|w| WateringWindow::new(w.start_hour, w.end_hour))
        .collect();
    c.pulse_s = z.pulse_s;
    c.soak_s = z.soak_s;
    c.max_daily_s = z.max_daily_s;
    c.stale_after_s = z.stale_after_s;
    c.rain_skip_mm = z.rain_skip_mm;
    c.heat_boost_at_c = z.heat_boost_at_c;
    c.heat_boost_pct = z.heat_boost_pct;
    c.fallback = z.fallback;
    Ok(c)
}

// ---------------------------------------------------------------------------
// commands
// ---------------------------------------------------------------------------

/// Queues a `CambiumCommand` and records it so `GET /commands/{id}` can answer.
async fn publish_cambium(
    state: &ApiState,
    kind: v1::cambium_command::Kind,
    label: &str,
    valve: Option<ValveId>,
) -> String {
    let now = state.now();
    let msg = v1::CambiumCommand {
        at: now.0,
        command_id: String::new(),
        kind: Some(kind),
    };
    state
        .outbox()
        .send(state.topics().cambium_cmd(), msg.encode_to_vec());
    state.commands_mut().await.accept(now.0, label, valve)
}

fn accepted(state: &ApiState, command_id: String) -> Response {
    (
        StatusCode::ACCEPTED,
        Json(dto::CommandAccepted {
            command_id,
            at: state.now().0,
        }),
    )
        .into_response()
}

/// PRD-011. Bounded to 1–15 minutes here as well as in Cambium, so the person
/// is told their request was out of range rather than quietly getting
/// something shorter.
/// Water this zone now, for 60–900 seconds (PRD-011).
#[utoipa::path(
    post, path = "/sites/{site}/zones/{zone}/water", tag = "commands",
    params(("site" = String, Path, description = "This hub's site id"), ("zone" = u16, Path, description = "Zone id")),
    responses((status = 202, description = "Queued; the outcome arrives as an Action (CLD-031)", body = crate::dto::CommandAccepted), (status = 401, description = "Missing or unknown bearer token", body = crate::problem::Problem), (status = 400, description = "The request cannot be honoured", body = crate::problem::Problem), (status = 404, description = "No such site or zone", body = crate::problem::Problem)),
    security(("bearer" = []))
)]
async fn water(
    State(state): State<ApiState>,
    Path((site, id)): Path<(String, u16)>,
    Body(req): Body<dto::WaterRequest>,
) -> ApiResult<Response> {
    check_site(&state, &site)?;
    let config = find_zone(&state, id).await?;
    if !(MANUAL_MIN_S..=MANUAL_MAX_S).contains(&req.duration_s) {
        return Err(ApiError::bad_request(format!(
            "duration_s must be between {MANUAL_MIN_S} and {MANUAL_MAX_S} seconds, not {}",
            req.duration_s
        )));
    }
    let command_id = publish_cambium(
        &state,
        v1::cambium_command::Kind::WaterNow(v1::cambium_command::WaterNow {
            zone: Some(v1::ZoneId {
                value: u32::from(id),
            }),
            duration_s: req.duration_s,
        }),
        "water_now",
        Some(config.valve),
    )
    .await;
    Ok(accepted(&state, command_id))
}

/// Approve an Ask-mode proposal (HUB-026).
#[utoipa::path(
    post, path = "/sites/{site}/zones/{zone}/approve", tag = "commands",
    params(("site" = String, Path, description = "This hub's site id"), ("zone" = u16, Path, description = "Zone id")),
    responses((status = 202, description = "Queued; the outcome arrives as an Action (CLD-031)", body = crate::dto::CommandAccepted), (status = 401, description = "Missing or unknown bearer token", body = crate::problem::Problem), (status = 404, description = "No such site or zone", body = crate::problem::Problem)),
    security(("bearer" = []))
)]
async fn approve(
    State(state): State<ApiState>,
    Path((site, id)): Path<(String, u16)>,
) -> ApiResult<Response> {
    check_site(&state, &site)?;
    find_zone(&state, id).await?;
    let command_id = publish_cambium(
        &state,
        v1::cambium_command::Kind::Approve(v1::cambium_command::Approve {
            zone: Some(v1::ZoneId {
                value: u32::from(id),
            }),
        }),
        "approve",
        None,
    )
    .await;
    Ok(accepted(&state, command_id))
}

/// Set Watch, Ask or Auto.
#[utoipa::path(
    put, path = "/sites/{site}/zones/{zone}/mode", tag = "commands",
    params(("site" = String, Path, description = "This hub's site id"), ("zone" = u16, Path, description = "Zone id")),
    responses((status = 202, description = "Queued; the outcome arrives as an Action (CLD-031)", body = crate::dto::CommandAccepted), (status = 401, description = "Missing or unknown bearer token", body = crate::problem::Problem), (status = 400, description = "The request cannot be honoured", body = crate::problem::Problem), (status = 404, description = "No such site or zone", body = crate::problem::Problem)),
    security(("bearer" = []))
)]
async fn set_mode(
    State(state): State<ApiState>,
    Path((site, id)): Path<(String, u16)>,
    Body(req): Body<dto::ModeRequest>,
) -> ApiResult<Response> {
    check_site(&state, &site)?;
    find_zone(&state, id).await?;
    let wire = match req.mode {
        dto::ZoneMode::Watch => v1::Mode::Watch,
        dto::ZoneMode::Ask => v1::Mode::Ask,
        dto::ZoneMode::Auto => v1::Mode::Auto,
    };
    let command_id = publish_cambium(
        &state,
        v1::cambium_command::Kind::SetMode(v1::cambium_command::SetMode {
            zone: Some(v1::ZoneId {
                value: u32::from(id),
            }),
            mode: wire as i32,
        }),
        "set_mode",
        None,
    )
    .await;
    Ok(accepted(&state, command_id))
}

/// PRD-012. An absent `until` means "until a person resumes".
/// Stop all watering until resumed, or until a given time (PRD-012).
#[utoipa::path(
    post, path = "/sites/{site}/hold", tag = "commands",
    params(("site" = String, Path, description = "This hub's site id")),
    responses((status = 202, description = "Queued; the outcome arrives as an Action (CLD-031)", body = crate::dto::CommandAccepted), (status = 401, description = "Missing or unknown bearer token", body = crate::problem::Problem), (status = 404, description = "No such site or zone", body = crate::problem::Problem)),
    security(("bearer" = []))
)]
async fn hold(
    State(state): State<ApiState>,
    Path(site): Path<String>,
    body: Option<Body<dto::HoldRequest>>,
) -> ApiResult<Response> {
    check_site(&state, &site)?;
    let until = body.and_then(|Body(r)| r.until);
    let command_id = publish_cambium(
        &state,
        v1::cambium_command::Kind::HoldSite(v1::cambium_command::HoldSite { until }),
        "hold",
        None,
    )
    .await;
    Ok(accepted(&state, command_id))
}

/// Lift a hold.
#[utoipa::path(
    delete, path = "/sites/{site}/hold", tag = "commands",
    params(("site" = String, Path, description = "This hub's site id")),
    responses((status = 202, description = "Queued; the outcome arrives as an Action (CLD-031)", body = crate::dto::CommandAccepted), (status = 401, description = "Missing or unknown bearer token", body = crate::problem::Problem), (status = 404, description = "No such site or zone", body = crate::problem::Problem)),
    security(("bearer" = []))
)]
async fn resume(State(state): State<ApiState>, Path(site): Path<String>) -> ApiResult<Response> {
    check_site(&state, &site)?;
    let command_id = publish_cambium(
        &state,
        v1::cambium_command::Kind::Resume(v1::cambium_command::Resume {}),
        "resume",
        None,
    )
    .await;
    Ok(accepted(&state, command_id))
}

/// Away mode (PRD-018).
#[utoipa::path(
    put, path = "/sites/{site}/away", tag = "commands",
    params(("site" = String, Path, description = "This hub's site id")),
    responses((status = 202, description = "Queued; the outcome arrives as an Action (CLD-031)", body = crate::dto::CommandAccepted), (status = 401, description = "Missing or unknown bearer token", body = crate::problem::Problem), (status = 404, description = "No such site or zone", body = crate::problem::Problem)),
    security(("bearer" = []))
)]
async fn set_away(
    State(state): State<ApiState>,
    Path(site): Path<String>,
    Body(req): Body<dto::AwayRequest>,
) -> ApiResult<Response> {
    check_site(&state, &site)?;
    let command_id = publish_cambium(
        &state,
        v1::cambium_command::Kind::SetAwayMode(v1::cambium_command::SetAwayMode { away: req.away }),
        "set_away",
        None,
    )
    .await;
    Ok(accepted(&state, command_id))
}

/// SAF-021: clearing a lockout needs a person who has been to look.
///
/// `checklist_confirmed` is the API's record that the app showed the checklist
/// and someone ticked it. Without it the request is refused — a lockout that
/// any client could clear with an empty POST would make the whole mechanism
/// decorative.
///
/// This one goes to Heartwood directly (`hub/cmd`): clearing a lockout is a
/// safety decision, and Cambium has no say in it.
/// Clear a safety lockout. Needs `checklist_confirmed` (SAF-021).
#[utoipa::path(
    post, path = "/sites/{site}/safety/reset", tag = "commands",
    params(("site" = String, Path, description = "This hub's site id")),
    responses((status = 202, description = "Queued; the outcome arrives as an Action (CLD-031)", body = crate::dto::CommandAccepted), (status = 401, description = "Missing or unknown bearer token", body = crate::problem::Problem), (status = 400, description = "The request cannot be honoured", body = crate::problem::Problem), (status = 404, description = "No such site or zone", body = crate::problem::Problem)),
    security(("bearer" = []))
)]
async fn reset_lockout(
    State(state): State<ApiState>,
    Path(site): Path<String>,
    body: Option<Body<dto::ResetRequest>>,
) -> ApiResult<Response> {
    check_site(&state, &site)?;
    let confirmed = body.is_some_and(|Body(r)| r.checklist_confirmed);
    if !confirmed {
        return Err(ApiError::bad_request(
            "checklist_confirmed must be true: a lockout clears only after someone has checked the garden (SAF-021)",
        ));
    }
    let now = state.now();
    let msg = v1::Command {
        at: now.0,
        command_id: String::new(),
        kind: Some(v1::command::Kind::ResetLockout(v1::ResetLockout {})),
    };
    state
        .outbox()
        .send(state.topics().hub_cmd(), msg.encode_to_vec());
    tracing::info!("a lockout reset was requested through the local API");
    let command_id = state
        .commands_mut()
        .await
        .accept(now.0, "reset_lockout", None);
    Ok(accepted(&state, command_id))
}

/// What became of a command (CLD-031).
#[utoipa::path(
    get, path = "/commands/{id}", tag = "commands",
    params(("id" = String, Path, description = "The id returned when the command was accepted")),
    responses((status = 200, body = crate::dto::CommandResult), (status = 401, description = "Missing or unknown bearer token", body = crate::problem::Problem), (status = 404, description = "No such site or zone", body = crate::problem::Problem)),
    security(("bearer" = []))
)]
async fn command(
    State(state): State<ApiState>,
    Path(id): Path<String>,
) -> ApiResult<Json<dto::CommandResult>> {
    state
        .commands()
        .await
        .get(&id)
        .map(Json)
        .ok_or_else(|| ApiError::not_found(format!("command {id:?}")))
}

// ---------------------------------------------------------------------------
// history
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct ReadingsQuery {
    sensor: u16,
    kind: String,
    from: u64,
    to: u64,
    #[serde(default = "default_res")]
    res: String,
}

fn default_res() -> String {
    "raw".to_owned()
}

/// Named rather than numbered on the wire. The numbers are Rings' on-disk
/// encoding and must never be reused (HUB-040); exposing them would make a
/// storage decision part of a public contract.
fn reading_kind(name: &str) -> Option<ReadingKind> {
    Some(match name {
        "moisture" => ReadingKind::Moisture,
        "soil_temp" => ReadingKind::SoilTemp,
        "air_temp" => ReadingKind::AirTemp,
        "humidity" => ReadingKind::Humidity,
        "lux" => ReadingKind::Lux,
        "co2" => ReadingKind::Co2,
        "flow" => ReadingKind::Flow,
        "tank_level" => ReadingKind::TankLevel,
        "battery" => ReadingKind::Battery,
        "rssi" => ReadingKind::Rssi,
        "leak" => ReadingKind::Leak,
        _ => return None,
    })
}

/// Reading history (HUB-042).
#[utoipa::path(
    get, path = "/sites/{site}/readings", tag = "history",
    params(("site" = String, Path, description = "This hub's site id"), ("sensor" = u16, Query, description = "Sensor id"), ("kind" = String, Query, description = "moisture, soil_temp, air_temp, humidity, lux, co2, flow, tank_level, battery, rssi, leak"), ("from" = u64, Query, description = "Unix seconds, inclusive"), ("to" = u64, Query, description = "Unix seconds, exclusive"), ("res" = Option<String>, Query, description = "raw (default) or hour")),
    responses((status = 200, body = Vec<crate::dto::Point>), (status = 401, description = "Missing or unknown bearer token", body = crate::problem::Problem), (status = 400, description = "The request cannot be honoured", body = crate::problem::Problem), (status = 404, description = "No such site or zone", body = crate::problem::Problem)),
    security(("bearer" = []))
)]
async fn readings(
    State(state): State<ApiState>,
    Path(site): Path<String>,
    Query(q): Query<ReadingsQuery>,
) -> ApiResult<Json<Vec<dto::Point>>> {
    check_site(&state, &site)?;
    let kind = reading_kind(&q.kind)
        .ok_or_else(|| ApiError::bad_request(format!("{:?} is not a reading kind", q.kind)))?;
    let res = match q.res.as_str() {
        "raw" => Resolution::Raw,
        "hour" => Resolution::Hourly,
        other => {
            return Err(ApiError::bad_request(format!(
                "{other:?} is not a resolution; use raw or hour"
            )))
        }
    };
    if q.to < q.from {
        return Err(ApiError::bad_request("to must not be before from"));
    }
    let points = state
        .rings()
        .readings(SensorId(q.sensor), kind, Ts(q.from), Ts(q.to), res)
        .await?;
    Ok(Json(points.into_iter().map(dto::Point::from).collect()))
}

#[derive(Debug, Deserialize)]
struct EventsQuery {
    #[serde(default)]
    from: u64,
    to: Option<u64>,
    kind: Option<String>,
    #[serde(default = "default_event_limit")]
    limit: u32,
}

fn default_event_limit() -> u32 {
    200
}

/// A hostile but paired client asking for a million events would make the hub
/// build a million-element JSON array in memory, on a machine with 4 GB.
const MAX_EVENT_LIMIT: u32 = 1000;

/// Watering, alarms and notifications, newest first.
#[utoipa::path(
    get, path = "/sites/{site}/events", tag = "history",
    params(("site" = String, Path, description = "This hub's site id"), ("from" = Option<u64>, Query, description = "Unix seconds, inclusive"), ("to" = Option<u64>, Query, description = "Unix seconds, exclusive; defaults to now"), ("kind" = Option<String>, Query, description = "Only this event kind"), ("limit" = Option<u32>, Query, description = "At most this many, newest first (max 1000)")),
    responses((status = 200, body = Vec<crate::dto::Event>), (status = 401, description = "Missing or unknown bearer token", body = crate::problem::Problem), (status = 400, description = "The request cannot be honoured", body = crate::problem::Problem), (status = 404, description = "No such site or zone", body = crate::problem::Problem)),
    security(("bearer" = []))
)]
async fn events(
    State(state): State<ApiState>,
    Path(site): Path<String>,
    Query(q): Query<EventsQuery>,
) -> ApiResult<Json<Vec<dto::Event>>> {
    use base64::Engine as _;
    check_site(&state, &site)?;
    let to = q.to.unwrap_or_else(|| state.now().0);
    if to < q.from {
        return Err(ApiError::bad_request("to must not be before from"));
    }
    let limit = q.limit.min(MAX_EVENT_LIMIT);
    let mut found = state
        .rings()
        .events(Ts(q.from), Ts(to), q.kind.as_deref())
        .await?;
    // Newest first, then capped: a client asking for "the last 50" wants the
    // most recent fifty, not the fifty oldest in the window.
    found.reverse();
    found.truncate(limit as usize);
    Ok(Json(
        found
            .into_iter()
            .map(|e| dto::Event {
                id: e.id,
                at: e.at.0,
                source: e.source,
                kind: e.kind,
                body_b64: base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&e.body),
            })
            .collect(),
    ))
}

/// The plant profiles this hub knows (PRD-016).
#[utoipa::path(
    get, path = "/almanac", tag = "site",
    responses((status = 200, body = Vec<crate::dto::Profile>), (status = 401, description = "Missing or unknown bearer token", body = crate::problem::Problem)),
    security(("bearer" = []))
)]
async fn almanac(State(state): State<ApiState>) -> Json<Vec<dto::Profile>> {
    Json(
        state
            .almanac()
            .await
            .iter()
            .map(dto::Profile::from)
            .collect(),
    )
}
