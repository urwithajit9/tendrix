//! Access tokens: JWT, EdDSA, fifteen minutes (CLD-011).
//!
//! Written out rather than taken from a JWT library, and that is a security
//! decision rather than a dependency one.
//!
//! Most of the famous JWT vulnerabilities are a verifier doing what the
//! *token* told it to: `alg: none`, or `alg: HS256` against a key meant for
//! RSA. A library has to support that negotiation because its callers need
//! every algorithm. Canopy issues and verifies its own tokens with one
//! algorithm and one key, so the flexibility is pure liability — this
//! verifier rejects anything whose header does not say exactly `EdDSA`, and
//! there is no code path that could use another.
//!
//! The dependency argument points the same way: the pure-Rust backend of
//! `jsonwebtoken` pulls in `rsa`, which carries an unresolved advisory
//! (RUSTSEC-2023-0071) that `cargo deny` rightly refuses. `ed25519-dalek`
//! does the actual cryptography here; what is written out below is base64
//! and JSON.

use std::time::Duration;

use base64::Engine as _;
use ed25519_dalek::{Signature, Signer, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

/// CLD-011: fifteen minutes. Short, because the only way to end an access
/// token early is to wait for it — revocation happens at the refresh token
/// (`canopy_db::auth`), which is checked against the database every time.
pub const ACCESS_LIFETIME: Duration = Duration::from_secs(15 * 60);

/// `iss`. A token from somewhere else is not a token.
pub const ISSUER: &str = "tendrix-canopy";

/// How far apart two machines' clocks may be.
///
/// Applied to `iat` and deliberately **not** to `exp`. A token issued by a
/// clock a few seconds ahead should not be rejected as being from the
/// future; a token accepted a few seconds past its expiry is just CLD-011's
/// fifteen minutes quietly becoming fifteen and a half, which is a limit
/// moved rather than a clock accommodated.
const SKEW: time::Duration = time::Duration::seconds(30);

const B64: base64::engine::general_purpose::GeneralPurpose =
    base64::engine::general_purpose::URL_SAFE_NO_PAD;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TokenError {
    #[error("the token is not three dot-separated parts")]
    Malformed,
    #[error("the token asks for an algorithm this issuer does not use")]
    Algorithm,
    #[error("the signature does not match")]
    Signature,
    #[error("the token has expired")]
    Expired,
    #[error("the token was issued by somebody else")]
    Issuer,
}

/// What a Canopy access token says.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Claims {
    pub iss: String,
    /// The account, as a UUID string.
    pub sub: String,
    pub iat: i64,
    pub exp: i64,
    /// This token, so a future deny-list has something to name.
    pub jti: String,
    /// Whether the account's email address has been verified (CLD-010).
    /// Carried in the token so an endpoint can refuse a write without a
    /// database round trip.
    #[serde(rename = "ver")]
    pub email_verified: bool,
}

impl Claims {
    /// The account, or `None` if `sub` is not a UUID.
    #[must_use]
    pub fn account(&self) -> Option<Uuid> {
        Uuid::parse_str(&self.sub).ok()
    }
}

/// A freshly issued token and how long it lasts, as `/auth/login` returns it.
#[derive(Debug, Clone)]
pub struct Issued {
    pub token: String,
    pub expires_in: Duration,
}

/// The key Canopy signs access tokens with.
///
/// Distinct from CLD-003's command-signing key, which hubs pin at enrolment
/// and which P3-T07 introduces. Conflating them would mean rotating a hub's
/// trust anchor every time a session secret changed.
#[derive(Clone)]
pub struct SigningKey {
    signing: ed25519_dalek::SigningKey,
    verifying: VerifyingKey,
}

impl std::fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SigningKey(<redacted>)")
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum KeyError {
    #[error("CANOPY_JWT_SIGNING_KEY must be 64 hexadecimal characters (32 bytes); got {0}")]
    Length(usize),
    #[error("CANOPY_JWT_SIGNING_KEY is not hexadecimal")]
    NotHex,
}

impl SigningKey {
    #[must_use]
    pub fn from_seed(seed: &[u8; 32]) -> Self {
        let signing = ed25519_dalek::SigningKey::from_bytes(seed);
        let verifying = signing.verifying_key();
        Self { signing, verifying }
    }

    /// Read the key from its configured form: 64 hexadecimal characters.
    ///
    /// Anything else is a misconfigured deployment and is refused rather
    /// than padded or truncated into a key nobody chose.
    ///
    /// # Errors
    /// If the string is not exactly 32 bytes of hexadecimal.
    pub fn from_hex(hex: &str) -> Result<Self, KeyError> {
        let hex = hex.trim();
        if hex.len() != 64 {
            return Err(KeyError::Length(hex.len()));
        }
        let mut seed = [0_u8; 32];
        let (pairs, rest) = hex.as_bytes().as_chunks::<2>();
        if !rest.is_empty() {
            return Err(KeyError::Length(hex.len()));
        }
        for (slot, pair) in seed.iter_mut().zip(pairs) {
            let pair = std::str::from_utf8(pair).map_err(|_| KeyError::NotHex)?;
            *slot = u8::from_str_radix(pair, 16).map_err(|_| KeyError::NotHex)?;
        }
        Ok(Self::from_seed(&seed))
    }

    /// The public half, for anything that needs to verify without signing.
    #[must_use]
    pub fn public_key_hex(&self) -> String {
        self.verifying
            .to_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// Issue an access token for `account`.
    #[must_use]
    pub fn issue(&self, account: Uuid, email_verified: bool, now: OffsetDateTime) -> Issued {
        let exp = now + time::Duration::seconds(ACCESS_LIFETIME.as_secs().cast_signed());
        let claims = Claims {
            iss: ISSUER.to_owned(),
            sub: account.to_string(),
            iat: now.unix_timestamp(),
            exp: exp.unix_timestamp(),
            jti: Uuid::new_v4().to_string(),
            email_verified,
        };

        // `typ` and `alg` only; no `kid`, because there is one key and
        // naming it would invite a verifier to go looking for another.
        let header = B64.encode(br#"{"alg":"EdDSA","typ":"JWT"}"#);
        let payload = B64.encode(serde_json::to_vec(&claims).unwrap_or_default());
        let signing_input = format!("{header}.{payload}");
        let signature = B64.encode(self.signing.sign(signing_input.as_bytes()).to_bytes());

        Issued {
            token: format!("{signing_input}.{signature}"),
            expires_in: ACCESS_LIFETIME,
        }
    }

    /// Verify a token and return what it says.
    ///
    /// # Errors
    /// If it is malformed, asks for another algorithm, is signed by another
    /// key, comes from another issuer, or has expired.
    pub fn verify(&self, token: &str, now: OffsetDateTime) -> Result<Claims, TokenError> {
        let mut parts = token.split('.');
        let (Some(header), Some(payload), Some(signature), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(TokenError::Malformed);
        };

        // The algorithm is checked *before* the signature, so a token
        // claiming `none` is refused as such rather than as a bad signature.
        let header_json = B64.decode(header).map_err(|_| TokenError::Malformed)?;
        let header_json: serde_json::Value =
            serde_json::from_slice(&header_json).map_err(|_| TokenError::Malformed)?;
        if header_json.get("alg").and_then(|a| a.as_str()) != Some("EdDSA") {
            return Err(TokenError::Algorithm);
        }
        if header_json.get("typ").and_then(|t| t.as_str()) != Some("JWT") {
            return Err(TokenError::Algorithm);
        }

        let signature = B64.decode(signature).map_err(|_| TokenError::Signature)?;
        let signature: [u8; 64] = signature.try_into().map_err(|_| TokenError::Signature)?;
        let signature = Signature::from_bytes(&signature);
        let signing_input = format!("{header}.{payload}");
        self.verifying
            .verify(signing_input.as_bytes(), &signature)
            .map_err(|_| TokenError::Signature)?;

        let claims = B64.decode(payload).map_err(|_| TokenError::Malformed)?;
        let claims: Claims = serde_json::from_slice(&claims).map_err(|_| TokenError::Malformed)?;

        if claims.iss != ISSUER {
            return Err(TokenError::Issuer);
        }
        // A timestamp that is not a timestamp is treated as expired rather
        // than as zero, which would be 1970 and valid forever in the wrong
        // direction.
        match OffsetDateTime::from_unix_timestamp(claims.exp) {
            Ok(exp) if now < exp => {}
            _ => return Err(TokenError::Expired),
        }
        // Issued in the future by more than the skew: either a clock is
        // badly wrong or the claims were edited.
        match OffsetDateTime::from_unix_timestamp(claims.iat) {
            Ok(iat) if iat <= now + SKEW => {}
            _ => return Err(TokenError::Expired),
        }
        Ok(claims)
    }
}
