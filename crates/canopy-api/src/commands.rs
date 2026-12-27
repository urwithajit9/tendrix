//! Remote control (spec 07 §7.4, CLD-031, CLD-033).
//!
//! Every one of these endpoints answers **202 with an identifier**, never
//! "done". Canopy does not open valves: it records what somebody asked
//! for, and a hub that may be asleep, offline or holding a safety lockout
//! decides what actually happens. Answering 200 would be Canopy claiming
//! an authority it does not have — and the one thing worse than water not
//! arriving is an app that says it did.
//!
//! P3-T07 signs these rows and puts them on `down/cmd`; P3-T05's `up/event`
//! brings the result back. Until then a command stays `pending`, which is
//! the truth.
//!
//! Nothing here goes near Heartwood's limits. A `water` command is a
//! *request* that the hub's safety core is free to refuse, and the daily
//! budget, the lockout and the lease all live on the other side of the
//! link where no cloud outage can weaken them (SAF-001).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Value};
use tendrix_canopy_db::api;
use tendrix_wire as wire;
use uuid::Uuid;

use crate::caller::{Caller, SiteRole};
use crate::problem::Problem;
use crate::routes::AppState;
use crate::sites::{audit, failed, mode_name};

/// The longest a single "water now" may ask for. Heartwood has its own,
/// lower limits and is the thing that enforces them; this is only here so
/// that an obviously absurd request is refused where the person can see
/// the refusal rather than silently clipped three hops away.
const MAX_WATER_S: u64 = 60 * 30;

/// `POST /v1/sites/{id}/zones/{zid}/water` — guest+.
pub async fn water(
    State(state): State<AppState>,
    site: SiteRole,
    Path((_, zid)): Path<(Uuid, i32)>,
    Json(body): Json<wire::WaterRequest>,
) -> Result<(StatusCode, Json<wire::CommandAccepted>), Problem> {
    if body.duration_s == 0 || body.duration_s > MAX_WATER_S {
        return Err(Problem::bad_request(format!(
            "duration_s is between 1 and {MAX_WATER_S}"
        )));
    }
    accept(
        &state,
        site,
        "water",
        json!({ "zone": zid, "duration_s": body.duration_s }),
    )
    .await
}

/// `POST /v1/sites/{id}/zones/{zid}/approve` — guest+ (HUB-026's Ask mode).
pub async fn approve(
    State(state): State<AppState>,
    site: SiteRole,
    Path((_, zid)): Path<(Uuid, i32)>,
) -> Result<(StatusCode, Json<wire::CommandAccepted>), Problem> {
    accept(&state, site, "approve", json!({ "zone": zid })).await
}

/// `PUT /v1/sites/{id}/zones/{zid}/mode` — member+.
///
/// Not guest: a neighbour with a key may water the tomatoes, and should
/// not be able to put the garden into Auto and walk away.
pub async fn set_mode(
    State(state): State<AppState>,
    site: SiteRole,
    Path((_, zid)): Path<(Uuid, i32)>,
    Json(body): Json<wire::ModeRequest>,
) -> Result<(StatusCode, Json<wire::CommandAccepted>), Problem> {
    let site = site.require_member()?;
    let mode = mode_name(body.mode);
    api::set_zone_mode(&state.pool, site.site, zid, mode)
        .await
        .map_err(|e| failed("cannot save a zone's mode", &e))?;
    accept(
        &state,
        site,
        "set_mode",
        json!({ "zone": zid, "mode": mode }),
    )
    .await
}

/// `POST /v1/sites/{id}/hold` — guest+.
pub async fn hold(
    State(state): State<AppState>,
    site: SiteRole,
    Json(body): Json<wire::HoldRequest>,
) -> Result<(StatusCode, Json<wire::CommandAccepted>), Problem> {
    accept(&state, site, "hold", json!({ "until": body.until })).await
}

/// `DELETE /v1/sites/{id}/hold` — guest+.
///
/// Resuming is as available as holding. A hold that only its author can
/// lift is a garden somebody can lock by going on holiday.
pub async fn resume(
    State(state): State<AppState>,
    site: SiteRole,
) -> Result<(StatusCode, Json<wire::CommandAccepted>), Problem> {
    accept(&state, site, "resume", json!({})).await
}

/// `PUT /v1/sites/{id}/away` — member+ (PRD-018).
pub async fn set_away(
    State(state): State<AppState>,
    site: SiteRole,
    Json(body): Json<wire::AwayRequest>,
) -> Result<(StatusCode, Json<wire::CommandAccepted>), Problem> {
    let site = site.require_member()?;
    accept(&state, site, "set_away", json!({ "away": body.away })).await
}

/// `POST /v1/sites/{id}/safety/reset` — member+.
///
/// SAF-020: a lockout is cleared by a person who says they have looked.
/// The flag is the whole point of the endpoint, so a request without it is
/// refused rather than treated as consent.
pub async fn safety_reset(
    State(state): State<AppState>,
    site: SiteRole,
    Json(body): Json<wire::ResetRequest>,
) -> Result<(StatusCode, Json<wire::CommandAccepted>), Problem> {
    let site = site.require_member()?;
    if !body.checklist_confirmed {
        return Err(Problem::bad_request(
            "a safety lockout is cleared only by somebody confirming they have \
             checked the garden (`checklist_confirmed`)",
        ));
    }
    accept(&state, site, "safety_reset", json!({})).await
}

/// Record the request and hand back its identifier.
async fn accept(
    state: &AppState,
    site: SiteRole,
    kind: &str,
    detail: Value,
) -> Result<(StatusCode, Json<wire::CommandAccepted>), Problem> {
    let body = json!({ "kind": kind, "detail": detail });
    let id = api::create_command(&state.pool, site.site, site.caller.account, &body)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, kind, "cannot record a command");
            Problem::internal()
        })?;

    // CLD-033. A command is a write that changes a site, even before the
    // hub has acted on it — somebody asked, and that is the fact an audit
    // trail is for.
    audit(state, site.site, site.caller.account, kind, &body).await;

    Ok((
        StatusCode::ACCEPTED,
        Json(wire::CommandAccepted {
            command_id: id.to_string(),
            at: state.now().unix_timestamp().unsigned_abs(),
        }),
    ))
}

/// `GET /v1/commands/{id}` — the account that issued it, and nobody else.
pub async fn result(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<Uuid>,
) -> Result<Json<wire::CommandResult>, Problem> {
    let row = api::command_for(&state.pool, id, caller.account)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "cannot read a command");
            Problem::internal()
        })?
        // Somebody else's command is not found rather than forbidden: the
        // identifier is a bearer of nothing, and confirming it exists would
        // make it one.
        .ok_or_else(|| Problem::new(StatusCode::NOT_FOUND, "no-such-command", "No such command"))?;

    let kind = row
        .body
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_owned();

    let (status, detail) = match &row.result {
        None => (wire::CommandStatus::Pending, None),
        Some(r) if r.get("ok").and_then(Value::as_bool) == Some(true) => {
            (wire::CommandStatus::Done, None)
        }
        Some(r) => (
            wire::CommandStatus::Rejected,
            r.get("reason").and_then(Value::as_str).map(str::to_owned),
        ),
    };

    Ok(Json(wire::CommandResult {
        command_id: row.id.to_string(),
        at: row
            .result_at
            .unwrap_or(row.created_at)
            .unix_timestamp()
            .unsigned_abs(),
        kind,
        status,
        detail,
    }))
}
