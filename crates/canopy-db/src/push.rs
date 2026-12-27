//! Phones to notify, and the notifications waiting to reach them
//! (P3-T10, CLD-005).

use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::DbError;

/// Phones one account may register. Every notification is sent to each, so
/// an unbounded list is a way to make Canopy send without limit.
const MAX_PER_ACCOUNT: i64 = 20;

/// One notification for one phone.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PushRow {
    pub id: Uuid,
    pub site_id: Uuid,
    pub site_name: String,
    pub platform: String,
    pub token: String,
    pub kind: String,
    pub zone: Option<i32>,
    pub zone_name: Option<String>,
    pub at: OffsetDateTime,
    pub expires_at: OffsetDateTime,
}

/// Send `account`'s notifications to this phone, and nobody else's.
///
/// # Errors
/// If the write fails.
pub async fn register(
    pool: &PgPool,
    account: Uuid,
    platform: &str,
    token: &str,
    now: OffsetDateTime,
) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    // Deleted rather than updated: what is queued for the last account must
    // not arrive under the new one, and the cascade removes it.
    sqlx::query("delete from push_token where platform = $1 and token = $2 and account_id <> $3")
        .bind(platform)
        .bind(token)
        .bind(account)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "insert into push_token (account_id, platform, token, updated_at) values ($1, $2, $3, $4)
         on conflict (platform, token) do update
            set account_id = excluded.account_id, updated_at = excluded.updated_at",
    )
    .bind(account)
    .bind(platform)
    .bind(token)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "delete from push_token where account_id = $1 and (platform, token) not in (
             select platform, token from push_token where account_id = $1
             order by updated_at desc limit $2)",
    )
    .bind(account)
    .bind(MAX_PER_ACCOUNT)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Stop notifying this phone, if it is this account's.
///
/// # Errors
/// If the write fails.
pub async fn unregister(
    pool: &PgPool,
    account: Uuid,
    platform: &str,
    token: &str,
) -> Result<(), DbError> {
    sqlx::query("delete from push_token where account_id = $1 and platform = $2 and token = $3")
        .bind(account)
        .bind(platform)
        .bind(token)
        .execute(pool)
        .await?;
    Ok(())
}

/// Queue a notification for every phone of everybody at the site.
///
/// Guests included: they can read the same events (spec 07 §7.4), and the
/// neighbour looking after the plants is who has to act. Returns how many
/// phones it is queued for.
///
/// # Errors
/// If the write fails.
pub async fn enqueue(
    pool: &PgPool,
    site: Uuid,
    kind: &str,
    zone: Option<i32>,
    at: OffsetDateTime,
    now: OffsetDateTime,
    expires_at: OffsetDateTime,
) -> Result<u64, DbError> {
    Ok(sqlx::query(
        "insert into push (site_id, platform, token, kind, zone, at, next_at, expires_at)
         select $1, t.platform, t.token, $2, $3, $4, $5, $6
         from site_member m join push_token t using (account_id)
         where m.site_id = $1 and (m.expires_at is null or m.expires_at > $5)",
    )
    .bind(site)
    .bind(kind)
    .bind(zone)
    .bind(at)
    .bind(now)
    .bind(expires_at)
    .execute(pool)
    .await?
    .rows_affected())
}

/// What is ready to send on `platforms`, safety alarms first.
///
/// Membership is asked again here, so somebody removed from a site while a
/// notification waited does not receive it.
///
/// shortcut: no row locks, so one `canopy-workers` only; add
/// `for update skip locked` and a claim when a second one runs.
///
/// # Errors
/// If the query fails.
pub async fn due(
    pool: &PgPool,
    platforms: &[&str],
    now: OffsetDateTime,
    limit: i64,
) -> Result<Vec<PushRow>, DbError> {
    Ok(sqlx::query_as(
        "select p.id, p.site_id, s.name as site_name, p.platform, p.token, p.kind,
                p.zone, z.name as zone_name, p.at, p.expires_at
         from push p
         join site s on s.id = p.site_id
         join push_token t on t.platform = p.platform and t.token = p.token
         join site_member m on m.site_id = p.site_id and m.account_id = t.account_id
         left join zone z on z.site_id = p.site_id and z.hub_zone_id = p.zone
         where p.platform = any($1) and p.next_at <= $2 and p.expires_at > $2
           and (m.expires_at is null or m.expires_at > $2)
         order by p.kind = 'safety_alarm' desc, p.next_at
         limit $3",
    )
    .bind(platforms)
    .bind(now)
    .bind(limit)
    .fetch_all(pool)
    .await?)
}

/// Take one off the queue: it was sent, or never can be.
///
/// # Errors
/// If the write fails.
pub async fn done(pool: &PgPool, id: Uuid) -> Result<(), DbError> {
    sqlx::query("delete from push where id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Try this one again at `next_at`.
///
/// # Errors
/// If the write fails.
pub async fn postpone(pool: &PgPool, id: Uuid, next_at: OffsetDateTime) -> Result<(), DbError> {
    sqlx::query("update push set next_at = $2 where id = $1")
        .bind(id)
        .bind(next_at)
        .execute(pool)
        .await?;
    Ok(())
}

/// The app is no longer on that phone. Takes whatever was queued for it too.
///
/// # Errors
/// If the write fails.
pub async fn forget(pool: &PgPool, platform: &str, token: &str) -> Result<(), DbError> {
    sqlx::query("delete from push_token where platform = $1 and token = $2")
        .bind(platform)
        .bind(token)
        .execute(pool)
        .await?;
    Ok(())
}

/// Drop what waited too long. Returns how many.
///
/// # Errors
/// If the write fails.
pub async fn drop_expired(pool: &PgPool, now: OffsetDateTime) -> Result<u64, DbError> {
    Ok(sqlx::query("delete from push where expires_at <= $1")
        .bind(now)
        .execute(pool)
        .await?
        .rows_affected())
}
