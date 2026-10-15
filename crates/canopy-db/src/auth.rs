//! Accounts and sessions (CLD-010, CLD-011).
//!
//! Everything a client holds — refresh tokens and the links sent by email —
//! is random bytes stored as a SHA-256. A plain hash and not argon2:
//! these are 256-bit random strings, not passwords, so there is nothing for
//! a dictionary to attack and the cost of a slow hash would be paid on every
//! single refresh. Passwords are argon2id, and that happens in `canopy-api`
//! where the secret itself is.
//!
//! The one piece of real logic here is [`take_refresh`], which is what makes
//! CLD-011's "rotating" worth anything.

use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::DbError;

/// SHA-256 of a token, as it is stored.
#[must_use]
pub fn digest(token: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(token);
    hasher.finalize().into()
}

/// An account, as the auth endpoints need it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub id: Uuid,
    pub email: String,
    pub password_hash: String,
    pub verified_at: Option<OffsetDateTime>,
}

/// Register an account.
///
/// # Errors
/// [`DbError::EmailTaken`] if the address already has one, whatever its case.
pub async fn create_account(
    pool: &PgPool,
    email: &str,
    password_hash: &str,
) -> Result<Uuid, DbError> {
    let email = email.trim().to_lowercase();
    let existing: Option<Uuid> = sqlx::query_scalar("select id from account where email = $1")
        .bind(&email)
        .fetch_optional(pool)
        .await?;
    if existing.is_some() {
        return Err(DbError::EmailTaken);
    }

    sqlx::query_scalar("insert into account (email, password_hash) values ($1, $2) returning id")
        .bind(&email)
        .bind(password_hash)
        .fetch_one(pool)
        .await
        .map_err(|e| {
            // Two registrations for one address, racing. The unique index is
            // what actually decides it; this turns that into the same answer
            // the check above would have given.
            if is_unique_violation(&e) {
                DbError::EmailTaken
            } else {
                DbError::Query(e)
            }
        })
}

fn is_unique_violation(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::Database(db) if db.code().as_deref() == Some("23505"))
}

/// Find an account by address. Addresses are compared in lower case, because
/// nobody remembers how they capitalised their own email.
///
/// # Errors
/// If the query fails.
pub async fn account_by_email(pool: &PgPool, email: &str) -> Result<Option<Account>, DbError> {
    let email = email.trim().to_lowercase();
    Ok(
        sqlx::query_as::<_, (Uuid, String, String, Option<OffsetDateTime>)>(
            "select id, email, password_hash, verified_at from account where email = $1",
        )
        .bind(email)
        .fetch_optional(pool)
        .await?
        .map(into_account),
    )
}

/// # Errors
/// If the query fails.
pub async fn account_by_id(pool: &PgPool, id: Uuid) -> Result<Option<Account>, DbError> {
    Ok(
        sqlx::query_as::<_, (Uuid, String, String, Option<OffsetDateTime>)>(
            "select id, email, password_hash, verified_at from account where id = $1",
        )
        .bind(id)
        .fetch_optional(pool)
        .await?
        .map(into_account),
    )
}

fn into_account(row: (Uuid, String, String, Option<OffsetDateTime>)) -> Account {
    Account {
        id: row.0,
        email: row.1,
        password_hash: row.2,
        verified_at: row.3,
    }
}

/// # Errors
/// If the query fails.
pub async fn mark_verified(pool: &PgPool, id: Uuid) -> Result<(), DbError> {
    sqlx::query("update account set verified_at = coalesce(verified_at, now()) where id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Change a password, and end every session.
///
/// The second half is the point. Somebody resetting their password because
/// they believe somebody else has it has not achieved anything until the
/// other party is logged out.
///
/// # Errors
/// If the query fails.
pub async fn set_password(pool: &PgPool, id: Uuid, password_hash: &str) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    sqlx::query("update account set password_hash = $2 where id = $1")
        .bind(id)
        .bind(password_hash)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "update refresh_token set revoked_at = now()
         where account_id = $1 and revoked_at is null",
    )
    .bind(id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

// --- refresh tokens -------------------------------------------------------

/// What happened when a client presented a refresh token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshOutcome {
    /// Spent. Issue a successor in `family_id`.
    Rotated {
        account_id: Uuid,
        family_id: Uuid,
    },
    /// Presented a second time. Every session in `family_id` has been
    /// revoked; the client must log in again.
    Replayed {
        family_id: Uuid,
    },
    /// The family was revoked — by a logout, a password change, or somebody
    /// else's replay.
    Revoked,
    Expired,
    Unknown,
}

/// # Errors
/// If the write fails.
pub async fn store_refresh(
    pool: &PgPool,
    account_id: Uuid,
    family_id: Uuid,
    token_hash: &[u8; 32],
    expires_at: OffsetDateTime,
) -> Result<Uuid, DbError> {
    Ok(sqlx::query_scalar(
        "insert into refresh_token (account_id, family_id, token_hash, expires_at)
         values ($1, $2, $3, $4) returning id",
    )
    .bind(account_id)
    .bind(family_id)
    .bind(token_hash.as_slice())
    .bind(expires_at)
    .fetch_one(pool)
    .await?)
}

/// Spend a refresh token, or say why it cannot be spent.
///
/// A used token is **kept**, not deleted: without the row, a replay would be
/// indistinguishable from a token that never existed, and the family would
/// never be revoked. That is the whole mechanism.
///
/// The update is conditional and atomic — `set used_at where used_at is
/// null` — so two requests racing for the same token produce exactly one
/// rotation, and the loser is told it is a replay. Doing it as a read
/// followed by a write would let both through, and a stolen token would look
/// like a retry on a flaky network.
///
/// # Errors
/// If a query fails.
pub async fn take_refresh(
    pool: &PgPool,
    token_hash: &[u8; 32],
    now: OffsetDateTime,
) -> Result<RefreshOutcome, DbError> {
    let spent: Option<(Uuid, Uuid)> = sqlx::query_as(
        "update refresh_token set used_at = $2
         where token_hash = $1
           and used_at is null
           and revoked_at is null
           and expires_at > $2
         returning account_id, family_id",
    )
    .bind(token_hash.as_slice())
    .bind(now)
    .fetch_optional(pool)
    .await?;

    if let Some((account_id, family_id)) = spent {
        return Ok(RefreshOutcome::Rotated {
            account_id,
            family_id,
        });
    }

    // It was not spendable. Why not decides whether this is somebody's
    // expired session or somebody else's stolen one.
    let row: Option<(
        Uuid,
        Option<OffsetDateTime>,
        Option<OffsetDateTime>,
        OffsetDateTime,
    )> = sqlx::query_as(
        "select family_id, used_at, revoked_at, expires_at
             from refresh_token where token_hash = $1",
    )
    .bind(token_hash.as_slice())
    .fetch_optional(pool)
    .await?;

    let Some((family_id, used_at, revoked_at, expires_at)) = row else {
        return Ok(RefreshOutcome::Unknown);
    };

    if used_at.is_some() {
        // Two parties hold this token and there is no way to tell which one
        // is the thief, so neither keeps the session.
        revoke_family(pool, family_id).await?;
        return Ok(RefreshOutcome::Replayed { family_id });
    }
    if revoked_at.is_some() {
        return Ok(RefreshOutcome::Revoked);
    }
    if expires_at <= now {
        return Ok(RefreshOutcome::Expired);
    }
    Ok(RefreshOutcome::Unknown)
}

/// End every session descended from one login.
///
/// # Errors
/// If the write fails.
pub async fn revoke_family(pool: &PgPool, family_id: Uuid) -> Result<(), DbError> {
    sqlx::query(
        "update refresh_token set revoked_at = now()
         where family_id = $1 and revoked_at is null",
    )
    .bind(family_id)
    .execute(pool)
    .await?;
    Ok(())
}

// --- the one-time links ---------------------------------------------------

/// Store a verification or reset link, replacing any earlier one of the same
/// purpose.
///
/// Replacing matters: a reset link from an email the person has already
/// forgotten about would otherwise stay live for its full lifetime beside
/// the one they just asked for.
///
/// # Errors
/// If a write fails.
pub async fn store_email_token(
    pool: &PgPool,
    account_id: Uuid,
    purpose: &str,
    token_hash: &[u8; 32],
    expires_at: OffsetDateTime,
) -> Result<(), DbError> {
    let mut tx = pool.begin().await?;
    sqlx::query("delete from email_token where account_id = $1 and purpose = $2")
        .bind(account_id)
        .bind(purpose)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "insert into email_token (account_id, purpose, token_hash, expires_at)
         values ($1, $2, $3, $4)",
    )
    .bind(account_id)
    .bind(purpose)
    .bind(token_hash.as_slice())
    .bind(expires_at)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Spend a link, returning whose it was. `None` for a link that is unknown,
/// expired, already used, or for a different purpose.
///
/// The purpose is part of the lookup rather than checked afterwards, so a
/// verification link can never be spent as a password reset.
///
/// # Errors
/// If the query fails.
pub async fn take_email_token(
    pool: &PgPool,
    purpose: &str,
    token_hash: &[u8; 32],
    now: OffsetDateTime,
) -> Result<Option<Uuid>, DbError> {
    Ok(sqlx::query_scalar(
        "update email_token set used_at = $4
         where token_hash = $1
           and purpose = $2
           and used_at is null
           and expires_at > $3
         returning account_id",
    )
    .bind(token_hash.as_slice())
    .bind(purpose)
    .bind(now)
    .bind(now)
    .fetch_optional(pool)
    .await?)
}

/// Remove tokens nobody can use any more, and say how many went.
///
/// `refresh_token` is the one table that grows with traffic rather than with
/// the garden. P3-T09's workers call this; it is here because the rule for
/// what is rubbish belongs with the schema.
///
/// # Errors
/// If a write fails.
pub async fn sweep_expired(pool: &PgPool, now: OffsetDateTime) -> Result<u64, DbError> {
    let refresh = sqlx::query("delete from refresh_token where expires_at <= $1")
        .bind(now)
        .execute(pool)
        .await?
        .rows_affected();
    let links = sqlx::query("delete from email_token where expires_at <= $1")
        .bind(now)
        .execute(pool)
        .await?
        .rows_affected();
    Ok(refresh + links)
}

// --- claim tokens and enrolment (PRO-051, CLD-002) ------------------------

/// A claim token, once it has been spent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Claim {
    pub id: Uuid,
    pub site_id: Uuid,
}

/// Issue a claim token for a site.
///
/// # Errors
/// If the write fails.
pub async fn create_claim_token(
    pool: &PgPool,
    site_id: Uuid,
    issued_by: Uuid,
    token_hash: &[u8; 32],
    expires_at: OffsetDateTime,
) -> Result<Uuid, DbError> {
    Ok(sqlx::query_scalar(
        "insert into claim_token (site_id, issued_by, token_hash, expires_at)
         values ($1, $2, $3, $4) returning id",
    )
    .bind(site_id)
    .bind(issued_by)
    .bind(token_hash.as_slice())
    .bind(expires_at)
    .fetch_one(pool)
    .await?)
}

/// Spend a claim token (PRO-051: single-use).
///
/// Conditional and atomic for the same reason as [`take_refresh`]: two
/// devices presenting the same token at once must not both be enrolled, and
/// a read followed by a write would let them.
///
/// # Errors
/// If the query fails.
pub async fn take_claim_token(
    pool: &PgPool,
    token_hash: &[u8; 32],
    now: OffsetDateTime,
) -> Result<Option<Claim>, DbError> {
    Ok(sqlx::query_as::<_, (Uuid, Uuid)>(
        "update claim_token set used_at = $2
         where token_hash = $1 and used_at is null and expires_at > $2
         returning id, site_id",
    )
    .bind(token_hash.as_slice())
    .bind(now)
    .fetch_optional(pool)
    .await?
    .map(|(id, site_id)| Claim { id, site_id }))
}

/// Record a device against the claim token that enrolled it.
///
/// # Errors
/// If a write fails, or the fingerprint already belongs to another device.
pub async fn record_enrolment(
    pool: &PgPool,
    claim: Claim,
    kind: &str,
    name: &str,
    fingerprint: &str,
    not_after: OffsetDateTime,
    now: OffsetDateTime,
) -> Result<Uuid, DbError> {
    let mut tx = pool.begin().await?;
    let device: Uuid = sqlx::query_scalar(
        "insert into device (site_id, kind, name, cert_fingerprint, enrolled_at, cert_not_after)
         values ($1, $2, $3, $4, $5, $6) returning id",
    )
    .bind(claim.site_id)
    .bind(kind)
    .bind(name)
    .bind(fingerprint)
    .bind(now)
    .bind(not_after)
    .fetch_one(&mut *tx)
    .await?;

    sqlx::query("update claim_token set used_by_device = $2 where id = $1")
        .bind(claim.id)
        .bind(device)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(device)
}

/// Which device holds this certificate, and at which site.
///
/// EMQX asks this on connection and on every topic it has not cached, so it
/// is deliberately one indexed lookup and nothing else.
///
/// # Errors
/// If the query fails.
pub async fn device_by_fingerprint(
    pool: &PgPool,
    fingerprint: &str,
) -> Result<Option<(Uuid, Uuid)>, DbError> {
    Ok(sqlx::query_as::<_, (Uuid, Uuid)>(
        "select id, site_id from device where cert_fingerprint = $1",
    )
    .bind(fingerprint)
    .fetch_optional(pool)
    .await?)
}

/// Which device is this, by the name on its certificate?
///
/// # Errors
/// If the query fails.
pub async fn device_site(pool: &PgPool, device: Uuid) -> Result<Option<Uuid>, DbError> {
    Ok(
        sqlx::query_scalar::<_, Uuid>("select site_id from device where id = $1")
            .bind(device)
            .fetch_optional(pool)
            .await?,
    )
}

/// What role an account has at a site, if any (spec 07 §7.4).
///
/// An expired membership is no membership: a guest invited until Sunday
/// stops being one on Monday without anybody having to delete the row.
///
/// # Errors
/// If the query fails.
pub async fn role_at_site(
    pool: &PgPool,
    account: Uuid,
    site: Uuid,
    now: OffsetDateTime,
) -> Result<Option<String>, DbError> {
    Ok(sqlx::query_scalar(
        "select role from site_member
         where account_id = $1 and site_id = $2
           and (expires_at is null or expires_at > $3)",
    )
    .bind(account)
    .bind(site)
    .bind(now)
    .fetch_optional(pool)
    .await?)
}

/// Record an enrolment under an identifier Canopy has already put in a
/// certificate.
///
/// The device id is chosen before the certificate is signed, because the
/// certificate's common name *is* the device id — letting the database pick
/// one afterwards would mean the two disagreed.
///
/// # Errors
/// If a write fails, or the fingerprint already belongs to another device.
#[allow(clippy::too_many_arguments)]
pub async fn record_enrolment_with_id(
    pool: &PgPool,
    device: Uuid,
    claim: Claim,
    kind: &str,
    name: &str,
    fingerprint: &str,
    not_after: OffsetDateTime,
    now: OffsetDateTime,
) -> Result<Uuid, DbError> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "insert into device (id, site_id, kind, name, cert_fingerprint, enrolled_at, cert_not_after)
         values ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(device)
    .bind(claim.site_id)
    .bind(kind)
    .bind(name)
    .bind(fingerprint)
    .bind(now)
    .bind(not_after)
    .execute(&mut *tx)
    .await?;

    sqlx::query("update claim_token set used_by_device = $2 where id = $1")
        .bind(claim.id)
        .bind(device)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(device)
}
