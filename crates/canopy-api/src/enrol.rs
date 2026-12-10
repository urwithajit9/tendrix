//! Claim tokens, enrolment, and the two questions EMQX asks
//! (CLD-002, CLD-003, PRO-051, spec 06 §6.5 and §6.7).
//!
//! The chain of trust a device walks:
//!
//! 1. The owner asks for a **claim token** — thirty minutes, single use,
//!    bound to one site.
//! 2. The app hands it to the device over the local pairing session.
//! 3. The device generates a key, sends a CSR and the token, and gets back
//!    a certificate, the intermediate, and Canopy's command-signing public
//!    key to pin (CLD-003).
//! 4. It connects to EMQX with mTLS, and EMQX asks Canopy the two questions
//!    at the bottom of this file about every connection and every topic.
//!
//! Step 4 is where the site boundary is actually enforced, so the prefix
//! comparison there is written to be read: `canopy/<site>/` with the
//! trailing slash, because `starts_with("canopy/<site>")` would also match
//! a site whose identifier merely begins with this one's.

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use tendrix_canopy_common::sitekeys::SiteKeys;
use tendrix_canopy_db::{api, auth};
use time::Duration;
use uuid::Uuid;

use crate::caller::SiteRole;
use crate::castore;
use crate::problem::Problem;
use crate::routes::AppState;

/// PRO-051: thirty minutes.
pub const CLAIM_LIFETIME: Duration = Duration::minutes(30);

/// Spec 07 §7.3's `device.kind`. A device that calls itself something else
/// is a mistake or an attempt, and either way it is not enrolled.
const KINDS: &[&str] = &["hub", "stem", "root", "leaf", "guard", "radio"];

/// The prefix every site's topics live under (spec 06 §6.7).
const PREFIX: &str = "canopy/";

#[derive(Debug, Serialize)]
pub struct ClaimTokenIssued {
    pub claim_token: String,
    /// Seconds.
    pub expires_in: u64,
}

#[derive(Debug, Deserialize)]
pub struct EnrolRequest {
    pub claim_token: String,
    /// PEM, as the device's own key signed it.
    pub csr: String,
    pub kind: String,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct Enrolled {
    pub device_id: Uuid,
    pub site_id: Uuid,
    pub certificate: String,
    /// The intermediate, so a device can present a complete chain.
    pub chain: String,
    /// The authority to pin (HUB-050).
    ///
    /// Not the intermediate: EMQX presents a leaf signed by it, and a
    /// device that trusted only the intermediate would break the first
    /// time one was reissued — which is the rotation intermediates
    /// exist to make possible. Handed over here because enrolment is
    /// the one moment a device talks to Canopy over a connection
    /// authenticated by somebody else's PKI, and so the one moment it
    /// can learn a trust anchor safely.
    pub root: String,
    /// CLD-003. The hub pins this and will not act on a command signed by
    /// anything else.
    pub command_signing_key: String,
}

/// `POST /v1/sites/{id}/claim-tokens` — owner only.
pub async fn claim_token(
    State(state): State<AppState>,
    site: SiteRole,
) -> Result<(StatusCode, Json<ClaimTokenIssued>), Problem> {
    let site = site.require_owner()?;

    let secret = crate::routes::new_secret();
    let digest = auth::digest(secret.as_bytes());
    auth::create_claim_token(
        &state.pool,
        site.site,
        site.caller.account,
        &digest,
        state.now() + CLAIM_LIFETIME,
    )
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "cannot issue a claim token");
        Problem::internal()
    })?;

    Ok((
        StatusCode::CREATED,
        Json(ClaimTokenIssued {
            claim_token: secret,
            expires_in: CLAIM_LIFETIME.whole_seconds().unsigned_abs(),
        }),
    ))
}

/// `POST /v1/devices/enroll` — the device, with no account behind it.
///
/// The claim token is the only authentication there is at this point, which
/// is why the order below matters: everything that can be rejected without
/// touching the token is rejected first. A device whose request was
/// malformed has to be able to correct it and try again, rather than
/// sending its owner back to the app for another token.
pub async fn enroll(
    State(state): State<AppState>,
    Json(body): Json<EnrolRequest>,
) -> Result<(StatusCode, Json<Enrolled>), Problem> {
    if !KINDS.contains(&body.kind.as_str()) {
        return Err(Problem::bad_request(format!(
            "`{}` is not a kind of device",
            body.kind
        )));
    }
    let name = body.name.trim();
    if name.is_empty() || name.len() > 100 {
        return Err(Problem::bad_request("a device needs a name"));
    }
    // Parsing the CSR verifies its self-signature, which is the only
    // evidence the requester holds the key it is asking about. Done before
    // the token is spent.
    if rcgen::CertificateSigningRequestParams::from_pem(&body.csr).is_err() {
        return Err(Problem::bad_request(
            "that is not a certificate signing request signed by its own key",
        ));
    }

    let now = state.now();
    let digest = auth::digest(body.claim_token.as_bytes());
    let claim = auth::take_claim_token(&state.pool, &digest, now)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "cannot take a claim token");
            Problem::internal()
        })?
        .ok_or_else(|| {
            // Unknown, expired and already used are one answer: a device
            // cannot tell which, and neither can somebody guessing.
            Problem::new(
                StatusCode::UNAUTHORIZED,
                "bad-claim-token",
                "That claim token is not valid",
            )
        })?;

    let command_signing_key = site_command_key(&state, claim.site_id).await?;

    let device = Uuid::new_v4();
    let issued = match castore::site_ca(&state.config.ca_dir, &state.ca, claim.site_id, now) {
        Ok(Some(site_ca)) => site_ca.issue(&body.csr, device, claim.site_id, now),
        // An intermediate from before site authorities: issued from it
        // directly, as before P6-T09.
        Ok(None) => state.ca.issue(&body.csr, device, claim.site_id, now),
        Err(e) => {
            tracing::error!(error = %e, site = %claim.site_id, "cannot load the site's authority");
            return Err(Problem::internal());
        }
    }
    .map_err(|e| {
        tracing::error!(error = %e, "cannot issue a device certificate");
        Problem::internal()
    })?;

    // The certificate names a device id, so the row has to carry that id
    // rather than one the database chooses.
    let recorded = auth::record_enrolment_with_id(
        &state.pool,
        device,
        claim,
        &body.kind,
        name,
        &issued.fingerprint,
        issued.not_after,
        now,
    )
    .await
    .map_err(|e| {
        tracing::error!(error = %e, "cannot record an enrolment");
        Problem::internal()
    })?;

    tracing::info!(%recorded, site = %claim.site_id, kind = %body.kind, "a device enrolled");

    Ok((
        StatusCode::CREATED,
        Json(Enrolled {
            device_id: recorded,
            site_id: claim.site_id,
            certificate: issued.certificate_pem,
            chain: issued.chain_pem,
            root: state.ca.root_pem().to_owned(),
            command_signing_key,
        }),
    ))
}

/// The command key a device at this site pins (CLD-003, P6-T09).
///
/// The site's own, made now if the site has none and no device yet — so
/// nothing has pinned anything else. A site that has devices and no key of
/// its own is from before P6-T09: its hubs pinned the shared key, and a
/// new device must pin the same one, or Canopy could command one and not
/// the other. Such a site moves to its own key by rotation.
///
/// Fails closed: a key that cannot be made or read is a failed enrolment,
/// never a quiet fall back to the shared key.
async fn site_command_key(state: &AppState, site: Uuid) -> Result<String, Problem> {
    let keys = SiteKeys::new(&state.config.ca_dir);
    let failed = |e: &dyn std::fmt::Display| {
        tracing::error!(error = %e, %site, "cannot settle the site's command key");
        Problem::internal()
    };
    if keys.has_own(site) {
        return keys
            .current(site)
            .map(|k| k.public_key_hex())
            .map_err(|e| failed(&e));
    }
    let devices = api::devices(&state.pool, site)
        .await
        .map_err(|e| failed(&e))?;
    if devices.is_empty() {
        keys.create(site)
            .map(|k| k.public_key_hex())
            .map_err(|e| failed(&e))
    } else {
        Ok(state.command_public_key.clone())
    }
}

// --- what EMQX asks (spec 06 §6.7) ---------------------------------------

#[derive(Debug, Deserialize)]
pub struct EmqxAuthn {
    #[serde(default)]
    pub cert_common_name: String,
}

#[derive(Debug, Deserialize)]
pub struct EmqxAuthz {
    #[serde(default)]
    pub cert_common_name: String,
    #[serde(default)]
    pub topic: String,
    #[serde(default)]
    pub action: String,
}

#[derive(Debug, Serialize)]
pub struct EmqxVerdict {
    pub result: &'static str,
    /// Always false. A superuser bypasses every rule below it, so this is
    /// the one field whose value must never depend on anything.
    pub is_superuser: bool,
}

impl EmqxVerdict {
    fn allow() -> Self {
        Self {
            result: "allow",
            is_superuser: false,
        }
    }
    fn deny() -> Self {
        Self {
            result: "deny",
            is_superuser: false,
        }
    }
}

/// May this certificate connect at all?
///
/// Always 200: EMQX reads the verdict from the body, and a non-200 is
/// "ignore", which falls through to the next authenticator — of which there
/// is none, so it would land on EMQX's default rather than on this answer.
pub async fn emqx_authn(
    State(state): State<AppState>,
    Json(body): Json<EmqxAuthn>,
) -> Json<EmqxVerdict> {
    match site_of(&state, &body.cert_common_name).await {
        Some(_) => Json(EmqxVerdict::allow()),
        None => {
            tracing::warn!(cn = %body.cert_common_name, "a certificate with no device was refused");
            Json(EmqxVerdict::deny())
        }
    }
}

/// May this certificate publish to, or subscribe to, this topic?
pub async fn emqx_authz(
    State(state): State<AppState>,
    Json(body): Json<EmqxAuthz>,
) -> Json<EmqxVerdict> {
    let Some(site) = site_of(&state, &body.cert_common_name).await else {
        return Json(EmqxVerdict::deny());
    };
    if may_use(site, &body.topic) {
        Json(EmqxVerdict::allow())
    } else {
        tracing::warn!(
            cn = %body.cert_common_name, topic = %body.topic, action = %body.action,
            "a device asked for a topic outside its own site"
        );
        Json(EmqxVerdict::deny())
    }
}

/// Which site a certificate's common name belongs to, if any.
async fn site_of(state: &AppState, common_name: &str) -> Option<Uuid> {
    let device: Uuid = common_name.parse().ok()?;
    auth::device_site(&state.pool, device)
        .await
        .unwrap_or_else(|e| {
            // A database that is down must not become a database that says
            // yes. `None` denies.
            tracing::error!(error = %e, "cannot look up a device for EMQX");
            None
        })
}

/// The whole site boundary, in one function so it can be read and tested
/// as one.
///
/// The rule is: the topic is `canopy/<this site>/` followed by something.
/// Two details carry the weight.
///
/// **The trailing slash.** `canopy/<site>` without it also matches
/// `canopy/<site>extra/...`. Site identifiers are UUIDs only because Canopy
/// chose that, and a prefix check that relies on the shape of an identifier
/// is one that breaks the day the shape changes.
///
/// **Wildcards below the site are allowed, and above it are not.** A hub
/// subscribes to `canopy/<its site>/down/#`, so refusing every `+` and `#`
/// would break the only client this exists for. What must never match is a
/// wildcard in the *site* segment — `canopy/+/up/telemetry` is a
/// subscription to every garden in Canopy — and the literal comparison
/// below is what refuses it, because `+` is not a site identifier. This was
/// a blanket wildcard rejection until a mutation check showed the rejection
/// did no work the prefix comparison was not already doing, and that it
/// would have denied the hub its own downlink.
#[must_use]
pub fn may_use(site: Uuid, topic: &str) -> bool {
    let Some(rest) = topic.strip_prefix(PREFIX) else {
        return false;
    };
    let Some(rest) = rest.strip_prefix(&site.to_string()) else {
        return false;
    };
    // Exactly the site's own subtree, and something under it.
    rest.strip_prefix('/').is_some_and(|tail| !tail.is_empty())
}
