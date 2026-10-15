//! Passwords, access tokens and rate limits (P3-T03, CLD-010, CLD-011, CLD-013).
//!
//! All three are pure — no database, no clock of their own — so they are
//! tested here directly and exhaustively, and `tests/auth_api.rs` exercises
//! them through the endpoints.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::time::Duration;

use tendrix_canopy_api::password;
use tendrix_canopy_api::ratelimit::RateLimiter;
use tendrix_canopy_api::token::{self, Claims, SigningKey, TokenError, ACCESS_LIFETIME};
use time::OffsetDateTime;
use uuid::Uuid;

// --- CLD-010: argon2id ----------------------------------------------------

#[test]
fn a_password_verifies_against_its_own_hash_and_nothing_else() {
    let hash = password::hash("correct horse battery staple").expect("hash");
    assert!(password::verify("correct horse battery staple", &hash));
    assert!(!password::verify("correct horse battery stapl", &hash));
    assert!(!password::verify("", &hash));
}

/// Argon2id, not argon2i or argon2d, and not something faster. The PHC
/// string says which was used, and it is the only place that records it.
#[test]
fn the_hash_says_it_is_argon2id() {
    let hash = password::hash("whatever you like").expect("hash");
    assert!(
        hash.starts_with("$argon2id$"),
        "CLD-010 says argon2id; the hash is `{hash}`"
    );
}

/// Two accounts with the same password must not have the same hash, or the
/// database shows an attacker which users to try first.
#[test]
fn the_same_password_hashes_differently_every_time() {
    let a = password::hash("the same password").expect("hash");
    let b = password::hash("the same password").expect("hash");
    assert_ne!(a, b, "the salt is not random");
    assert!(password::verify("the same password", &a));
    assert!(password::verify("the same password", &b));
}

/// The demo account's hash is `!` (P3-T02), and so is any account a future
/// migration locks. Verification must refuse it rather than erroring in a
/// way a caller might mistake for success.
#[test]
fn a_locked_account_cannot_be_logged_into() {
    assert!(!password::verify("", "!"));
    assert!(!password::verify("!", "!"));
    assert!(!password::verify("anything", "!"));
    assert!(!password::verify("x", ""));
}

/// A password long enough to be a denial of service is refused rather than
/// hashed: argon2 over a megabyte is a free way to occupy the API.
#[test]
fn an_absurdly_long_password_is_refused() {
    assert!(password::hash(&"a".repeat(4096)).is_err());
    assert!(password::hash(&"a".repeat(password::MAX_LENGTH)).is_ok());
}

#[test]
fn a_password_shorter_than_the_minimum_is_refused() {
    assert!(password::hash("short").is_err());
    assert!(password::hash(&"a".repeat(password::MIN_LENGTH)).is_ok());
}

// --- CLD-011: access tokens ----------------------------------------------

fn key() -> SigningKey {
    SigningKey::from_seed(&[42; 32])
}

#[test]
fn the_access_token_lifetime_is_the_one_the_spec_gives() {
    assert_eq!(
        ACCESS_LIFETIME,
        Duration::from_secs(15 * 60),
        "CLD-011 says fifteen minutes"
    );
}

#[test]
fn a_token_this_key_signed_verifies() {
    let key = key();
    let account = Uuid::new_v4();
    let now = OffsetDateTime::now_utc();

    let issued = key.issue(account, true, now);
    let claims: Claims = key.verify(&issued.token, now).expect("verify");
    assert_eq!(claims.account(), Some(account));
    assert!(claims.email_verified);
    assert_eq!(issued.expires_in, ACCESS_LIFETIME);
}

/// The reason this is hand-written rather than taken from a JWT library:
/// a verifier that honours the token's own `alg` can be told to use `none`,
/// or to treat a public key as an HMAC secret. This one only knows EdDSA,
/// so there is nothing to negotiate.
#[test]
fn a_token_that_asks_for_a_different_algorithm_is_refused() {
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;

    let key = key();
    let now = OffsetDateTime::now_utc();
    let real = key.issue(Uuid::new_v4(), true, now).token;
    let parts: Vec<&str> = real.split('.').collect();

    for header in [
        r#"{"alg":"none","typ":"JWT"}"#,
        r#"{"alg":"HS256","typ":"JWT"}"#,
    ] {
        let forged = format!("{}.{}.{}", b64.encode(header), parts[1], parts[2]);
        assert!(
            matches!(key.verify(&forged, now), Err(TokenError::Algorithm)),
            "`{header}` was accepted"
        );
    }

    // And the unsigned form, which is what `alg: none` is really asking for.
    let unsigned = format!("{}.{}.", parts[0], parts[1]);
    assert!(key.verify(&unsigned, now).is_err());
}

#[test]
fn a_token_another_key_signed_is_refused() {
    let now = OffsetDateTime::now_utc();
    let issued = SigningKey::from_seed(&[1; 32]).issue(Uuid::new_v4(), true, now);
    let result = SigningKey::from_seed(&[2; 32]).verify(&issued.token, now);
    assert!(matches!(result, Err(TokenError::Signature)), "{result:?}");
}

/// Changing a single claim must invalidate the signature — this is the test
/// that would catch a verifier checking the signature over the wrong bytes.
#[test]
fn an_edited_claim_is_refused() {
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;

    let key = key();
    let now = OffsetDateTime::now_utc();
    let issued = key.issue(Uuid::new_v4(), false, now);
    let parts: Vec<&str> = issued.token.split('.').collect();

    let claims = String::from_utf8(b64.decode(parts[1]).expect("decode")).expect("utf-8");
    let edited = claims.replace(r#""ver":false"#, r#""ver":true"#);
    assert_ne!(edited, claims, "the claim was not where it was expected");

    let forged = format!("{}.{}.{}", parts[0], b64.encode(edited), parts[2]);
    assert!(matches!(
        key.verify(&forged, now),
        Err(TokenError::Signature)
    ));
}

#[test]
fn a_token_is_refused_after_fifteen_minutes() {
    let key = key();
    let now = OffsetDateTime::now_utc();
    let issued = key.issue(Uuid::new_v4(), true, now);

    assert!(key
        .verify(&issued.token, now + time::Duration::seconds(899))
        .is_ok());
    assert!(
        matches!(
            key.verify(&issued.token, now + time::Duration::seconds(901)),
            Err(TokenError::Expired)
        ),
        "a token outlived CLD-011's fifteen minutes"
    );
}

/// Two machines whose clocks differ by a second should not reject each
/// other's tokens, but the tolerance must be small.
#[test]
fn a_small_clock_difference_is_tolerated_and_a_large_one_is_not() {
    let key = key();
    let now = OffsetDateTime::now_utc();
    let issued = key.issue(Uuid::new_v4(), true, now);

    assert!(key
        .verify(&issued.token, now - time::Duration::seconds(5))
        .is_ok());
    assert!(
        key.verify(&issued.token, now - time::Duration::hours(1))
            .is_err(),
        "a token issued an hour in the future was accepted"
    );
}

#[test]
fn a_token_names_its_issuer() {
    use base64::Engine as _;
    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let key = key();
    let now = OffsetDateTime::now_utc();
    let issued = key.issue(Uuid::new_v4(), true, now);
    let parts: Vec<&str> = issued.token.split('.').collect();
    let claims = String::from_utf8(b64.decode(parts[1]).expect("decode")).expect("utf-8");
    assert!(
        claims.contains(token::ISSUER),
        "the token does not name its issuer: {claims}"
    );
}

#[test]
fn rubbish_is_refused_without_panicking() {
    let key = key();
    let now = OffsetDateTime::now_utc();
    let emoji = "🥀".repeat(10);
    for junk in [
        "",
        ".",
        "..",
        "a.b.c",
        "not a token",
        "...",
        "a.b.c.d",
        emoji.as_str(),
    ] {
        assert!(key.verify(junk, now).is_err(), "`{junk}` was accepted");
    }
}

/// A seed of the wrong length is a misconfigured deployment, and it has to
/// say so rather than pad or truncate into a key nobody meant.
#[test]
fn a_signing_key_of_the_wrong_length_is_refused() {
    assert!(SigningKey::from_hex("").is_err());
    assert!(SigningKey::from_hex(&"ab".repeat(16)).is_err());
    assert!(SigningKey::from_hex(&"ab".repeat(32)).is_ok());
    assert!(SigningKey::from_hex(&"zz".repeat(32)).is_err());
}

// --- CLD-013: rate limiting ----------------------------------------------

#[test]
fn ten_attempts_a_minute_are_allowed_and_the_eleventh_is_not() {
    let limiter = RateLimiter::default();
    let now = OffsetDateTime::now_utc();

    for n in 1..=10 {
        assert!(
            limiter.check("ip:198.51.100.7", now).is_ok(),
            "attempt {n} was refused"
        );
    }
    assert!(
        limiter.check("ip:198.51.100.7", now).is_err(),
        "CLD-013 says ten a minute"
    );
}

#[test]
fn the_window_moves() {
    let limiter = RateLimiter::default();
    let now = OffsetDateTime::now_utc();
    for _ in 0..10 {
        let _ = limiter.check("ip:a", now);
    }
    assert!(limiter
        .check("ip:a", now + time::Duration::seconds(59))
        .is_err());
    assert!(
        limiter
            .check("ip:a", now + time::Duration::seconds(61))
            .is_ok(),
        "the limit never lifts"
    );
}

/// Per IP *and* per account (CLD-013): one noisy address must not lock
/// everybody out, and one targeted account must not be brute-forced from a
/// thousand addresses.
#[test]
fn the_counters_are_separate() {
    let limiter = RateLimiter::default();
    let now = OffsetDateTime::now_utc();
    for _ in 0..11 {
        let _ = limiter.check("ip:noisy", now);
    }
    assert!(limiter.check("ip:noisy", now).is_err());
    assert!(limiter.check("ip:quiet", now).is_ok());
    assert!(limiter.check("account:someone", now).is_ok());
}

/// The refusal has to tell the client when to come back, or a well-behaved
/// app retries immediately and stays locked out.
#[test]
fn a_refusal_says_how_long_to_wait() {
    let limiter = RateLimiter::default();
    let now = OffsetDateTime::now_utc();
    for _ in 0..10 {
        let _ = limiter.check("ip:a", now);
    }
    let wait = limiter
        .check("ip:a", now + time::Duration::seconds(20))
        .expect_err("refused");
    assert!(
        wait.as_secs() > 0 && wait.as_secs() <= 60,
        "retry-after is {wait:?}"
    );
}

/// A limiter that remembers every address it has ever seen is a slow memory
/// leak with an attacker's hand on the tap.
#[test]
fn the_limiter_forgets_addresses_it_has_not_heard_from() {
    let limiter = RateLimiter::default();
    let now = OffsetDateTime::now_utc();
    for n in 0..5_000 {
        let _ = limiter.check(&format!("ip:10.0.{}.{}", n / 256, n % 256), now);
    }
    assert!(limiter.tracked() > 0);

    let _ = limiter.check("ip:later", now + time::Duration::minutes(10));
    assert!(
        limiter.tracked() < 10,
        "{} keys are still being tracked ten minutes later",
        limiter.tracked()
    );
}
