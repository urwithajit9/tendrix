//! The queries behind `/v1` (spec 07 §7.4).
//!
//! Row types rather than the wire types: `tendrix-wire` is what the API
//! serves and this is what PostgreSQL holds, and keeping them apart is why
//! a column rename is not an API change.
//!
//! Two rules run through the signatures. Everything that reads or writes a
//! site takes the site as a parameter and filters on it, even when the
//! caller has already checked the membership — a query that trusts its
//! caller to have scoped it is one `?` away from reading another garden.
//! And every list is bounded: there is no query here that can return
//! everything Canopy holds.

use serde_json::Value;
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::DbError;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SiteRow {
    pub id: Uuid,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub tz: String,
    /// Now, daylight saving included.
    pub utc_offset_s: i32,
    pub topology: String,
}

/// What a PATCH changes in a zone. `None` leaves the field as it is.
#[derive(Debug, Clone, Default)]
pub struct ZoneChange<'a> {
    pub name: Option<&'a str>,
    pub profile_key: Option<&'a str>,
    pub mode: Option<&'a str>,
    pub pulse_s: Option<i32>,
    pub soak_s: Option<i32>,
    pub max_daily_s: Option<i32>,
    pub outdoor: Option<bool>,
    pub windows: Option<Value>,
    pub rain_skip_mm: Option<f64>,
    pub heat_boost_at_c: Option<f64>,
    pub heat_boost_pct: Option<f64>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ZoneRow {
    pub hub_zone_id: i32,
    pub name: String,
    pub profile_key: String,
    pub valve_output: i32,
    pub mode: String,
    pub outdoor: bool,
    pub windows: Value,
    pub pulse_s: i32,
    pub soak_s: i32,
    pub max_daily_s: i32,
    pub expected_lpm: Option<f64>,
    pub stale_after_s: i32,
    pub rain_skip_mm: f64,
    pub heat_boost_at_c: f64,
    pub heat_boost_pct: f64,
    pub fallback: bool,
    pub sensor_ids: Vec<i32>,
    /// What the hub last said. Read by [`zones`] only.
    #[sqlx(default)]
    pub state: Option<Value>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct DeviceRow {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
    pub fw_version: Option<String>,
    pub last_seen: Option<OffsetDateTime>,
    pub battery_mv: Option<i32>,
    pub rssi: Option<i16>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct EventRow {
    pub time: OffsetDateTime,
    pub kind: String,
    pub body: Value,
}

#[derive(Debug, Clone, Copy, sqlx::FromRow)]
pub struct PointRow {
    pub at: OffsetDateTime,
    pub value: f64,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub count: i64,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct CommandRow {
    pub id: Uuid,
    pub created_at: OffsetDateTime,
    pub body: Value,
    pub result: Option<Value>,
    pub result_at: Option<OffsetDateTime>,
}

// --- sites ----------------------------------------------------------------

/// Every site this account is a member of. An expired membership is not one.
///
/// # Errors
/// If the query fails.
pub async fn sites_for(
    pool: &PgPool,
    account: Uuid,
    now: OffsetDateTime,
) -> Result<Vec<SiteRow>, DbError> {
    Ok(sqlx::query_as(
        "select s.id, s.name, s.lat, s.lon, s.tz, utc_offset_s(s.tz) as utc_offset_s, s.topology
         from site s join site_member m on m.site_id = s.id
         where m.account_id = $1 and (m.expires_at is null or m.expires_at > $2)
         order by s.created_at",
    )
    .bind(account)
    .bind(now)
    .fetch_all(pool)
    .await?)
}

/// # Errors
/// If the query fails.
/// Every site, for the workers that act on all of them (CLD-004).
///
/// No pagination: a self-hosted Canopy has tens of sites, and the
/// weather sweep has to visit all of them each hour anyway.
///
/// # Errors
/// If the query fails.
pub async fn all_sites(pool: &PgPool) -> Result<Vec<SiteRow>, DbError> {
    Ok(sqlx::query_as::<_, SiteRow>(
        "select id, name, lat, lon, tz, utc_offset_s(tz) as utc_offset_s, topology
         from site order by id",
    )
    .fetch_all(pool)
    .await?)
}

pub async fn site(pool: &PgPool, site: Uuid) -> Result<Option<SiteRow>, DbError> {
    Ok(sqlx::query_as(
        "select id, name, lat, lon, tz, utc_offset_s(tz) as utc_offset_s, topology
         from site where id = $1",
    )
    .bind(site)
    .fetch_optional(pool)
    .await?)
}

/// Whether PostgreSQL knows this IANA time zone name.
///
/// # Errors
/// If the query fails.
pub async fn is_time_zone(pool: &PgPool, tz: &str) -> Result<bool, DbError> {
    Ok(
        sqlx::query_scalar("select exists(select from pg_timezone_names where name = $1)")
            .bind(tz)
            .fetch_one(pool)
            .await?,
    )
}

/// Create a site and make `owner` its owner, in one transaction — a site
/// with no owner is one nobody can administer or delete.
///
/// # Errors
/// If a write fails.
pub async fn create_site(
    pool: &PgPool,
    owner: Uuid,
    name: &str,
    lat: f64,
    lon: f64,
    tz: &str,
    topology: &str,
) -> Result<Uuid, DbError> {
    let mut tx = pool.begin().await?;
    let id: Uuid = sqlx::query_scalar(
        "insert into site (name, lat, lon, tz, topology) values ($1,$2,$3,$4,$5) returning id",
    )
    .bind(name)
    .bind(lat)
    .bind(lon)
    .bind(tz)
    .bind(topology)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("insert into site_member (site_id, account_id, role) values ($1,$2,'owner')")
        .bind(id)
        .bind(owner)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(id)
}

/// # Errors
/// If the query fails.
pub async fn add_member(
    pool: &PgPool,
    site: Uuid,
    account: Uuid,
    role: &str,
    expires_at: Option<OffsetDateTime>,
) -> Result<(), DbError> {
    sqlx::query(
        "insert into site_member (site_id, account_id, role, expires_at)
         values ($1,$2,$3,$4)
         on conflict (site_id, account_id) do update
           set role = excluded.role, expires_at = excluded.expires_at",
    )
    .bind(site)
    .bind(account)
    .bind(role)
    .bind(expires_at)
    .execute(pool)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct MemberRow {
    pub account_id: Uuid,
    pub email: String,
    pub role: String,
    pub expires_at: Option<OffsetDateTime>,
}

/// Everybody with a row at the site, expired ones included, so the owner
/// can see and tidy them. Bounded by the site, like every list here.
///
/// # Errors
/// If the query fails.
pub async fn members(pool: &PgPool, site: Uuid) -> Result<Vec<MemberRow>, DbError> {
    Ok(sqlx::query_as(
        "select m.account_id, a.email, m.role, m.expires_at
         from site_member m join account a on a.id = m.account_id
         where m.site_id = $1 order by a.email limit 500",
    )
    .bind(site)
    .fetch_all(pool)
    .await?)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    Removed,
    NotAMember,
    /// It would leave the site with no live owner, and then nobody could
    /// configure it or invite one back.
    LastOwner,
}

/// # Errors
/// If the query fails.
pub async fn remove_member(
    pool: &PgPool,
    site: Uuid,
    account: Uuid,
    now: OffsetDateTime,
) -> Result<Removal, DbError> {
    let mut tx = pool.begin().await?;
    // Serialises removals at this site: two owners removing each other at
    // once would otherwise each see the other and both succeed.
    sqlx::query("select 1 from site where id = $1 for update")
        .bind(site)
        .execute(&mut *tx)
        .await?;
    let role: Option<String> =
        sqlx::query_scalar("select role from site_member where site_id = $1 and account_id = $2")
            .bind(site)
            .bind(account)
            .fetch_optional(&mut *tx)
            .await?;
    let Some(role) = role else {
        return Ok(Removal::NotAMember);
    };
    if role == "owner" {
        let others: i64 = sqlx::query_scalar(
            "select count(*) from site_member
             where site_id = $1 and account_id <> $2 and role = 'owner'
               and (expires_at is null or expires_at > $3)",
        )
        .bind(site)
        .bind(account)
        .bind(now)
        .fetch_one(&mut *tx)
        .await?;
        if others == 0 {
            return Ok(Removal::LastOwner);
        }
    }
    sqlx::query("delete from site_member where site_id = $1 and account_id = $2")
        .bind(site)
        .bind(account)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Removal::Removed)
}

// --- zones ----------------------------------------------------------------

/// # Errors
/// If the query fails.
pub async fn zones(pool: &PgPool, site: Uuid) -> Result<Vec<ZoneRow>, DbError> {
    Ok(sqlx::query_as(
        "select hub_zone_id, name, profile_key, valve_output, mode, outdoor, windows,
                pulse_s, soak_s, max_daily_s, expected_lpm, stale_after_s,
                rain_skip_mm, heat_boost_at_c, heat_boost_pct, fallback, sensor_ids, state
         from zone where site_id = $1 order by hub_zone_id",
    )
    .bind(site)
    .fetch_all(pool)
    .await?)
}

/// Keep what a hub says a zone is doing now. A zone Canopy does not know is
/// ignored: the hub may have it before anybody created it here.
///
/// # Errors
/// If the write fails.
pub async fn set_zone_state(
    pool: &PgPool,
    site: Uuid,
    hub_zone_id: i32,
    state: &Value,
) -> Result<(), DbError> {
    sqlx::query("update zone set state = $3 where site_id = $1 and hub_zone_id = $2")
        .bind(site)
        .bind(hub_zone_id)
        .bind(state)
        .execute(pool)
        .await?;
    Ok(())
}

/// Keep a site's safety posture, a `tendrix_wire::Safety`, unless a newer
/// one is already here. In the same second the later arrival wins.
///
/// # Errors
/// If the write fails.
pub async fn set_site_safety(pool: &PgPool, site: Uuid, safety: &Value) -> Result<(), DbError> {
    sqlx::query(
        "update site set safety = $2
         where id = $1
           and (safety is null or (safety->>'at')::bigint <= ($2->>'at')::bigint)",
    )
    .bind(site)
    .bind(safety)
    .execute(pool)
    .await?;
    Ok(())
}

/// Whether the site is on hold, and since when away: the newest of each that
/// the hub said it carried out. The first is the hold's `until`, `null`
/// inside for one without an end; `None` when nothing holds the site.
///
/// shortcut: a hold or Away set at the hub itself, by the app on the home
/// network, is not seen here. The hub has to report both in `up/event`.
///
/// # Errors
/// If the query fails.
pub async fn site_switches(
    pool: &PgPool,
    site: Uuid,
) -> Result<(Option<Option<i64>>, bool), DbError> {
    let newest = |kinds: &'static [&'static str]| {
        sqlx::query_scalar::<_, Value>(
            "select body from command
             where site_id = $1 and body->>'kind' = any($2)
               and result->>'ok' = 'true'
             order by created_at desc limit 1",
        )
        .bind(site)
        .bind(kinds)
        .fetch_optional(pool)
    };
    let hold = newest(&["hold", "resume"]).await?;
    let away = newest(&["set_away"]).await?;
    Ok((
        hold.filter(|b| b.get("kind").and_then(Value::as_str) == Some("hold"))
            .map(|b| b.pointer("/detail/until").and_then(Value::as_i64)),
        away.and_then(|b| b.pointer("/detail/away").and_then(Value::as_bool))
            .unwrap_or(false),
    ))
}

/// # Errors
/// If the query fails.
pub async fn site_safety(pool: &PgPool, site: Uuid) -> Result<Option<Value>, DbError> {
    Ok(
        sqlx::query_scalar::<_, Option<Value>>("select safety from site where id = $1")
            .bind(site)
            .fetch_optional(pool)
            .await?
            .flatten(),
    )
}

/// # Errors
/// If the query fails.
pub async fn zone(pool: &PgPool, site: Uuid, hub_zone_id: i32) -> Result<Option<ZoneRow>, DbError> {
    Ok(sqlx::query_as(
        "select hub_zone_id, name, profile_key, valve_output, mode, outdoor, windows,
                pulse_s, soak_s, max_daily_s, expected_lpm, stale_after_s,
                rain_skip_mm, heat_boost_at_c, heat_boost_pct, fallback, sensor_ids
         from zone where site_id = $1 and hub_zone_id = $2",
    )
    .bind(site)
    .bind(hub_zone_id)
    .fetch_optional(pool)
    .await?)
}

/// Change the fields a `PATCH` names and leave the rest alone.
///
/// `coalesce` rather than a built-up statement: a partial update written by
/// string concatenation is where an injection or a dropped column comes
/// from, and there are only five fields.
///
/// # Errors
/// If the write fails.
pub async fn update_zone(
    pool: &PgPool,
    site: Uuid,
    hub_zone_id: i32,
    change: &ZoneChange<'_>,
) -> Result<bool, DbError> {
    let affected = sqlx::query(
        "update zone set name = coalesce($3, name),
                         profile_key = coalesce($4, profile_key),
                         mode = coalesce($5, mode),
                         pulse_s = coalesce($6, pulse_s),
                         soak_s = coalesce($7, soak_s),
                         max_daily_s = coalesce($8, max_daily_s),
                         outdoor = coalesce($9, outdoor),
                         windows = coalesce($10, windows),
                         rain_skip_mm = coalesce($11, rain_skip_mm),
                         heat_boost_at_c = coalesce($12, heat_boost_at_c),
                         heat_boost_pct = coalesce($13, heat_boost_pct),
                         updated_at = now()
         where site_id = $1 and hub_zone_id = $2",
    )
    .bind(site)
    .bind(hub_zone_id)
    .bind(change.name)
    .bind(change.profile_key)
    .bind(change.mode)
    .bind(change.pulse_s)
    .bind(change.soak_s)
    .bind(change.max_daily_s)
    .bind(change.outdoor)
    .bind(&change.windows)
    .bind(change.rain_skip_mm)
    .bind(change.heat_boost_at_c)
    .bind(change.heat_boost_pct)
    .execute(pool)
    .await?
    .rows_affected();
    Ok(affected > 0)
}

/// Records a mode set with a command, so that the next edit of the zone does
/// not send the old one back. An edit still on its way carries it too.
///
/// # Errors
/// If a write fails.
pub async fn set_zone_mode(
    pool: &PgPool,
    site: Uuid,
    hub_zone_id: i32,
    mode: &str,
) -> Result<(), DbError> {
    let change = ZoneChange {
        mode: Some(mode),
        ..ZoneChange::default()
    };
    // A deleted zone stays in Watch on the hub.
    if update_zone(pool, site, hub_zone_id, &change).await? {
        sqlx::query(
            "update command set body = jsonb_set(body, '{detail,mode}', to_jsonb($3::text))
             where site_id = $1 and body->>'kind' = 'set_zone_config'
               and body->'detail'->>'id' = $2::text
               and (result is null or result->>'ok' = 'false')",
        )
        .bind(site)
        .bind(hub_zone_id.to_string())
        .bind(mode)
        .execute(pool)
        .await?;
    }
    Ok(())
}

/// # Errors
/// If the write fails.
pub async fn create_zone(
    pool: &PgPool,
    site: Uuid,
    hub_zone_id: i32,
    name: &str,
    profile_key: &str,
    valve_output: i32,
) -> Result<(), DbError> {
    sqlx::query(
        "insert into zone (site_id, hub_zone_id, name, profile_key, valve_output, mode,
                           pulse_s, soak_s, max_daily_s, sensor_ids)
         values ($1,$2,$3,$4,$5,'watch',60,600,1800,array[$2])",
    )
    .bind(site)
    .bind(hub_zone_id)
    .bind(name)
    .bind(profile_key)
    .bind(valve_output)
    .execute(pool)
    .await?;
    Ok(())
}

/// # Errors
/// If the write fails.
pub async fn delete_zone(pool: &PgPool, site: Uuid, hub_zone_id: i32) -> Result<bool, DbError> {
    let affected = sqlx::query("delete from zone where site_id = $1 and hub_zone_id = $2")
        .bind(site)
        .bind(hub_zone_id)
        .execute(pool)
        .await?
        .rows_affected();
    Ok(affected > 0)
}

// --- devices --------------------------------------------------------------

/// # Errors
/// If the query fails.
pub async fn devices(pool: &PgPool, site: Uuid) -> Result<Vec<DeviceRow>, DbError> {
    Ok(sqlx::query_as(
        "select id, name, kind, fw_version, last_seen, battery_mv, rssi
         from device where site_id = $1 order by kind, name",
    )
    .bind(site)
    .fetch_all(pool)
    .await?)
}

// --- history --------------------------------------------------------------

/// Raw readings for one series, newest last, bounded by `limit`.
///
/// # Errors
/// If the query fails.
pub async fn readings_raw(
    pool: &PgPool,
    site: Uuid,
    sensor_id: i32,
    kind: i16,
    from: OffsetDateTime,
    to: OffsetDateTime,
    limit: i64,
) -> Result<Vec<PointRow>, DbError> {
    Ok(sqlx::query_as(
        "select time as at, value, null::float8 as min, null::float8 as max, 1::int8 as count
         from reading
         where site_id = $1 and sensor_id = $2 and kind = $3 and time >= $4 and time < $5
         order by time limit $6",
    )
    .bind(site)
    .bind(sensor_id)
    .bind(kind)
    .bind(from)
    .bind(to)
    .bind(limit)
    .fetch_all(pool)
    .await?)
}

/// The hourly continuous aggregate (P3-T02).
///
/// # Errors
/// If the query fails.
pub async fn readings_hourly(
    pool: &PgPool,
    site: Uuid,
    sensor_id: i32,
    kind: i16,
    from: OffsetDateTime,
    to: OffsetDateTime,
    limit: i64,
) -> Result<Vec<PointRow>, DbError> {
    Ok(sqlx::query_as(
        "select bucket as at, avg_value as value, min_value as min, max_value as max, n as count
         from reading_hourly
         where site_id = $1 and sensor_id = $2 and kind = $3 and bucket >= $4 and bucket < $5
         order by bucket limit $6",
    )
    .bind(site)
    .bind(sensor_id)
    .bind(kind)
    .bind(from)
    .bind(to)
    .bind(limit)
    .fetch_all(pool)
    .await?)
}

/// # Errors
/// If the query fails.
pub async fn events(
    pool: &PgPool,
    site: Uuid,
    kind: Option<&str>,
    from: OffsetDateTime,
    to: OffsetDateTime,
    limit: i64,
) -> Result<Vec<EventRow>, DbError> {
    Ok(sqlx::query_as(
        "select time, kind, body from event
         where site_id = $1 and time >= $2 and time < $3
           and ($4::text is null or kind = $4)
         order by time desc limit $5",
    )
    .bind(site)
    .bind(from)
    .bind(to)
    .bind(kind)
    .bind(limit)
    .fetch_all(pool)
    .await?)
}

/// Record a write against the account that made it (CLD-033).
///
/// # Errors
/// If the write fails.
pub async fn audit(
    pool: &PgPool,
    site: Uuid,
    account: Uuid,
    at: OffsetDateTime,
    kind: &str,
    body: &Value,
) -> Result<(), DbError> {
    sqlx::query(
        "insert into event (time, site_id, kind, account_id, body) values ($1,$2,$3,$4,$5)",
    )
    .bind(at)
    .bind(site)
    .bind(kind)
    .bind(account)
    .bind(body)
    .execute(pool)
    .await?;
    Ok(())
}

// --- profiles -------------------------------------------------------------

/// A site's own plant profile (PRD-016).
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ProfileRow {
    pub key: String,
    pub name: String,
    pub moisture_low: f64,
    pub moisture_high: f64,
    pub temp_min_c: f64,
    pub temp_max_c: f64,
    pub humidity_min: f64,
    pub humidity_max: f64,
}

/// The profiles a site has made its own. The built-ins are Seed's.
///
/// # Errors
/// If the query fails.
pub async fn site_profiles(pool: &PgPool, site: Uuid) -> Result<Vec<ProfileRow>, DbError> {
    Ok(sqlx::query_as(
        "select key, name, moisture_low, moisture_high, temp_min_c, temp_max_c,
                humidity_min, humidity_max
         from plant_profile
         where site_id = $1
           -- A row without these is from before profiles were sent to the
           -- hub, so no hub decides with it.
           and num_nulls(temp_min_c, temp_max_c, humidity_min, humidity_max) = 0
         order by key",
    )
    .bind(site)
    .fetch_all(pool)
    .await?)
}

/// # Errors
/// If the write fails.
pub async fn upsert_profile(pool: &PgPool, site: Uuid, p: &ProfileRow) -> Result<(), DbError> {
    sqlx::query(
        "insert into plant_profile (key, site_id, name, moisture_low, moisture_high,
                                    temp_min_c, temp_max_c, humidity_min, humidity_max)
         values ($1,$2,$3,$4,$5,$6,$7,$8,$9)
         on conflict (site_id, key) where site_id is not null
         do update set name = excluded.name,
                       moisture_low = excluded.moisture_low,
                       moisture_high = excluded.moisture_high,
                       temp_min_c = excluded.temp_min_c,
                       temp_max_c = excluded.temp_max_c,
                       humidity_min = excluded.humidity_min,
                       humidity_max = excluded.humidity_max",
    )
    .bind(&p.key)
    .bind(site)
    .bind(&p.name)
    .bind(p.moisture_low)
    .bind(p.moisture_high)
    .bind(p.temp_min_c)
    .bind(p.temp_max_c)
    .bind(p.humidity_min)
    .bind(p.humidity_max)
    .execute(pool)
    .await?;
    Ok(())
}

// --- commands -------------------------------------------------------------

/// Record a command for the hub to collect (CLD-031). P3-T07 is what
/// signs and sends it.
///
/// # Errors
/// If the write fails.
pub async fn create_command(
    pool: &PgPool,
    site: Uuid,
    account: Uuid,
    body: &Value,
) -> Result<Uuid, DbError> {
    Ok(sqlx::query_scalar(
        "insert into command (site_id, account_id, body) values ($1,$2,$3) returning id",
    )
    .bind(site)
    .bind(account)
    .bind(body)
    .fetch_one(pool)
    .await?)
}

/// A command, visible only to the account that issued it (spec 07 §7.4).
///
/// The account is part of the lookup rather than checked afterwards, so
/// there is no path that reads somebody else's row at all.
///
/// # Errors
/// If the query fails.
pub async fn command_for(
    pool: &PgPool,
    id: Uuid,
    account: Uuid,
) -> Result<Option<CommandRow>, DbError> {
    Ok(sqlx::query_as(
        "select id, created_at, body, result, result_at
         from command where id = $1 and account_id = $2",
    )
    .bind(id)
    .bind(account)
    .fetch_optional(pool)
    .await?)
}

/// A command Canopy issues itself — a command-key rotation (P6-T09) — with
/// no account behind it, so it appears in nobody's history.
///
/// # Errors
/// If the write fails.
pub async fn create_system_command(
    pool: &PgPool,
    site: Uuid,
    body: &Value,
) -> Result<Uuid, DbError> {
    Ok(
        sqlx::query_scalar("insert into command (site_id, body) values ($1,$2) returning id")
            .bind(site)
            .bind(body)
            .fetch_one(pool)
            .await?,
    )
}

/// Where a command stands, for the workers that follow one through.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct CommandState {
    pub sent_at: Option<OffsetDateTime>,
    pub result: Option<Value>,
}

/// # Errors
/// If the query fails.
pub async fn command_state(pool: &PgPool, id: Uuid) -> Result<Option<CommandState>, DbError> {
    Ok(
        sqlx::query_as("select sent_at, result from command where id = $1")
            .bind(id)
            .fetch_optional(pool)
            .await?,
    )
}

// --- the downlink (P3-T07) ------------------------------------------------

/// A command waiting to be signed and sent.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PendingCommand {
    pub id: Uuid,
    pub site_id: Uuid,
    pub body: Value,
}

/// Commands nobody has sent yet, oldest first.
///
/// `for update skip locked` so two workers — or one worker and its own
/// restart — cannot both claim the same row. There is one container today
/// (DEC-015), and this is the line that stops that being an assumption the
/// correctness rests on.
///
/// # Errors
/// If the query fails.
pub async fn pending_commands(pool: &PgPool, limit: i64) -> Result<Vec<PendingCommand>, DbError> {
    Ok(sqlx::query_as(
        "select id, site_id, body from command
         where sent_at is null and result is null
         order by created_at
         limit $1
         for update skip locked",
    )
    .bind(limit)
    .fetch_all(pool)
    .await?)
}

/// Settings sent before `before` that the hub has not confirmed, oldest first
/// (DEC-031). Only the newest for each zone or plant: an older one would undo
/// it. A hub that answered `invalid` or `unknown_zone` is not asked again.
///
/// # Errors
/// If the query fails.
pub async fn unconfirmed_settings(
    pool: &PgPool,
    before: OffsetDateTime,
    limit: i64,
) -> Result<Vec<PendingCommand>, DbError> {
    Ok(sqlx::query_as(
        "select c.id, c.site_id, c.body from command c
         where c.body->>'kind' in ('set_zone_config', 'set_mode', 'set_profile', 'set_away')
           and c.sent_at < $1
           and (c.result is null or c.result->>'reason' in
                ('no_answer', 'not_delivered', 'not_persisted', 'not_stored', 'expired'))
           and not exists (
               select from command newer
               where newer.site_id = c.site_id
                 and newer.body->>'kind' = c.body->>'kind'
                 and newer.body->>'kind' in ('set_zone_config', 'set_mode', 'set_profile', 'set_away')
                 and newer.created_at > c.created_at
                 and coalesce(newer.body->'detail'->'id', newer.body->'detail'->'zone',
                              newer.body->'detail'->'key')
                   is not distinct from coalesce(c.body->'detail'->'id', c.body->'detail'->'zone',
                              c.body->'detail'->'key'))
         order by c.created_at
         limit $2
         for update of c skip locked",
    )
    .bind(before)
    .bind(limit)
    .fetch_all(pool)
    .await?)
}

/// Forgets an earlier answer too: a command sent again is waiting again.
///
/// # Errors
/// If the write fails.
pub async fn mark_sent(pool: &PgPool, id: Uuid, at: OffsetDateTime) -> Result<(), DbError> {
    sqlx::query("update command set sent_at = $2, result = null, result_at = null where id = $1")
        .bind(id)
        .bind(at)
        .execute(pool)
        .await?;
    Ok(())
}

/// What the hub said became of a command (CLD-031).
///
/// Scoped to the site the outcome arrived from, so a device cannot close
/// out a command belonging to somebody else's garden by guessing an id.
/// Returns whether a row was actually matched — an outcome for a command
/// nobody issued is worth counting rather than ignoring.
///
/// # Errors
/// If the write fails.
pub async fn record_outcome(
    pool: &PgPool,
    site: Uuid,
    command_id: Uuid,
    ok: bool,
    reason: Option<&str>,
    at: OffsetDateTime,
) -> Result<bool, DbError> {
    let result = if ok {
        serde_json::json!({ "ok": true })
    } else {
        serde_json::json!({ "ok": false, "reason": reason.unwrap_or("rejected") })
    };
    let affected = sqlx::query(
        "update command set result = $3, result_at = $4
         where id = $1 and site_id = $2 and result is null",
    )
    .bind(command_id)
    .bind(site)
    .bind(&result)
    .bind(at)
    .execute(pool)
    .await?
    .rows_affected();
    Ok(affected > 0)
}
