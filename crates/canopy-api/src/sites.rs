//! Sites, zones, members and profiles (spec 07 §7.4).
//!
//! The shapes come from `tendrix-wire`, which the hub serves too (DEC-025),
//! so these handlers fill in the same structs from PostgreSQL that the hub
//! fills in from its own state. A field that exists on one side and not the
//! other is a client that can tell them apart, which HUB-063 says it must
//! not be able to do.
//!
//! Roles follow spec 07 §7.4's table exactly: writing configuration is the
//! owner's, changing how a zone decides to water is "member+", and reading
//! is anybody with a part in the site.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tendrix_canopy_db::{api, auth};
use tendrix_wire as wire;
use uuid::Uuid;

use crate::caller::{Caller, SiteRole};
use crate::problem::Problem;
use crate::routes::AppState;

#[derive(Debug, Deserialize)]
pub struct NewSite {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub tz: String,
    /// `hub` or `solo`.
    pub topology: String,
}

#[derive(Debug, Deserialize)]
pub struct ZonePatch {
    pub name: Option<String>,
    pub profile_key: Option<String>,
    pub mode: Option<wire::ZoneMode>,
    pub pulse_s: Option<i32>,
    pub soak_s: Option<i32>,
    pub max_daily_s: Option<i32>,
    pub outdoor: Option<bool>,
    /// Empty means any time.
    pub windows: Option<Vec<wire::Window>>,
    pub rain_skip_mm: Option<f64>,
    pub heat_boost_at_c: Option<f64>,
    pub heat_boost_pct: Option<f64>,
}

#[derive(Debug, Deserialize)]
pub struct NewZone {
    pub id: i32,
    pub name: String,
    pub profile_key: String,
    pub valve: i32,
}

#[derive(Debug, Deserialize)]
pub struct NewMember {
    pub email: String,
    /// `owner`, `member` or `guest`.
    pub role: String,
    pub expires_at: Option<i64>,
}

/// One row of `GET /v1/sites/{id}/members`. `expires_at` is Unix seconds,
/// as `NewMember` takes it; a past one is shown, not hidden.
#[derive(Debug, Serialize)]
pub struct Member {
    pub account_id: Uuid,
    pub email: String,
    pub role: String,
    pub expires_at: Option<i64>,
}

// --- sites ----------------------------------------------------------------

/// `GET /v1/sites` — the sites this account belongs to, and no others.
pub async fn list(
    State(state): State<AppState>,
    caller: Caller,
) -> Result<Json<Vec<wire::Site>>, Problem> {
    let rows = api::sites_for(&state.pool, caller.account, state.now())
        .await
        .map_err(|e| failed("cannot list sites", &e))?;

    // The summary form: no zones, devices or safety state, because a list
    // of twenty gardens should not be twenty joins.
    Ok(Json(rows.iter().map(summary).collect()))
}

/// `POST /v1/sites`
pub async fn create(
    State(state): State<AppState>,
    caller: Caller,
    Json(body): Json<NewSite>,
) -> Result<(StatusCode, Json<wire::Site>), Problem> {
    if !matches!(body.topology.as_str(), "hub" | "solo") {
        return Err(Problem::bad_request("topology is `hub` or `solo`"));
    }
    let name = body.name.trim();
    if name.is_empty() || name.len() > 100 {
        return Err(Problem::bad_request("a site needs a name"));
    }
    if !(-90.0..=90.0).contains(&body.lat) || !(-180.0..=180.0).contains(&body.lon) {
        return Err(Problem::bad_request("that is not a place on Earth"));
    }
    if !api::is_time_zone(&state.pool, &body.tz)
        .await
        .map_err(|e| failed("cannot check a time zone", &e))?
    {
        return Err(Problem::bad_request(
            "tz is a time zone name such as `Asia/Kolkata`",
        ));
    }

    let id = api::create_site(
        &state.pool,
        caller.account,
        name,
        body.lat,
        body.lon,
        &body.tz,
        &body.topology,
    )
    .await
    .map_err(|e| failed("cannot create a site", &e))?;

    // P6-T09: the site's own command key and certificate authority, made
    // now. Logged rather than failing the request: the site exists either
    // way, and enrolment makes whatever is missing before any device pins
    // anything — and fails if it cannot.
    let now = state.now();
    if let Err(e) = tendrix_canopy_common::sitekeys::SiteKeys::new(&state.config.ca_dir).create(id)
    {
        tracing::error!(site = %id, error = %e, "cannot make the site's command key yet");
    }
    if let Err(e) = crate::castore::site_ca(&state.config.ca_dir, &state.ca, id, now) {
        tracing::error!(site = %id, error = %e, "cannot make the site's authority yet");
    }

    let row = api::site(&state.pool, id)
        .await
        .map_err(|e| failed("cannot read back the site", &e))?
        .ok_or_else(Problem::internal)?;

    audit(
        &state,
        id,
        caller.account,
        "site_created",
        &json!({ "name": name }),
    )
    .await;
    Ok((StatusCode::CREATED, Json(summary(&row))))
}

/// `GET /v1/sites/{id}` — the whole thing: zones, devices, safety state.
pub async fn get(
    State(state): State<AppState>,
    site: SiteRole,
) -> Result<Json<wire::Site>, Problem> {
    let row = api::site(&state.pool, site.site)
        .await
        .map_err(|e| failed("cannot read a site", &e))?
        .ok_or_else(|| Problem::new(StatusCode::NOT_FOUND, "no-such-site", "No such site"))?;

    let zones = api::zones(&state.pool, site.site)
        .await
        .map_err(|e| failed("cannot read zones", &e))?;
    let devices = api::devices(&state.pool, site.site)
        .await
        .map_err(|e| failed("cannot read devices", &e))?;

    let now = state.now().unix_timestamp().unsigned_abs();
    let mut out = summary(&row);
    out.zones = zones.iter().map(|z| live_zone(z, now)).collect();
    out.devices = devices.iter().map(|d| device_view(d, now)).collect();
    let (hold, away) = api::site_switches(&state.pool, site.site)
        .await
        .map_err(|e| failed("cannot read hold and away", &e))?;
    // 0 is "until a person resumes" (`wire::Site`).
    out.hold_until = hold
        .map(|until| until.unwrap_or(0).unsigned_abs())
        .filter(|&until| until == 0 || until > now);
    out.away = away;
    // Safety state belongs to the hub and reaches Canopy over `up/event`.
    // Until a hub has sent one, or if what is stored cannot be read, the
    // honest answer is the default: `at: null`, which clients show as unknown.
    out.safety = api::site_safety(&state.pool, site.site)
        .await
        .map_err(|e| failed("cannot read the safety state", &e))?
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    Ok(Json(out))
}

fn summary(r: &api::SiteRow) -> wire::Site {
    wire::Site {
        id: r.id.to_string(),
        name: r.name.clone(),
        lat: r.lat,
        lon: r.lon,
        utc_offset_s: r.utc_offset_s,
        hold_until: None,
        away: false,
        zones: Vec::new(),
        devices: Vec::new(),
        safety: wire::Safety::default(),
    }
}

fn zone_view(z: &api::ZoneRow) -> wire::Zone {
    let windows = z
        .windows
        .as_array()
        .map(|ws| {
            ws.iter()
                .filter_map(|w| {
                    Some(wire::Window {
                        start_hour: u8::try_from(w.get("start_hour")?.as_u64()?).ok()?,
                        end_hour: u8::try_from(w.get("end_hour")?.as_u64()?).ok()?,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    wire::Zone {
        id: u16::try_from(z.hub_zone_id).unwrap_or(0),
        name: z.name.clone(),
        profile_key: z.profile_key.clone(),
        valve: u16::try_from(z.valve_output).unwrap_or(0),
        mode: match z.mode.as_str() {
            "auto" => wire::ZoneMode::Auto,
            "ask" => wire::ZoneMode::Ask,
            _ => wire::ZoneMode::Watch,
        },
        outdoor: z.outdoor,
        windows,
        pulse_s: z.pulse_s.unsigned_abs().into(),
        soak_s: z.soak_s.unsigned_abs().into(),
        max_daily_s: z.max_daily_s.unsigned_abs().into(),
        stale_after_s: z.stale_after_s.unsigned_abs().into(),
        rain_skip_mm: z.rain_skip_mm as f32,
        heat_boost_at_c: z.heat_boost_at_c as f32,
        heat_boost_pct: z.heat_boost_pct as f32,
        fallback: z.fallback,
        sensor_ids: sensor_ids(z),
        // Configuration only, which is all a command to the hub may carry;
        // [`live_zone`] adds the rest.
        state: wire::ZoneStateView::default(),
    }
}

/// A zone made before Canopy recorded sensors has none on file; its hub
/// reads it from the sensor of the same number.
fn sensor_ids(z: &api::ZoneRow) -> Vec<u32> {
    let ids: Vec<u32> = z
        .sensor_ids
        .iter()
        .filter_map(|&s| u32::try_from(s).ok())
        .collect();
    if ids.is_empty() {
        u32::try_from(z.hub_zone_id).into_iter().collect()
    } else {
        ids
    }
}

/// A zone with what its hub last said about it (`up/state`).
///
/// How old that is can only be judged here, when somebody asks: a hub that
/// has gone silent cannot send word of it.
fn live_zone(z: &api::ZoneRow, now: u64) -> wire::Zone {
    let mut zone = zone_view(z);
    let Some(said) = &z.state else {
        return zone;
    };
    let num = |key: &str| said.get(key).and_then(serde_json::Value::as_u64);
    let flag = |key: &str| said.get(key).and_then(serde_json::Value::as_bool) == Some(true);
    let moisture_at = num("moisture_at");
    // Cambium repeats this every minute, so a longer silence means nobody
    // knows what the valve is doing now.
    let current = num("at").is_some_and(|at| now.saturating_sub(at) < wire::DEVICE_OFFLINE_S);
    zone.state = wire::ZoneStateView {
        moisture_pct: said
            .get("moisture_pct")
            .and_then(serde_json::Value::as_f64)
            .map(|v| v as f32),
        moisture_at,
        moisture_stale: moisture_at.is_none_or(|at| now.saturating_sub(at) > zone.stale_after_s),
        watering_now: current && flag("watering_now"),
        in_cycle: current && flag("in_cycle"),
        approved: current && flag("approved"),
        watered_today_s: num("watered_today_s").unwrap_or(0),
        last_watering_end: num("last_watering_end"),
    };
    zone
}

fn device_view(d: &api::DeviceRow, now: u64) -> wire::Device {
    let last_seen = d.last_seen.map(|t| t.unix_timestamp().unsigned_abs());
    wire::Device {
        id: d.id.to_string(),
        name: d.name.clone(),
        kind: d.kind.clone(),
        fw_version: d.fw_version.clone().unwrap_or_default(),
        last_seen,
        battery_mv: d.battery_mv.map(|v| v.unsigned_abs()),
        rssi_dbm: d.rssi.map(i32::from),
        online: last_seen.is_some_and(|t| now.saturating_sub(t) < wire::DEVICE_OFFLINE_S),
    }
}

// --- zones ----------------------------------------------------------------

/// `GET /v1/sites/{id}/zones` — guest+.
pub async fn zones(
    State(state): State<AppState>,
    site: SiteRole,
) -> Result<Json<Vec<wire::Zone>>, Problem> {
    let rows = api::zones(&state.pool, site.site)
        .await
        .map_err(|e| failed("cannot read zones", &e))?;
    let now = state.now().unix_timestamp().unsigned_abs();
    Ok(Json(rows.iter().map(|z| live_zone(z, now)).collect()))
}

/// `POST /v1/sites/{id}/zones` — owner.
pub async fn create_zone(
    State(state): State<AppState>,
    site: SiteRole,
    Json(body): Json<NewZone>,
) -> Result<(StatusCode, Json<wire::Zone>), Problem> {
    let site = site.require_owner()?;
    if body.name.trim().is_empty() {
        return Err(Problem::bad_request("a zone needs a name"));
    }

    api::create_zone(
        &state.pool,
        site.site,
        body.id,
        body.name.trim(),
        &body.profile_key,
        body.valve,
    )
    .await
    .map_err(|e| failed("cannot create a zone", &e))?;

    audit(
        &state,
        site.site,
        site.caller.account,
        "zone_created",
        &json!({ "zone": body.id, "name": body.name }),
    )
    .await;

    let row = api::zone(&state.pool, site.site, body.id)
        .await
        .map_err(|e| failed("cannot read back the zone", &e))?
        .ok_or_else(Problem::internal)?;
    let zone = zone_view(&row);
    send_zone_config(&state, &site, &zone).await?;
    Ok((StatusCode::CREATED, Json(zone)))
}

/// `PATCH /v1/sites/{id}/zones/{zid}` — owner.
pub async fn patch_zone(
    State(state): State<AppState>,
    site: SiteRole,
    Path((_, zid)): Path<(Uuid, i32)>,
    Json(body): Json<ZonePatch>,
) -> Result<Json<wire::Zone>, Problem> {
    let site = site.require_owner()?;
    if body.pulse_s.is_some_and(|v| v <= 0) || body.max_daily_s.is_some_and(|v| v <= 0) {
        return Err(Problem::bad_request(
            "pulse_s and max_daily_s are above zero",
        ));
    }
    if body.soak_s.is_some_and(|v| v < 0) {
        return Err(Problem::bad_request("soak_s is not negative"));
    }
    if let Some(windows) = &body.windows {
        // A window that starts when it ends contains no hour at all, so the
        // zone would only ever get its emergency water.
        if windows.len() > 24
            || windows
                .iter()
                .any(|w| w.start_hour > 23 || w.end_hour > 24 || w.start_hour == w.end_hour)
        {
            return Err(Problem::bad_request(
                "a window starts at 0 to 23 and ends at another hour, up to 24",
            ));
        }
    }
    for (what, value, range) in [
        ("rain_skip_mm", body.rain_skip_mm, 0.0..=500.0),
        ("heat_boost_at_c", body.heat_boost_at_c, -20.0..=60.0),
        ("heat_boost_pct", body.heat_boost_pct, 0.0..=30.0),
    ] {
        if value.is_some_and(|v| !range.contains(&v)) {
            return Err(Problem::bad_request(format!(
                "{what} is between {} and {}",
                range.start(),
                range.end()
            )));
        }
    }

    let changed = api::update_zone(
        &state.pool,
        site.site,
        zid,
        &api::ZoneChange {
            name: body.name.as_deref(),
            profile_key: body.profile_key.as_deref(),
            mode: body.mode.map(mode_name),
            pulse_s: body.pulse_s,
            soak_s: body.soak_s,
            max_daily_s: body.max_daily_s,
            outdoor: body.outdoor,
            windows: body.windows.map(|w| json!(w)),
            rain_skip_mm: body.rain_skip_mm,
            heat_boost_at_c: body.heat_boost_at_c,
            heat_boost_pct: body.heat_boost_pct,
        },
    )
    .await
    .map_err(|e| failed("cannot update a zone", &e))?;

    if !changed {
        return Err(no_such_zone());
    }
    audit(
        &state,
        site.site,
        site.caller.account,
        "zone_changed",
        &json!({ "zone": zid }),
    )
    .await;

    let row = api::zone(&state.pool, site.site, zid)
        .await
        .map_err(|e| failed("cannot read back the zone", &e))?
        .ok_or_else(no_such_zone)?;
    let zone = zone_view(&row);
    send_zone_config(&state, &site, &zone).await?;
    Ok(Json(zone))
}

/// `DELETE /v1/sites/{id}/zones/{zid}` — owner.
pub async fn delete_zone(
    State(state): State<AppState>,
    site: SiteRole,
    Path((_, zid)): Path<(Uuid, i32)>,
) -> Result<StatusCode, Problem> {
    let site = site.require_owner()?;
    let row = api::zone(&state.pool, site.site, zid)
        .await
        .map_err(|e| failed("cannot read a zone", &e))?
        .ok_or_else(no_such_zone)?;
    let gone = api::delete_zone(&state.pool, site.site, zid)
        .await
        .map_err(|e| failed("cannot delete a zone", &e))?;
    if !gone {
        return Err(no_such_zone());
    }
    // The hub has no "delete zone" command; Watch notifies and never opens
    // a valve by itself, which is the safe thing to leave behind.
    let mut zone = zone_view(&row);
    zone.mode = wire::ZoneMode::Watch;
    send_zone_config(&state, &site, &zone).await?;
    audit(
        &state,
        site.site,
        site.caller.account,
        "zone_deleted",
        &json!({ "zone": zid }),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

#[must_use]
pub fn mode_name(mode: wire::ZoneMode) -> &'static str {
    match mode {
        wire::ZoneMode::Watch => "watch",
        wire::ZoneMode::Ask => "ask",
        wire::ZoneMode::Auto => "auto",
    }
}

/// APP-041 / HUB-023: the hub decides with Canopy's zone config, so every
/// change is sent down as a `set_zone_config` command. The hub still checks
/// it (Cambium) and Heartwood's own limits still bound it.
/// `canopy-workers` sends it again until the hub confirms it (DEC-031).
async fn send_zone_config(
    state: &AppState,
    site: &SiteRole,
    zone: &wire::Zone,
) -> Result<(), Problem> {
    let body = json!({ "kind": "set_zone_config", "detail": zone });
    api::create_command(&state.pool, site.site, site.caller.account, &body)
        .await
        .map_err(|e| failed("cannot send the zone to the hub", &e))?;
    Ok(())
}

fn no_such_zone() -> Problem {
    Problem::new(StatusCode::NOT_FOUND, "no-such-zone", "No such zone")
}

// --- members and profiles -------------------------------------------------

/// `POST /v1/sites/{id}/members` — owner.
pub async fn invite(
    State(state): State<AppState>,
    site: SiteRole,
    Json(body): Json<NewMember>,
) -> Result<StatusCode, Problem> {
    let site = site.require_owner()?;
    if !matches!(body.role.as_str(), "owner" | "member" | "guest") {
        return Err(Problem::bad_request("role is `owner`, `member` or `guest`"));
    }

    let account = auth::account_by_email(&state.pool, &body.email)
        .await
        .map_err(|e| failed("cannot look up an account", &e))?;
    // An address with no account is not told apart from one that has
    // declined — the reasoning of CLD-015 applied to invitations.
    let Some(account) = account else {
        return Ok(StatusCode::CREATED);
    };

    let expires_at = match body.expires_at {
        Some(t) => Some(
            time::OffsetDateTime::from_unix_timestamp(t)
                .map_err(|_| Problem::bad_request("`expires_at` is not a time"))?,
        ),
        None => None,
    };

    api::add_member(&state.pool, site.site, account.id, &body.role, expires_at)
        .await
        .map_err(|e| failed("cannot add a member", &e))?;
    audit(
        &state,
        site.site,
        site.caller.account,
        "member_invited",
        &json!({ "account": account.id, "role": body.role }),
    )
    .await;
    Ok(StatusCode::CREATED)
}

/// `GET /v1/sites/{id}/members` — owner, since it lists addresses.
pub async fn members(
    State(state): State<AppState>,
    site: SiteRole,
) -> Result<Json<Vec<Member>>, Problem> {
    let site = site.require_owner()?;
    let rows = api::members(&state.pool, site.site)
        .await
        .map_err(|e| failed("cannot read the members", &e))?;
    Ok(Json(
        rows.into_iter()
            .map(|m| Member {
                account_id: m.account_id,
                email: m.email,
                role: m.role,
                expires_at: m.expires_at.map(time::OffsetDateTime::unix_timestamp),
            })
            .collect(),
    ))
}

/// `DELETE /v1/sites/{id}/members/{account}` — owner. Never the last one.
pub async fn remove_member(
    State(state): State<AppState>,
    site: SiteRole,
    Path((_, account)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, Problem> {
    let site = site.require_owner()?;
    match api::remove_member(&state.pool, site.site, account, state.now())
        .await
        .map_err(|e| failed("cannot remove a member", &e))?
    {
        api::Removal::NotAMember => Err(Problem::new(
            StatusCode::NOT_FOUND,
            "no-such-member",
            "No such member",
        )),
        api::Removal::LastOwner => Err(Problem::new(
            StatusCode::CONFLICT,
            "last-owner",
            "The last owner cannot be removed",
        )
        .with_detail("Make somebody else an owner first.")),
        api::Removal::Removed => {
            audit(
                &state,
                site.site,
                site.caller.account,
                "member_removed",
                &json!({ "account": account }),
            )
            .await;
            Ok(StatusCode::NO_CONTENT)
        }
    }
}

/// `GET /v1/almanac` — anybody signed in.
///
/// From the code, not the database: a table has to be filled by somebody, and
/// a profile the hub does not know is a zone it refuses.
pub async fn almanac(_caller: Caller) -> Json<Vec<wire::Profile>> {
    Json(wire::Profile::builtin())
}

/// `GET /v1/sites/{id}/profiles` — guest+: the Almanac as this site's hub
/// has it, with the site's own profiles in place of the built-in ones.
pub async fn profiles(
    State(state): State<AppState>,
    site: SiteRole,
) -> Result<Json<Vec<wire::Profile>>, Problem> {
    let own = api::site_profiles(&state.pool, site.site)
        .await
        .map_err(|e| failed("cannot read the profiles", &e))?;
    let mut all = wire::Profile::builtin();
    for row in own {
        let own = profile_view(row);
        match all.iter_mut().find(|p| p.key == own.key) {
            Some(builtin) => *builtin = own,
            None => all.push(own),
        }
    }
    Ok(Json(all))
}

/// `POST /v1/sites/{id}/profiles` — owner. The site's own version of a plant
/// profile, sent on to the hub that decides with it (PRD-016, APP-043).
pub async fn upsert_profile(
    State(state): State<AppState>,
    site: SiteRole,
    Json(mut body): Json<wire::Profile>,
) -> Result<StatusCode, Problem> {
    let site = site.require_owner()?;
    if body.key.is_empty()
        || body.key.len() > 64
        || !body
            .key
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
    {
        return Err(Problem::bad_request(
            "key is up to 64 lowercase letters, digits and underscores",
        ));
    }
    body.name = body.name.trim().to_owned();
    if body.name.is_empty() || body.name.len() > 100 {
        return Err(Problem::bad_request("a profile needs a name"));
    }
    // The hub's own check, so it cannot refuse what is stored here.
    tendrix_seed::PlantProfile::from(&body)
        .validate()
        .map_err(Problem::bad_request)?;

    let row = api::ProfileRow {
        key: body.key.clone(),
        name: body.name.clone(),
        moisture_low: body.moisture_low.into(),
        moisture_high: body.moisture_high.into(),
        temp_min_c: body.temp_min_c.into(),
        temp_max_c: body.temp_max_c.into(),
        humidity_min: body.humidity_min.into(),
        humidity_max: body.humidity_max.into(),
    };
    api::upsert_profile(&state.pool, site.site, &row)
        .await
        .map_err(|e| failed("cannot save a profile", &e))?;
    let command = json!({ "kind": "set_profile", "detail": body });
    api::create_command(&state.pool, site.site, site.caller.account, &command)
        .await
        .map_err(|e| failed("cannot send the profile to the hub", &e))?;
    audit(
        &state,
        site.site,
        site.caller.account,
        "profile_saved",
        &json!({ "key": body.key }),
    )
    .await;
    Ok(StatusCode::CREATED)
}

fn profile_view(p: api::ProfileRow) -> wire::Profile {
    wire::Profile {
        key: p.key,
        name: p.name,
        moisture_low: p.moisture_low as f32,
        moisture_high: p.moisture_high as f32,
        temp_min_c: p.temp_min_c as f32,
        temp_max_c: p.temp_max_c as f32,
        humidity_min: p.humidity_min as f32,
        humidity_max: p.humidity_max as f32,
    }
}

// --- shared ---------------------------------------------------------------

/// CLD-033: every write that changes a site is recorded with the account
/// that made it.
///
/// Deliberately not fallible from the caller's point of view. A write that
/// succeeded and an audit row that did not is worth a loud log line, but
/// failing the request would mean telling somebody their zone was not
/// renamed when it was.
pub async fn audit(
    state: &AppState,
    site: Uuid,
    account: Uuid,
    kind: &str,
    body: &serde_json::Value,
) {
    if let Err(e) = api::audit(&state.pool, site, account, state.now(), kind, body).await {
        tracing::error!(error = %e, kind, %site, "a change was made but not recorded");
    }
}

pub(crate) fn failed(context: &str, e: &impl std::fmt::Display) -> Problem {
    tracing::error!(error = %e, "{context}");
    Problem::internal()
}
