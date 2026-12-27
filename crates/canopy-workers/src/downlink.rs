//! Signing commands and putting them on the wire
//! (P3-T07, CLD-003, CLD-031, SEC-005, spec 06 §6.7).
//!
//! `canopy-api` records what somebody asked for and answers 202. This is
//! what turns that row into something a hub will act on: encode it as a
//! `CambiumCommand`, wrap it in a `SignedCommand` with a sixty-second
//! deadline, sign it with the key every hub pinned at enrolment, and
//! publish it to `canopy/<site>/down/cmd`.
//!
//! **Published through EMQX's HTTP API, not as an MQTT client.** The same
//! reasoning as ingest (CLD-009): the device listener is mTLS-only, an
//! MQTT client here would need its own TLS stack, and `rumqttc`'s pins a
//! `rustls` carrying five open advisories. The broker is on the Compose
//! network and already has an HTTP interface.
//!
//! A command that cannot be encoded is *failed*, not retried. Retrying a
//! command whose shape this build does not understand is a loop, and the
//! person who asked is better served by "no" than by silence.

use std::time::Duration;

use serde::Deserialize as _;
use serde_json::Value;
use sqlx::PgPool;
use tendrix_canopy_common::admin::http_post_json;
use tendrix_canopy_common::sitekeys::SiteKeys;
use tendrix_canopy_db::api::{self, PendingCommand};
use tendrix_command::Signer;
use tendrix_genome::v1 as pb;
use time::OffsetDateTime;
use uuid::Uuid;

use prost::Message as _;

/// How many to take in one pass. Small: a site has one hub, and a burst of
/// commands for one garden is a person tapping impatiently, not a queue.
const BATCH: i64 = 64;

/// How long a setting may stay unconfirmed before it is sent again
/// (DEC-031). Longer than the two minutes a hub remembers a command id for,
/// or it would refuse the second copy as a replay.
pub const RESEND_AFTER: time::Duration = time::Duration::minutes(5);

#[derive(Debug, thiserror::Error)]
pub enum DownlinkError {
    #[error(transparent)]
    Db(#[from] tendrix_canopy_db::DbError),
    #[error("the broker would not accept the message: {0}")]
    Publish(String),
}

/// Where the commands go: EMQX's management API, on the Compose network.
pub struct Broker {
    /// `host:port`.
    host: String,
    authorization: String,
}

impl std::fmt::Debug for Broker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The host, never the credential.
        f.debug_struct("Broker").field("host", &self.host).finish()
    }
}

impl Broker {
    #[must_use]
    pub fn new(host: String, key: &str, secret: &str) -> Self {
        use base64::Engine as _;
        let basic = base64::engine::general_purpose::STANDARD.encode(format!("{key}:{secret}"));
        Self {
            host,
            authorization: format!("Basic {basic}"),
        }
    }

    /// # Errors
    /// If the broker refuses or cannot be reached.
    pub async fn publish(&self, topic: &str, payload: &[u8]) -> Result<(), DownlinkError> {
        self.publish_with(topic, payload, false).await
    }

    /// Publishes, retained or not.
    ///
    /// # Errors
    /// If the broker refuses or cannot be reached.
    pub async fn publish_with(
        &self,
        topic: &str,
        payload: &[u8],
        retain: bool,
    ) -> Result<(), DownlinkError> {
        use base64::Engine as _;
        let body = serde_json::json!({
            "topic": topic,
            "payload": base64::engine::general_purpose::STANDARD.encode(payload),
            "payload_encoding": "base64",
            "qos": 1,
            // A command is never retained: one delivered to a hub that
            // reconnects next week is long past its deadline — refused,
            // but also the first thing that hub saw on every restart
            // for ever. The weather outlook is the opposite and says so
            // at the call site.
            "retain": retain,
        });
        let body = serde_json::to_vec(&body).unwrap_or_default();

        let (status, answer) = http_post_json(
            &self.host,
            "/api/v5/publish",
            Some(&self.authorization),
            &body,
            Duration::from_secs(10),
        )
        .await
        .map_err(|e| DownlinkError::Publish(e.to_string()))?;

        if (200..300).contains(&status) {
            Ok(())
        } else {
            Err(DownlinkError::Publish(format!("HTTP {status}: {answer}")))
        }
    }
}

/// One pass: sign and send everything waiting.
///
/// Returns how many went out.
///
/// # Errors
/// If the database cannot be read. A single command that fails to publish
/// is left for the next pass rather than failing the batch — the hub may
/// simply be between connections.
pub async fn send_pending(
    pool: &PgPool,
    broker: &Broker,
    keys: &SiteKeys,
    now: OffsetDateTime,
) -> Result<u64, DownlinkError> {
    let mut waiting = api::pending_commands(pool, BATCH).await?;
    waiting.extend(api::unconfirmed_settings(pool, now - RESEND_AFTER, BATCH).await?);
    let mut sent = 0;

    for command in waiting {
        // The site's own key, or the shared one for a site whose hubs
        // enrolled before P6-T09 (CLD-003). Never another site's.
        let signer = match keys.current(command.site_id) {
            Ok(s) => s,
            Err(e) => {
                // Left unsent: a command signed with any other key is one
                // the hub refuses anyway, and this is an operator's problem.
                tracing::error!(id = %command.id, site = %command.site_id, error = %e,
                    "no usable command key for this site");
                continue;
            }
        };
        match sign_one(&command, &signer, now) {
            Some((topic, bytes)) => match broker.publish(&topic, &bytes).await {
                Ok(()) => {
                    api::mark_sent(pool, command.id, now).await?;
                    sent += 1;
                }
                Err(e) => {
                    // Left unsent on purpose: the deadline is sixty
                    // seconds, so a command that could not be delivered
                    // now is re-signed with a fresh one next pass rather
                    // than arriving already expired.
                    tracing::warn!(id = %command.id, error = %e, "a command could not be published");
                }
            },
            None => {
                api::record_outcome(
                    pool,
                    command.site_id,
                    command.id,
                    false,
                    Some("this build does not know how to send that command"),
                    now,
                )
                .await?;
                tracing::error!(id = %command.id, body = %command.body, "a command could not be encoded");
            }
        }
    }
    Ok(sent)
}

/// Turn a stored command into a signed message and the topic it goes to.
/// `None` for a command this build does not know how to encode.
#[must_use]
pub fn sign_one(
    command: &PendingCommand,
    signer: &Signer,
    now: OffsetDateTime,
) -> Option<(String, Vec<u8>)> {
    let at = now.unix_timestamp().unsigned_abs();
    let (target, encoded) = encode(&command.body, at)?;

    let id = command.id.to_string();
    let not_after = Signer::deadline(at);
    let sig = signer.sign(target as i32, &id, &encoded, not_after);

    let signed = pb::SignedCommand {
        command_id: id,
        command: encoded,
        not_after,
        sig: sig.to_vec(),
        target: target as i32,
    };
    Some((
        format!("canopy/{}/down/cmd", command.site_id),
        signed.encode_to_vec(),
    ))
}

/// `{"kind": …, "detail": …}` as `canopy-api` stored it, as a Genome
/// message. `None` for a kind this build does not know.
fn encode(body: &Value, at: u64) -> Option<(pb::signed_command::Target, Vec<u8>)> {
    use pb::cambium_command::Kind;

    let kind = body.get("kind")?.as_str()?;
    let detail = body.get("detail").unwrap_or(&Value::Null);
    let zone = || -> Option<pb::ZoneId> {
        Some(pb::ZoneId {
            value: u32::try_from(detail.get("zone")?.as_u64()?).ok()?,
        })
    };

    let kind = match kind {
        // The two that `canopy-api` stores as the resource itself.
        "set_zone_config" => {
            let zone = tendrix_wire::Zone::deserialize(detail).ok()?;
            Kind::SetZoneConfig(tendrix_seed::zone::ZoneConfig::from(&zone).into())
        }
        "set_profile" => {
            let profile = tendrix_wire::Profile::deserialize(detail).ok()?;
            Kind::SetProfile(tendrix_seed::PlantProfile::from(&profile).into())
        }
        "water" => Kind::WaterNow(pb::cambium_command::WaterNow {
            zone: zone(),
            duration_s: detail.get("duration_s")?.as_u64()?,
        }),
        "approve" => Kind::Approve(pb::cambium_command::Approve { zone: zone() }),
        "set_mode" => Kind::SetMode(pb::cambium_command::SetMode {
            zone: zone(),
            mode: match detail.get("mode")?.as_str()? {
                "watch" => pb::Mode::Watch,
                "ask" => pb::Mode::Ask,
                "auto" => pb::Mode::Auto,
                _ => return None,
            } as i32,
        }),
        "hold" => Kind::HoldSite(pb::cambium_command::HoldSite {
            until: detail.get("until").and_then(Value::as_u64),
        }),
        "resume" => Kind::Resume(pb::cambium_command::Resume {}),
        "set_away" => Kind::SetAwayMode(pb::cambium_command::SetAwayMode {
            away: detail.get("away")?.as_bool()?,
        }),
        // Pollen's own (P6-T09): re-pin the command key. Not a
        // CambiumCommand, and never opens anything.
        crate::rotation::KIND => {
            let public_key = hex_bytes(detail.get("public_key")?.as_str()?)?;
            let command = pb::RotateCommandKey { public_key };
            return Some((pb::signed_command::Target::Pollen, command.encode_to_vec()));
        }
        // Clearing a lockout is Heartwood's, not Cambium's (HUB-053 names
        // both destinations). It is the one command that does not become a
        // CambiumCommand.
        "safety_reset" => {
            let command = pb::Command {
                at,
                command_id: String::new(),
                kind: Some(pb::command::Kind::ResetLockout(pb::ResetLockout {})),
            };
            return Some((
                pb::signed_command::Target::Heartwood,
                command.encode_to_vec(),
            ));
        }
        _ => return None,
    };

    let command = pb::CambiumCommand {
        at,
        command_id: String::new(),
        kind: Some(kind),
    };
    Some((pb::signed_command::Target::Cambium, command.encode_to_vec()))
}

/// Thirty-two bytes from sixty-four hexadecimal characters.
fn hex_bytes(hex: &str) -> Option<Vec<u8>> {
    if hex.len() != 64 {
        return None;
    }
    (0..64)
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Parse a command id out of what a hub echoed back.
#[must_use]
pub fn command_id(raw: &str) -> Option<Uuid> {
    raw.parse().ok()
}
