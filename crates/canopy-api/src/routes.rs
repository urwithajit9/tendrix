//! `/v1/auth/*` (spec 07 §7.4, CLD-010…013).
//!
//! Two rules run through all of it.
//!
//! **Nothing here tells a stranger who has an account.** Registration with
//! an address that already exists, a login for an address that does not, and
//! a password reset for either all answer exactly as they would in the other
//! case. The cost is that somebody who genuinely forgot they had registered
//! gets a slightly unhelpful email instead of an error; the alternative is
//! an endpoint that enumerates a customer list.
//!
//! **Every failure costs an attempt.** The rate limiter (CLD-013) is checked
//! before the work, and a wrong password consumes a slot against both the
//! address and the account.

use std::sync::Arc;

use axum::extract::{ConnectInfo, FromRequestParts, Query, State};
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use tendrix_canopy_db::auth::{self, RefreshOutcome};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::ca::Ca;
use crate::commands;
use crate::config::ApiConfig;
use crate::enrol;
use crate::history;
use crate::mail::{self, Mailer};
use crate::password;
use crate::problem::Problem;
use crate::push;
use crate::ratelimit::RateLimiter;
use crate::reset_page;
use crate::sites;

/// How long a verification link lasts. Long enough to survive a night.
const VERIFY_LIFETIME: Duration = Duration::hours(24);
/// How long a reset link lasts. Short, because it is the one that can take
/// an account over.
const RESET_LIFETIME: Duration = Duration::hours(1);
/// CLD-011: thirty days.
const REFRESH_LIFETIME: Duration = Duration::days(30);
/// Bytes of randomness in a refresh token and in a link.
const TOKEN_BYTES: usize = 32;

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub config: Arc<ApiConfig>,
    pub mailer: Arc<dyn Mailer>,
    pub limiter: Arc<RateLimiter>,
    /// The device CA (CLD-002).
    pub ca: Arc<Ca>,
    /// CLD-003's command-signing public key, in hex — what a hub pins at
    /// enrolment. The private half lives in `config`.
    pub command_public_key: String,
    /// The clock, as a function, so a test can hold time still.
    pub now: Arc<dyn Fn() -> OffsetDateTime + Send + Sync>,
}

impl std::fmt::Debug for AppState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppState").finish_non_exhaustive()
    }
}

impl AppState {
    #[must_use]
    pub fn new(
        pool: PgPool,
        config: ApiConfig,
        mailer: Arc<dyn Mailer>,
        ca: Arc<Ca>,
        command_public_key: String,
    ) -> Self {
        Self {
            pool,
            config: Arc::new(config),
            mailer,
            limiter: Arc::new(RateLimiter::default()),
            ca,
            command_public_key,
            now: Arc::new(OffsetDateTime::now_utc),
        }
    }

    #[must_use]
    pub fn now(&self) -> OffsetDateTime {
        (self.now)()
    }
}

/// The API, as Caddy proxies it.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/v1/auth/register", post(register))
        .route("/v1/auth/login", post(login))
        .route("/v1/auth/refresh", post(refresh))
        .route("/v1/auth/logout", post(logout))
        .route("/v1/auth/verify", post(verify).get(verify_by_link))
        .route("/v1/auth/password-reset", post(request_reset))
        .route(
            "/v1/auth/password-reset/confirm",
            post(confirm_reset).get(reset_page::show),
        )
        // CLD-002's enrolment (spec 06 §6.5).
        .route("/v1/sites/{id}/claim-tokens", post(enrol::claim_token))
        .route("/v1/devices/enroll", post(enrol::enroll))
        // Spec 07 §7.4's table, in its order.
        .route("/v1/sites", get(sites::list).post(sites::create))
        .route("/v1/sites/{id}", get(sites::get))
        .route(
            "/v1/sites/{id}/zones",
            get(sites::zones).post(sites::create_zone),
        )
        .route(
            "/v1/sites/{id}/zones/{zid}",
            patch(sites::patch_zone).delete(sites::delete_zone),
        )
        .route("/v1/sites/{id}/zones/{zid}/water", post(commands::water))
        .route(
            "/v1/sites/{id}/zones/{zid}/approve",
            post(commands::approve),
        )
        .route("/v1/sites/{id}/zones/{zid}/mode", put(commands::set_mode))
        .route(
            "/v1/sites/{id}/hold",
            post(commands::hold).delete(commands::resume),
        )
        .route("/v1/sites/{id}/away", put(commands::set_away))
        .route("/v1/sites/{id}/safety/reset", post(commands::safety_reset))
        .route("/v1/sites/{id}/readings", get(history::readings))
        .route("/v1/sites/{id}/events", get(history::events))
        .route(
            "/v1/sites/{id}/profiles",
            get(sites::profiles).post(sites::upsert_profile),
        )
        .route(
            "/v1/sites/{id}/members",
            get(sites::members).post(sites::invite),
        )
        .route(
            "/v1/sites/{id}/members/{account}",
            delete(sites::remove_member),
        )
        .route("/v1/almanac", get(sites::almanac))
        .route("/v1/commands/{id}", get(commands::result))
        .route(
            "/v1/push-tokens",
            put(push::register).delete(push::unregister),
        )
        // CLD-030. Unauthenticated on purpose: a client that cannot read
        // the document cannot discover how to authenticate.
        .route("/v1/openapi.json", get(crate::openapi::document))
        // What EMQX asks, on its own network and deliberately outside
        // `/v1` — Caddy proxies `/v1/*` and nothing else, so these are not
        // reachable from the internet (spec 06 §6.7).
        .route("/internal/emqx/authn", post(enrol::emqx_authn))
        .route("/internal/emqx/authz", post(enrol::emqx_authz))
        .with_state(state)
}

// --- the wire shapes ------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct Credentials {
    pub email: String,
    pub password: String,
}

#[derive(Debug, Serialize)]
pub struct Session {
    pub access_token: String,
    /// Seconds.
    pub expires_in: u64,
    pub refresh_token: String,
    pub token_type: &'static str,
    pub email_verified: bool,
}

#[derive(Debug, Deserialize)]
pub struct RefreshRequest {
    pub refresh_token: String,
}

#[derive(Debug, Deserialize)]
pub struct TokenRequest {
    pub token: String,
}

#[derive(Debug, Deserialize)]
pub struct TokenQuery {
    pub token: String,
}

#[derive(Debug, Deserialize)]
pub struct EmailRequest {
    pub email: String,
}

#[derive(Debug, Deserialize)]
pub struct ResetRequest {
    pub token: String,
    pub password: String,
}

// --- helpers --------------------------------------------------------------

/// A fresh secret: 32 bytes of randomness, in hex.
#[must_use]
pub fn new_secret() -> String {
    use rand::RngCore as _;
    let mut bytes = [0_u8; TOKEN_BYTES];
    rand::thread_rng().fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A fresh secret, and the digest to store beside it.
fn new_token() -> (String, [u8; 32]) {
    let secret = new_secret();
    let digest = auth::digest(secret.as_bytes());
    (secret, digest)
}

/// Count an attempt against the caller's address and, where it is known, the
/// account (CLD-013).
fn spend(state: &AppState, keys: &[String]) -> Result<(), Problem> {
    let now = state.now();
    for key in keys {
        if let Err(wait) = state.limiter.check(key, now) {
            return Err(Problem::rate_limited(wait.as_secs()));
        }
    }
    Ok(())
}

/// Who is calling, for CLD-013's per-address half.
///
/// `canopy-api` is never reachable directly — it is not published to the
/// host, and Caddy is the only thing on its network that talks to it — so
/// every request arrives from Caddy's container address. Counting *that*
/// would make "ten a minute" the limit for the whole internet at once,
/// which is both useless against an attacker and an easy way for one to
/// lock out every real user.
///
/// So the last entry of `X-Forwarded-For` wins: with exactly one proxy in
/// front, that is the address Caddy observed. Trusting the header is only
/// safe because of the deployment — if `canopy-api` were ever published,
/// this would become a header anybody could set, and the compose test that
/// keeps it unpublished is what holds that up.
#[derive(Debug, Clone, Copy)]
pub struct ClientIp(pub Option<std::net::IpAddr>);

impl<S: Sync> FromRequestParts<S> for ClientIp {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let forwarded = parts
            .headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit(',').next())
            .and_then(|v| v.trim().parse().ok());
        let peer = parts
            .extensions
            .get::<ConnectInfo<std::net::SocketAddr>>()
            .map(|ConnectInfo(a)| a.ip());
        Ok(Self(forwarded.or(peer)))
    }
}

impl ClientIp {
    fn key(self) -> String {
        // The address only: counting the port would make every connection a
        // new client and the limit would never bite.
        self.0
            .map_or_else(|| "ip:unknown".to_owned(), |ip| format!("ip:{ip}"))
    }
}

/// Everything the database can go wrong with looks the same from outside.
fn db_failed(context: &str, e: &impl std::fmt::Display) -> Problem {
    tracing::error!(error = %e, "{context}");
    Problem::internal()
}

async fn issue_session(
    state: &AppState,
    account: &auth::Account,
    family: Uuid,
) -> Result<Session, Problem> {
    let now = state.now();
    let verified = account.verified_at.is_some();
    let access = state.config.signing_key.issue(account.id, verified, now);
    let (secret, digest) = new_token();

    auth::store_refresh(
        &state.pool,
        account.id,
        family,
        &digest,
        now + REFRESH_LIFETIME,
    )
    .await
    .map_err(|e| db_failed("cannot store a refresh token", &e))?;

    Ok(Session {
        access_token: access.token,
        expires_in: access.expires_in.as_secs(),
        refresh_token: secret,
        token_type: "Bearer",
        email_verified: verified,
    })
}

fn looks_like_an_address(email: &str) -> bool {
    // Deliberately minimal. The only check that means anything is whether
    // the message arrives, and that is what the verification link is for.
    let email = email.trim();
    (3..=254).contains(&email.len())
        && email.split('@').count() == 2
        && !email.starts_with('@')
        && !email.ends_with('@')
        && !email.contains(char::is_whitespace)
}

// --- endpoints ------------------------------------------------------------

/// Register. Answers 202 whether or not the address was already taken, and
/// sends mail either way — a verification link to a new account, and to an
/// existing one a note that somebody tried. A 409 here would be a way to ask
/// Canopy whether an address has an account.
async fn register(
    State(state): State<AppState>,
    client: ClientIp,
    Json(body): Json<Credentials>,
) -> Result<StatusCode, Problem> {
    spend(&state, &[client.key()])?;

    if !looks_like_an_address(&body.email) {
        return Err(Problem::bad_request("that is not an email address"));
    }
    let hash = password::hash(&body.password).map_err(|e| Problem::bad_request(e.to_string()))?;

    match auth::create_account(&state.pool, &body.email, &hash).await {
        Ok(id) => {
            send_verification(&state, id, &body.email).await;
        }
        Err(tendrix_canopy_db::DbError::EmailTaken) => {
            // Somebody tried to register an address that is already in use.
            // Telling the *owner* is useful; telling the caller is not.
            let message = mail::Message {
                to: body.email.trim().to_lowercase(),
                subject: "Somebody tried to register your address".to_owned(),
                body: format!(
                    "Somebody tried to create a Tendrix account with this \
                     address, which already has one. Nothing has changed. If \
                     it was you and you have forgotten your password, ask for \
                     a reset at {}.\n",
                    state.config.public_url
                ),
            };
            if let Err(e) = state.mailer.send(message) {
                tracing::warn!(error = %e, "cannot send the duplicate-registration notice");
            }
        }
        Err(e) => return Err(db_failed("cannot create an account", &e)),
    }

    Ok(StatusCode::ACCEPTED)
}

async fn send_verification(state: &AppState, account: Uuid, email: &str) {
    let (secret, digest) = new_token();
    let expires = state.now() + VERIFY_LIFETIME;
    if let Err(e) = auth::store_email_token(&state.pool, account, "verify", &digest, expires).await
    {
        tracing::error!(error = %e, "cannot store a verification token");
        return;
    }
    let mut message = mail::verification(&state.config.public_url, &secret);
    message.to = email.trim().to_lowercase();
    if let Err(e) = state.mailer.send(message) {
        tracing::warn!(error = %e, "cannot send the verification mail");
    }
}

/// Log in. One answer for a wrong password, an unknown address and a locked
/// account, and the work is the same either way.
async fn login(
    State(state): State<AppState>,
    client: ClientIp,
    Json(body): Json<Credentials>,
) -> Result<Json<Session>, Problem> {
    spend(&state, &[client.key()])?;

    let account = auth::account_by_email(&state.pool, &body.email)
        .await
        .map_err(|e| db_failed("cannot look up an account", &e))?;

    let Some(account) = account else {
        // Hash anyway. Returning immediately for an unknown address makes
        // the response measurably faster than for a known one, which is a
        // way to enumerate accounts with a stopwatch.
        let _ = password::hash(&body.password);
        return Err(Problem::invalid_credentials());
    };

    // The per-account half of CLD-013, now that there is an account to
    // count against.
    spend(&state, &[format!("account:{}", account.id)])?;

    if !password::verify(&body.password, &account.password_hash) {
        return Err(Problem::invalid_credentials());
    }

    // A new login starts a new family: it is a new session, unrelated to
    // whatever else this person has open.
    let session = issue_session(&state, &account, Uuid::new_v4()).await?;
    Ok(Json(session))
}

/// Exchange a refresh token for the next one (CLD-011).
async fn refresh(
    State(state): State<AppState>,
    client: ClientIp,
    Json(body): Json<RefreshRequest>,
) -> Result<Json<Session>, Problem> {
    spend(&state, &[client.key()])?;

    let digest = auth::digest(body.refresh_token.as_bytes());
    let now = state.now();
    let outcome = auth::take_refresh(&state.pool, &digest, now)
        .await
        .map_err(|e| db_failed("cannot take a refresh token", &e))?;

    let (account_id, family_id) = match outcome {
        RefreshOutcome::Rotated {
            account_id,
            family_id,
        } => (account_id, family_id),
        RefreshOutcome::Replayed { family_id } => {
            // Already handled in the database — the family is revoked. This
            // is worth a loud log line: it is the only signal Canopy gets
            // that somebody's session was copied.
            tracing::warn!(
                %family_id,
                "a refresh token was presented twice; the session family has been revoked"
            );
            return Err(Problem::invalid_credentials());
        }
        RefreshOutcome::Revoked | RefreshOutcome::Expired | RefreshOutcome::Unknown => {
            return Err(Problem::invalid_credentials());
        }
    };

    let account = auth::account_by_id(&state.pool, account_id)
        .await
        .map_err(|e| db_failed("cannot look up an account", &e))?
        .ok_or_else(Problem::invalid_credentials)?;

    // The successor stays in the same family, so a replay of *either* ends
    // both.
    let session = issue_session(&state, &account, family_id).await?;
    Ok(Json(session))
}

/// Log out: end this session and no other.
async fn logout(
    State(state): State<AppState>,
    Json(body): Json<RefreshRequest>,
) -> Result<StatusCode, Problem> {
    let digest = auth::digest(body.refresh_token.as_bytes());
    // Spending it first means a token presented to `logout` cannot then be
    // used to refresh, even in the window before the revocation lands.
    let outcome = auth::take_refresh(&state.pool, &digest, state.now())
        .await
        .map_err(|e| db_failed("cannot take a refresh token", &e))?;

    if let RefreshOutcome::Rotated { family_id, .. } | RefreshOutcome::Replayed { family_id } =
        outcome
    {
        auth::revoke_family(&state.pool, family_id)
            .await
            .map_err(|e| db_failed("cannot revoke a session family", &e))?;
    }
    // Always 204: whether the token was real is not the caller's business,
    // and a client logging out twice should not see an error.
    Ok(StatusCode::NO_CONTENT)
}

async fn verify(
    State(state): State<AppState>,
    Json(body): Json<TokenRequest>,
) -> Result<StatusCode, Problem> {
    verify_token(&state, &body.token).await
}

/// The same thing, for the link in the email, which is a GET because that is
/// what a mail client follows.
async fn verify_by_link(
    State(state): State<AppState>,
    Query(query): Query<TokenQuery>,
) -> Result<StatusCode, Problem> {
    verify_token(&state, &query.token).await
}

async fn verify_token(state: &AppState, token: &str) -> Result<StatusCode, Problem> {
    let digest = auth::digest(token.as_bytes());
    let account = auth::take_email_token(&state.pool, "verify", &digest, state.now())
        .await
        .map_err(|e| db_failed("cannot take a verification token", &e))?;

    let Some(account) = account else {
        return Err(Problem::new(
            StatusCode::BAD_REQUEST,
            "bad-link",
            "That link is not valid any more",
        ));
    };
    auth::mark_verified(&state.pool, account)
        .await
        .map_err(|e| db_failed("cannot mark an account verified", &e))?;
    Ok(StatusCode::NO_CONTENT)
}

/// Ask for a reset link. Always 202 — see the note at the top of the file.
async fn request_reset(
    State(state): State<AppState>,
    client: ClientIp,
    Json(body): Json<EmailRequest>,
) -> Result<StatusCode, Problem> {
    spend(&state, &[client.key()])?;

    let account = auth::account_by_email(&state.pool, &body.email)
        .await
        .map_err(|e| db_failed("cannot look up an account", &e))?;

    if let Some(account) = account {
        let (secret, digest) = new_token();
        let expires = state.now() + RESET_LIFETIME;
        if let Err(e) =
            auth::store_email_token(&state.pool, account.id, "reset", &digest, expires).await
        {
            return Err(db_failed("cannot store a reset token", &e));
        }
        let mut message = mail::password_reset(&state.config.public_url, &secret);
        message.to = account.email;
        if let Err(e) = state.mailer.send(message) {
            tracing::warn!(error = %e, "cannot send the reset mail");
        }
    }

    Ok(StatusCode::ACCEPTED)
}

/// Spend a reset link and set the new password. Every session ends, which is
/// the point of resetting it.
async fn confirm_reset(
    State(state): State<AppState>,
    client: ClientIp,
    Json(body): Json<ResetRequest>,
) -> Result<StatusCode, Problem> {
    spend(&state, &[client.key()])?;

    // The password is checked before the link is spent, so a link is not
    // burned by a password the caller could simply correct.
    let hash = password::hash(&body.password).map_err(|e| Problem::bad_request(e.to_string()))?;

    let digest = auth::digest(body.token.as_bytes());
    let account = auth::take_email_token(&state.pool, "reset", &digest, state.now())
        .await
        .map_err(|e| db_failed("cannot take a reset token", &e))?;

    let Some(account) = account else {
        return Err(Problem::new(
            StatusCode::BAD_REQUEST,
            "bad-link",
            "That link is not valid any more",
        ));
    };

    auth::set_password(&state.pool, account, &hash)
        .await
        .map_err(|e| db_failed("cannot set a password", &e))?;
    Ok(StatusCode::NO_CONTENT)
}
