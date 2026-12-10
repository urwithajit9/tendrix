//! Rotating a site's command key without visiting its hub
//! (CLD-003, P6-T09).
//!
//! The hub pinned a key at enrolment and obeys nothing else, so a new key
//! has to reach it signed by the old one. That is an ordinary command —
//! `rotate_command_key`, addressed to Pollen — put in the `command` table,
//! signed and sent by the downlink like any other, and closed out by the
//! hub's `CommandOutcome`. This module starts one and decides, each pass,
//! whether it has finished:
//!
//! | the hub said | Canopy |
//! |---|---|
//! | ok | switches to the new key |
//! | `signature` | switches too: the hub refused the *old* key, so it already moved and its earlier "ok" was lost |
//! | `expired`, or nothing for [`RESEND_AFTER`] | sends it again with a fresh deadline |
//! | anything else | abandons the rotation and keeps the current key |
//!
//! Until it switches, Canopy signs with the key the hub still trusts. The
//! operator starts a rotation with `canopy-api rotate-command-key <site>`;
//! `docs/operations/command-key-rotation.md` is the procedure.

use serde_json::{json, Value};
use sqlx::PgPool;
use tendrix_canopy_common::sitekeys::SiteKeys;
use tendrix_canopy_db::api;
use tendrix_command::Signer;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::downlink::DownlinkError;

/// The `kind` the downlink encodes as a `RotateCommandKey` for Pollen.
pub const KIND: &str = "rotate_command_key";

/// How long a sent rotation may go unanswered before it is sent again. A
/// hub that is offline answers nothing, and a rotation issued once would
/// otherwise wait for ever; one sent every second would fill the table.
pub const RESEND_AFTER: Duration = Duration::minutes(10);

/// What the rotation command carries: the public half of the next key.
#[must_use]
pub fn body(next: &Signer) -> Value {
    json!({ "kind": KIND, "detail": { "public_key": next.public_key_hex() } })
}

/// One pass over every site with a rotation in progress.
///
/// # Errors
/// If the database cannot be read or written. A site whose key files
/// cannot be handled is logged and skipped, so one broken site does not
/// stall every other rotation.
pub async fn advance(
    pool: &PgPool,
    keys: &SiteKeys,
    now: OffsetDateTime,
) -> Result<(), DownlinkError> {
    for site in keys.rotating() {
        if let Err(e) = advance_one(pool, keys, site, now).await {
            match e {
                Step::Db(e) => return Err(e),
                Step::Keys(e) => {
                    tracing::error!(%site, error = %e, "cannot move this site's command key");
                }
            }
        }
    }
    Ok(())
}

enum Step {
    Db(DownlinkError),
    Keys(tendrix_canopy_common::sitekeys::KeyError),
}

impl From<tendrix_canopy_db::DbError> for Step {
    fn from(e: tendrix_canopy_db::DbError) -> Self {
        Self::Db(e.into())
    }
}

impl From<tendrix_canopy_common::sitekeys::KeyError> for Step {
    fn from(e: tendrix_canopy_common::sitekeys::KeyError) -> Self {
        Self::Keys(e)
    }
}

async fn advance_one(
    pool: &PgPool,
    keys: &SiteKeys,
    site: Uuid,
    now: OffsetDateTime,
) -> Result<(), Step> {
    if let Some(id) = keys.rotation_command(site) {
        match api::command_state(pool, id).await? {
            // The site, and its commands with it, were deleted.
            None => {
                tracing::warn!(%site, "the rotation's command is gone; abandoning it");
                keys.abandon(site)?;
                return Ok(());
            }
            Some(state) => match state.result {
                Some(result) => {
                    let ok = result.get("ok").and_then(Value::as_bool) == Some(true);
                    let reason = result.get("reason").and_then(Value::as_str);
                    if ok || reason == Some("signature") {
                        keys.promote(site)?;
                        tracing::info!(%site, "the site's hubs moved to the new command key");
                        return Ok(());
                    }
                    if reason == Some("expired") {
                        keys.clear_rotation_command(site)?;
                    } else {
                        tracing::error!(%site, reason = reason.unwrap_or("rejected"),
                            "the hub refused the command-key rotation; keeping the current key");
                        keys.abandon(site)?;
                        return Ok(());
                    }
                }
                None => match state.sent_at {
                    Some(sent) if now - sent > RESEND_AFTER => keys.clear_rotation_command(site)?,
                    // Not sent yet, or sent recently: wait for the answer.
                    _ => return Ok(()),
                },
            },
        }
    }

    let Some(next) = keys.next(site)? else {
        return Ok(());
    };
    let id = api::create_system_command(pool, site, &body(&next)).await?;
    keys.set_rotation_command(site, id)?;
    tracing::info!(%site, command = %id, "sent the site's hubs a new command key");
    Ok(())
}
