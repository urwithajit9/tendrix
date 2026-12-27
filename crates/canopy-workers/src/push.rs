//! Sending notifications to phones (P3-T10, CLD-005).
//!
//! `canopy-ingest` queues one row per phone and this empties the queue:
//! Android through Firebase's HTTP v1 API, iOS through APNs. Either half is
//! off while its key file is absent, and what was queued for it expires.
//!
//! Delivery is at least once. A crash between the push service accepting a
//! notification and its row being deleted sends it again, and for a leak
//! alarm twice is the right way to be wrong.

use std::path::Path;
use std::time::Duration;

use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine as _;
use ring::rand::SystemRandom;
use ring::signature::{
    EcdsaKeyPair, RsaKeyPair, ECDSA_P256_SHA256_FIXED_SIGNING, RSA_PKCS1_SHA256,
};
use serde_json::{json, Map, Value};
use sqlx::PgPool;
use tendrix_canopy_db::push::{self as queue, PushRow};
use tendrix_canopy_db::DbError;
use time::OffsetDateTime;

/// How many to take in one pass.
const BATCH: i64 = 64;
/// How long to leave one alone after a failure that may pass.
const RETRY_AFTER: time::Duration = time::Duration::seconds(30);
const TIMEOUT: Duration = Duration::from_secs(10);
/// Apple refuses a token older than an hour, and one renewed more often
/// than every twenty minutes.
const APNS_TOKEN_LIFE: i64 = 50 * 60;

const SAFETY: &str = "safety_alarm";

#[derive(Debug, thiserror::Error)]
pub enum PushError {
    #[error("cannot read {0}: {1}")]
    Read(String, std::io::Error),
    #[error("{0} is not a usable key")]
    Key(&'static str),
    #[error("{0} is not set, and apns.p8 needs it")]
    Missing(&'static str),
}

/// What became of one attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Sent,
    /// The app is gone from that phone; so is the token.
    Gone,
    /// This notification will never be accepted. The token may be fine: a
    /// wrong setting answers the same way for every phone, and must not
    /// cost the owner every registration.
    Refused(String),
    /// Nothing wrong with it. Try again.
    Later(String),
}

/// Both push services, as far as they are configured.
pub struct Sender {
    http: reqwest::Client,
    fcm: Option<Fcm>,
    apns: Option<Apns>,
}

impl std::fmt::Debug for Sender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Which are on, never the keys.
        f.debug_struct("Sender")
            .field("platforms", &self.platforms())
            .finish_non_exhaustive()
    }
}

impl Sender {
    #[must_use]
    pub fn new(http: reqwest::Client, fcm: Option<Fcm>, apns: Option<Apns>) -> Self {
        Self { http, fcm, apns }
    }

    /// Reads `fcm.json` and `apns.p8` from `CANOPY_PUSH_DIR`.
    ///
    /// # Errors
    /// If a key file is there and cannot be used. An absent one only turns
    /// its half off.
    pub fn from_env(http: reqwest::Client) -> Result<Self, PushError> {
        let var = |name| std::env::var(name).ok().filter(|v| !v.is_empty());
        let (mut fcm, mut apns) = (None, None);
        if let Some(dir) = var("CANOPY_PUSH_DIR") {
            if let Some(text) = read(&Path::new(&dir).join("fcm.json"))? {
                fcm = Some(Fcm::new(&text)?);
            }
            if let Some(pem) = read(&Path::new(&dir).join("apns.p8"))? {
                let need = |name| var(name).ok_or(PushError::Missing(name));
                apns = Some(Apns::new(
                    &pem,
                    need("CANOPY_APNS_KEY_ID")?,
                    need("CANOPY_APNS_TEAM_ID")?,
                    need("CANOPY_APNS_TOPIC")?,
                    var("CANOPY_APNS_URL").unwrap_or_else(|| "https://api.push.apple.com".into()),
                )?);
            }
        }
        let sender = Self::new(http, fcm, apns);
        tracing::info!(platforms = ?sender.platforms(), "push notifications");
        Ok(sender)
    }

    fn platforms(&self) -> Vec<&'static str> {
        let fcm = self.fcm.is_some().then_some("fcm");
        let apns = self.apns.is_some().then_some("apns");
        fcm.into_iter().chain(apns).collect()
    }

    async fn send(&mut self, push: &PushRow, now: OffsetDateTime) -> Outcome {
        let sent = match (push.platform.as_str(), &mut self.fcm, &mut self.apns) {
            ("fcm", Some(fcm), _) => fcm.send(&self.http, push, now).await,
            ("apns", _, Some(apns)) => apns.send(&self.http, push, now).await,
            _ => return Outcome::Later("that platform is not configured".to_owned()),
        };
        // `without_url`: for APNs the address contains the phone's token.
        sent.unwrap_or_else(|e| Outcome::Later(e.without_url().to_string()))
    }
}

fn read(path: &Path) -> Result<Option<String>, PushError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(PushError::Read(path.display().to_string(), e)),
    }
}

/// One pass over the queue. Returns how many notifications went out.
///
/// # Errors
/// If the database cannot be read or written.
pub async fn send_due(
    pool: &PgPool,
    sender: &mut Sender,
    now: OffsetDateTime,
) -> Result<u64, DbError> {
    let dropped = queue::drop_expired(pool, now).await?;
    if dropped > 0 {
        tracing::warn!(dropped, "notifications expired before they could be sent");
    }

    let mut platforms = sender.platforms();
    let mut sent = 0;
    for push in queue::due(pool, &platforms, now, BATCH).await? {
        if !platforms.contains(&push.platform.as_str()) {
            continue;
        }
        match sender.send(&push, now).await {
            Outcome::Sent => {
                queue::done(pool, push.id).await?;
                sent += 1;
            }
            Outcome::Gone => queue::forget(pool, &push.platform, &push.token).await?,
            Outcome::Refused(why) => {
                tracing::error!(id = %push.id, platform = push.platform, why, "a push was refused");
                queue::done(pool, push.id).await?;
            }
            Outcome::Later(why) => {
                tracing::warn!(id = %push.id, platform = push.platform, why, "a push will be retried");
                queue::postpone(pool, push.id, now + RETRY_AFTER).await?;
                // The rest of this platform waits for the next pass, or a
                // service that is down costs ten seconds for each phone.
                platforms.retain(|p| *p != push.platform);
            }
        }
    }
    Ok(sent)
}

/// What the phone shows, as a title and a sentence.
///
/// shortcut: English only; send a key for the app to translate when it has
/// a second language.
#[must_use]
pub fn text(push: &PushRow) -> (String, String) {
    let zone = push.zone_name.as_deref().unwrap_or("A zone");
    let body = match push.kind.as_str() {
        SAFETY => "Safety alarm. Open Tendrix to see what happened.".to_owned(),
        "lockout_cleared" => "The safety lockout was cleared.".to_owned(),
        "summary" => "There is news from quiet hours.".to_owned(),
        "zone_dry" => format!("{zone} is dry."),
        "watering_suggested" => format!("{zone} is dry. Approve watering?"),
        "no_reading" => format!("{zone} has no moisture reading."),
        "sensor_stale" => format!("The sensor in {zone} stopped reporting."),
        "waterlogged" => format!("{zone} is too wet."),
        "daily_limit_reached" => format!("{zone} reached its daily watering limit."),
        "watering_blocked" => format!("{zone} could not be watered."),
        "fallback_watering" => {
            format!("The sensor in {zone} is silent. Watering on a limited schedule.")
        }
        _ => "Something needs a look.".to_owned(),
    };
    (push.site_name.clone(), body)
}

/// What the app needs to open the right screen. FCM takes only strings.
fn data(push: &PushRow) -> Map<String, Value> {
    let mut data = Map::new();
    data.insert("site_id".into(), json!(push.site_id.to_string()));
    data.insert("kind".into(), json!(push.kind));
    data.insert("at".into(), json!(push.at.unix_timestamp().to_string()));
    if let Some(zone) = push.zone {
        data.insert("zone".into(), json!(zone.to_string()));
    }
    data
}

/// A signed JSON Web Token.
fn jwt(
    header: &Value,
    claims: &Value,
    sign: impl FnOnce(&[u8]) -> Result<Vec<u8>, ring::error::Unspecified>,
) -> Result<String, ring::error::Unspecified> {
    let part = |v: &Value| URL_SAFE_NO_PAD.encode(v.to_string());
    let signed = format!("{}.{}", part(header), part(claims));
    let signature = sign(signed.as_bytes())?;
    Ok(format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature)))
}

fn pem_body(pem: &str) -> Option<Vec<u8>> {
    let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
    STANDARD.decode(body.trim()).ok()
}

// ---------------------------------------------------------------------------
// Firebase Cloud Messaging
// ---------------------------------------------------------------------------

pub struct Fcm {
    key: RsaKeyPair,
    client_email: String,
    token_uri: String,
    send_url: String,
    /// Google's access token, and when to ask for another.
    access: Option<(String, i64)>,
}

impl std::fmt::Debug for Fcm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fcm").finish_non_exhaustive()
    }
}

impl Fcm {
    /// From the service-account file Firebase hands out.
    ///
    /// # Errors
    /// If it is not one.
    pub fn new(service_account: &str) -> Result<Self, PushError> {
        let bad = || PushError::Key("fcm.json");
        let json: Value = serde_json::from_str(service_account).map_err(|_| bad())?;
        let field = |name: &str| json.get(name).and_then(Value::as_str).ok_or_else(bad);
        let der = pem_body(field("private_key")?).ok_or_else(bad)?;
        Ok(Self {
            key: RsaKeyPair::from_pkcs8(&der).map_err(|_| bad())?,
            client_email: field("client_email")?.to_owned(),
            token_uri: field("token_uri")?.to_owned(),
            send_url: format!(
                "https://fcm.googleapis.com/v1/projects/{}/messages:send",
                field("project_id")?
            ),
            access: None,
        })
    }

    /// Sends to `url` instead of Google, for a test.
    #[must_use]
    pub fn at(mut self, url: String) -> Self {
        self.send_url = url;
        self
    }

    async fn send(
        &mut self,
        http: &reqwest::Client,
        push: &PushRow,
        now: OffsetDateTime,
    ) -> Result<Outcome, reqwest::Error> {
        let access = match &self.access {
            Some((token, until)) if now.unix_timestamp() < *until => token.clone(),
            _ => match self.log_in(http, now.unix_timestamp()).await? {
                Ok(token) => token,
                Err(why) => return Ok(Outcome::Later(why)),
            },
        };
        let answer = http
            .post(&self.send_url)
            .timeout(TIMEOUT)
            .bearer_auth(access)
            .header("content-type", "application/json")
            .body(fcm_message(push, now).to_string())
            .send()
            .await?;
        let status = answer.status().as_u16();
        if status == 401 {
            self.access = None;
        }
        Ok(fcm_outcome(status, &answer.text().await?))
    }

    /// Trades a signed assertion for an access token.
    async fn log_in(
        &mut self,
        http: &reqwest::Client,
        now: i64,
    ) -> Result<Result<String, String>, reqwest::Error> {
        let claims = json!({
            "iss": self.client_email,
            "scope": "https://www.googleapis.com/auth/firebase.messaging",
            "aud": self.token_uri,
            "iat": now,
            "exp": now + 3600,
        });
        let assertion = jwt(&json!({ "alg": "RS256", "typ": "JWT" }), &claims, |m| {
            let mut out = vec![0; self.key.public().modulus_len()];
            self.key
                .sign(&RSA_PKCS1_SHA256, &SystemRandom::new(), m, &mut out)?;
            Ok(out)
        });
        let Ok(assertion) = assertion else {
            return Ok(Err("cannot sign with fcm.json's key".to_owned()));
        };
        let answer = http
            .post(&self.token_uri)
            .timeout(TIMEOUT)
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
                ("assertion", assertion.as_str()),
            ])
            .send()
            .await?;
        let status = answer.status();
        let body: Value = serde_json::from_str(&answer.text().await?).unwrap_or_default();
        let Some(token) = body.get("access_token").and_then(Value::as_str) else {
            // Google's own word for it. Not the whole answer, which could
            // carry a credential.
            let why = body.get("error").and_then(Value::as_str).unwrap_or("");
            return Ok(Err(format!("Google refused the login: {status} {why}")));
        };
        let life = body.get("expires_in").and_then(Value::as_i64).unwrap_or(0);
        self.access = Some((token.to_owned(), now + life - 300));
        Ok(Ok(token.to_owned()))
    }
}

#[must_use]
pub fn fcm_message(push: &PushRow, now: OffsetDateTime) -> Value {
    let (title, body) = text(push);
    let safety = push.kind == SAFETY;
    let ttl = (push.expires_at - now).whole_seconds().max(0);
    json!({ "message": {
        "token": push.token,
        "notification": { "title": title, "body": body },
        "data": data(push),
        "android": {
            "priority": if safety { "HIGH" } else { "NORMAL" },
            "ttl": format!("{ttl}s"),
            // The channels the app creates (APP-022).
            "notification": { "channel_id": if safety { "safety" } else { "updates" } },
        },
    }})
}

#[must_use]
pub fn fcm_outcome(status: u16, body: &str) -> Outcome {
    match status {
        200..=299 => Outcome::Sent,
        // By name: a mistyped project id is a 404 too.
        404 if body.contains("UNREGISTERED") => Outcome::Gone,
        400 | 404 => Outcome::Refused(format!("FCM answered {status}: {}", reason(body))),
        _ => Outcome::Later(format!("FCM answered {status}: {}", reason(body))),
    }
}

/// The service's short word for a failure, out of either one's JSON.
fn reason(body: &str) -> String {
    let json: Value = serde_json::from_str(body).unwrap_or_default();
    json.pointer("/error/status")
        .or_else(|| json.get("reason"))
        .and_then(Value::as_str)
        .unwrap_or("no reason given")
        .to_owned()
}

// ---------------------------------------------------------------------------
// Apple Push Notification service
// ---------------------------------------------------------------------------

pub struct Apns {
    key: EcdsaKeyPair,
    key_id: String,
    team_id: String,
    /// The app's bundle id.
    topic: String,
    url: String,
    token: Option<(String, i64)>,
}

impl std::fmt::Debug for Apns {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Apns").finish_non_exhaustive()
    }
}

impl Apns {
    /// # Errors
    /// If `pem` is not a P-256 key in PKCS#8, which is what Apple hands out.
    pub fn new(
        pem: &str,
        key_id: String,
        team_id: String,
        topic: String,
        url: String,
    ) -> Result<Self, PushError> {
        let bad = || PushError::Key("apns.p8");
        let der = pem_body(pem).ok_or_else(bad)?;
        Ok(Self {
            key: EcdsaKeyPair::from_pkcs8(
                &ECDSA_P256_SHA256_FIXED_SIGNING,
                &der,
                &SystemRandom::new(),
            )
            .map_err(|_| bad())?,
            key_id,
            team_id,
            topic,
            url,
            token: None,
        })
    }

    async fn send(
        &mut self,
        http: &reqwest::Client,
        push: &PushRow,
        now: OffsetDateTime,
    ) -> Result<Outcome, reqwest::Error> {
        let at = now.unix_timestamp();
        let bearer = match &self.token {
            Some((token, until)) if at < *until => token.clone(),
            _ => {
                let made = jwt(
                    &json!({ "alg": "ES256", "kid": self.key_id }),
                    &json!({ "iss": self.team_id, "iat": at }),
                    |m| Ok(self.key.sign(&SystemRandom::new(), m)?.as_ref().to_vec()),
                );
                let Ok(token) = made else {
                    return Ok(Outcome::Later("cannot sign with apns.p8".to_owned()));
                };
                self.token = Some((token.clone(), at + APNS_TOKEN_LIFE));
                token
            }
        };
        let answer = http
            .post(format!("{}/3/device/{}", self.url, push.token))
            .timeout(TIMEOUT)
            .bearer_auth(bearer)
            .header("apns-topic", &self.topic)
            .header("apns-push-type", "alert")
            .header(
                "apns-priority",
                if push.kind == SAFETY { "10" } else { "5" },
            )
            .header("apns-expiration", push.expires_at.unix_timestamp())
            .body(apns_message(push).to_string())
            .send()
            .await?;
        let status = answer.status().as_u16();
        Ok(apns_outcome(status, &answer.text().await?))
    }
}

#[must_use]
pub fn apns_message(push: &PushRow) -> Value {
    let (title, body) = text(push);
    let mut message = data(push);
    let aps = json!({
        "alert": { "title": title, "body": body },
        "sound": "default",
        // `critical` would also ignore the mute switch, and needs an
        // entitlement Apple grants on request.
        "interruption-level": if push.kind == SAFETY { "time-sensitive" } else { "active" },
    });
    message.insert("aps".into(), aps);
    Value::Object(message)
}

#[must_use]
pub fn apns_outcome(status: u16, body: &str) -> Outcome {
    match status {
        200 => Outcome::Sent,
        410 => Outcome::Gone,
        // `BadDeviceToken` is among these, and is also what a sandbox build
        // gets from the production server: not proof the phone is gone.
        400 | 404 | 405 | 413 => {
            Outcome::Refused(format!("APNs answered {status}: {}", reason(body)))
        }
        _ => Outcome::Later(format!("APNs answered {status}: {}", reason(body))),
    }
}
