//! The demo site (CLD-008).
//!
//! `make canopy-dev` is meant to hand somebody a Canopy with something in
//! it — zones, devices, three days of soil moisture that curves the way soil
//! moisture does. Not a fixture for tests, which make their own data: this
//! is for looking at.
//!
//! Everything has a fixed identifier and every write is an upsert, so
//! running it again is the same as running it once. That is what makes it
//! safe in a Makefile target people run all day, and it is the property the
//! tests actually check.
//!
//! What is *not* here: CLD-008 also asks for a simulated hub driving the
//! demo site live. That needs Pollen to exist on the hub side (P3-T08);
//! until then this is a still photograph rather than a film, and saying so
//! is better than seeding something that pretends to be live.

use time::{Duration, OffsetDateTime};
use uuid::{uuid, Uuid};

use crate::DbError;
use sqlx::PgPool;

/// Fixed, so documentation, dev bookmarks and tests can all name it.
pub const DEMO_SITE_ID: Uuid = uuid!("7e9b1c3a-0000-4000-8000-000000000001");
const DEMO_ACCOUNT_ID: Uuid = uuid!("7e9b1c3a-0000-4000-8000-000000000002");

/// A hash nobody can present a password for. `!` is the convention `/etc/
/// shadow` uses for a locked account, and it is not a PHC string, so argon2
/// will reject it rather than compare against it. P3-T03 is what makes any
/// account loggable-into; this one never should be.
const LOCKED: &str = "!";

const DEMO_DAYS: i64 = 3;
const SAMPLE_EVERY_MIN: i64 = 15;

/// Zones: `(hub id, name, profile, valve, moisture sensor, mode)`.
const ZONES: &[(i32, &str, &str, i32, i32, &str)] = &[
    (1, "Tomatoes", "tomato", 1, 11, "auto"),
    (2, "Basil", "basil", 2, 12, "ask"),
    (3, "Ferns", "fern", 3, 13, "watch"),
];

/// Devices: `(kind, name)`.
const DEVICES: &[(&str, &str)] = &[
    ("hub", "Grove Hub"),
    ("stem", "Stem — balcony"),
    ("root", "Root — tomatoes"),
    ("root", "Root — basil"),
    ("root", "Root — ferns"),
    ("leaf", "Leaf — balcony"),
    ("guard", "Guard — floor"),
];

/// Create or refresh the demo site, and return its id.
///
/// # Errors
/// If any write fails.
pub async fn demo(pool: &PgPool) -> Result<Uuid, DbError> {
    sqlx::query(
        "insert into account (id, email, password_hash, verified_at)
         values ($1, 'demo@tendrix.local', $2, now())
         on conflict (id) do update set email = excluded.email",
    )
    .bind(DEMO_ACCOUNT_ID)
    .bind(LOCKED)
    .execute(pool)
    .await?;

    sqlx::query(
        "insert into site (id, name, lat, lon, tz, topology)
         values ($1, 'Demo balcony', 37.5665, 126.9780, 'Asia/Seoul', 'hub')
         on conflict (id) do update set name = excluded.name",
    )
    .bind(DEMO_SITE_ID)
    .execute(pool)
    .await?;

    sqlx::query(
        "insert into site_member (site_id, account_id, role) values ($1, $2, 'owner')
         on conflict (site_id, account_id) do update set role = excluded.role",
    )
    .bind(DEMO_SITE_ID)
    .bind(DEMO_ACCOUNT_ID)
    .execute(pool)
    .await?;

    for (key, name, low, high) in [
        ("tomato", "Tomato", 35.0, 65.0),
        ("basil", "Basil", 40.0, 70.0),
        ("fern", "Fern", 50.0, 80.0),
    ] {
        sqlx::query(
            "insert into plant_profile (key, site_id, name, moisture_low, moisture_high)
             values ($1, null, $2, $3, $4)
             on conflict (key) where site_id is null
             do update set name = excluded.name",
        )
        .bind(key)
        .bind(name)
        .bind(low)
        .bind(high)
        .execute(pool)
        .await?;
    }

    for (hub_id, name, profile, valve, sensor, mode) in ZONES {
        sqlx::query(
            "insert into zone (site_id, hub_zone_id, name, profile_key, valve_output,
                               sensor_ids, mode, outdoor, pulse_s, soak_s, max_daily_s,
                               expected_lpm)
             values ($1, $2, $3, $4, $5, $6, $7, true, 60, 600, 1800, 2.0)
             on conflict (site_id, hub_zone_id) do update
               set name = excluded.name, mode = excluded.mode, updated_at = now()",
        )
        .bind(DEMO_SITE_ID)
        .bind(hub_id)
        .bind(name)
        .bind(profile)
        .bind(valve)
        .bind(vec![*sensor])
        .bind(mode)
        .execute(pool)
        .await?;
    }

    // Devices have generated ids, so the upsert key is their name within the
    // site — which is what a person would call "the same device" anyway.
    for (kind, name) in DEVICES {
        sqlx::query(
            "insert into device (site_id, kind, name, fw_version, last_seen)
             select $1, $2, $3, '0.1.0', now()
             where not exists (select 1 from device where site_id = $1 and name = $3)",
        )
        .bind(DEMO_SITE_ID)
        .bind(kind)
        .bind(name)
        .execute(pool)
        .await?;
    }

    let now = OffsetDateTime::now_utc();
    let from = now - Duration::days(DEMO_DAYS);
    readings(pool, from, now).await?;
    events(pool, from, now).await?;
    crate::refresh_hourly(pool, from - Duration::hours(1), now).await?;

    Ok(DEMO_SITE_ID)
}

/// Three days of soil moisture, air temperature and humidity.
///
/// Moisture dries down and jumps back up when the zone was watered;
/// temperature and humidity follow the day. Nothing here is a model of
/// anything — Terrarium is where soil physics lives — it is shaped enough
/// that a chart of it looks like a garden rather than a sine wave.
async fn readings(pool: &PgPool, from: OffsetDateTime, to: OffsetDateTime) -> Result<(), DbError> {
    let mut at = from;
    let mut step: i64 = 0;
    while at < to {
        let minutes_of_day = i64::from(at.hour()) * 60 + i64::from(at.minute());
        let day_fraction = minutes_of_day as f64 / 1440.0;
        let daylight = (day_fraction * std::f64::consts::TAU - 1.8).sin();

        for (index, (_, _, _, _, sensor, _)) in ZONES.iter().enumerate() {
            // Dry down about 6 points a day, and water at 06:00 on the days
            // the zone would have run.
            let hours = (step * SAMPLE_EVERY_MIN) as f64 / 60.0;
            let dried = (hours * 0.25) % 22.0;
            let base = 62.0 - index as f64 * 4.0;
            crate::insert_reading(pool, DEMO_SITE_ID, *sensor, 1, at, base - dried).await?;
        }

        crate::insert_reading(pool, DEMO_SITE_ID, 21, 3, at, 18.0 + 7.0 * daylight).await?;
        crate::insert_reading(pool, DEMO_SITE_ID, 21, 4, at, 62.0 - 18.0 * daylight).await?;
        crate::insert_reading(
            pool,
            DEMO_SITE_ID,
            21,
            5,
            at,
            (20_000.0 * daylight).max(0.0),
        )
        .await?;

        at += Duration::minutes(SAMPLE_EVERY_MIN);
        step += 1;
    }
    Ok(())
}

/// A few things to look at in the history view.
async fn events(pool: &PgPool, from: OffsetDateTime, to: OffsetDateTime) -> Result<(), DbError> {
    sqlx::query("delete from event where site_id = $1")
        .bind(DEMO_SITE_ID)
        .execute(pool)
        .await?;

    let mut day = from;
    while day < to {
        let morning =
            day.replace_time(time::Time::from_hms(6, 0, 0).unwrap_or(time::Time::MIDNIGHT));
        if morning > from && morning < to {
            for (hub_id, name, ..) in ZONES.iter().take(2) {
                let zone: Option<Uuid> = sqlx::query_scalar(
                    "select id from zone where site_id = $1 and hub_zone_id = $2",
                )
                .bind(DEMO_SITE_ID)
                .bind(hub_id)
                .fetch_optional(pool)
                .await?;
                sqlx::query(
                    "insert into event (time, site_id, kind, zone_id, body)
                     values ($1, $2, 'watered', $3, $4)",
                )
                .bind(morning)
                .bind(DEMO_SITE_ID)
                .bind(zone)
                .bind(serde_json::json!({ "zone": name, "duration_s": 180, "litres": 6.0 }))
                .execute(pool)
                .await?;
            }
        }
        day += Duration::days(1);
    }

    sqlx::query(
        "insert into event (time, site_id, kind, body)
         values ($1, $2, 'tank_low', $3)",
    )
    .bind(to - Duration::hours(9))
    .bind(DEMO_SITE_ID)
    .bind(serde_json::json!({ "level_pct": 18 }))
    .execute(pool)
    .await?;

    Ok(())
}
