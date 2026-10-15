//! Accounts and sessions in the database (P3-T03, CLD-010, CLD-011).
//!
//! The interesting behaviour is all in refresh-token rotation, and it is the
//! kind that has to be exercised against the real thing: "mark used and issue
//! a successor" is two statements that must not interleave with another
//! request doing the same, and the answer to a replay depends on a row that
//! was deliberately kept rather than deleted.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

mod harness;

use harness::TestDb;
use tendrix_canopy_db::auth::{self, RefreshOutcome};
use tendrix_canopy_db::DbError;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

fn hash(seed: u8) -> [u8; 32] {
    [seed; 32]
}

async fn an_account(db: &TestDb, email: &str) -> Uuid {
    auth::create_account(&db.pool, email, "$argon2id$fake")
        .await
        .expect("create account")
}

// --- accounts -------------------------------------------------------------

#[tokio::test]
async fn an_account_is_found_by_its_email_whatever_its_case() {
    let db = TestDb::new().await;
    let id = an_account(&db, "Gardener@Example.COM").await;

    for spelling in [
        "Gardener@Example.COM",
        "gardener@example.com",
        "GARDENER@EXAMPLE.COM",
    ] {
        let found = auth::account_by_email(&db.pool, spelling)
            .await
            .expect("query")
            .unwrap_or_else(|| panic!("`{spelling}` found nothing"));
        assert_eq!(found.id, id);
    }
}

/// Two accounts for one address is two people who cannot both reset their
/// password. The case-insensitive match above only means anything if the
/// uniqueness is case-insensitive too.
#[tokio::test]
async fn the_same_address_cannot_be_registered_twice() {
    let db = TestDb::new().await;
    an_account(&db, "twice@example.com").await;

    let again = auth::create_account(&db.pool, "TWICE@example.com", "$argon2id$fake").await;
    assert!(
        matches!(again, Err(DbError::EmailTaken)),
        "a second registration gave {again:?}"
    );
}

#[tokio::test]
async fn a_new_account_is_not_verified() {
    let db = TestDb::new().await;
    let id = an_account(&db, "new@example.com").await;
    let account = auth::account_by_id(&db.pool, id).await.unwrap().unwrap();
    assert!(account.verified_at.is_none());

    auth::mark_verified(&db.pool, id).await.expect("verify");
    let account = auth::account_by_id(&db.pool, id).await.unwrap().unwrap();
    assert!(account.verified_at.is_some());
}

// --- refresh tokens (CLD-011) --------------------------------------------

async fn issue(db: &TestDb, account: Uuid, family: Uuid, seed: u8) -> Uuid {
    auth::store_refresh(
        &db.pool,
        account,
        family,
        &hash(seed),
        OffsetDateTime::now_utc() + Duration::days(30),
    )
    .await
    .expect("store refresh")
}

#[tokio::test]
async fn a_refresh_token_can_be_exchanged_once() {
    let db = TestDb::new().await;
    let account = an_account(&db, "rotate@example.com").await;
    let family = Uuid::new_v4();
    issue(&db, account, family, 1).await;

    let first = auth::take_refresh(&db.pool, &hash(1), OffsetDateTime::now_utc())
        .await
        .expect("take");
    assert_eq!(
        first,
        RefreshOutcome::Rotated {
            account_id: account,
            family_id: family
        }
    );
}

/// The property CLD-011's "rotating" exists for. A token presented twice
/// means two parties hold it and there is no way to tell which is the thief,
/// so every session descended from that login ends.
#[tokio::test]
async fn presenting_a_refresh_token_twice_kills_the_whole_family() {
    let db = TestDb::new().await;
    let account = an_account(&db, "replay@example.com").await;
    let family = Uuid::new_v4();
    issue(&db, account, family, 1).await;

    // The legitimate client refreshes, and gets a successor.
    let now = OffsetDateTime::now_utc();
    assert!(matches!(
        auth::take_refresh(&db.pool, &hash(1), now)
            .await
            .expect("take"),
        RefreshOutcome::Rotated { .. }
    ));
    issue(&db, account, family, 2).await;

    // Somebody else presents the one they copied.
    let replay = auth::take_refresh(&db.pool, &hash(1), now)
        .await
        .expect("take");
    assert_eq!(replay, RefreshOutcome::Replayed { family_id: family });

    // And the successor the honest client is holding is now worthless.
    let after = auth::take_refresh(&db.pool, &hash(2), now)
        .await
        .expect("take");
    assert_eq!(
        after,
        RefreshOutcome::Revoked,
        "the family was not revoked, so the thief's session survives"
    );
}

/// Revoking one family must not log the person out of their other devices.
#[tokio::test]
async fn revoking_a_family_leaves_the_other_sessions_alone() {
    let db = TestDb::new().await;
    let account = an_account(&db, "devices@example.com").await;
    let phone = Uuid::new_v4();
    let laptop = Uuid::new_v4();
    issue(&db, account, phone, 1).await;
    issue(&db, account, laptop, 2).await;

    let now = OffsetDateTime::now_utc();
    auth::take_refresh(&db.pool, &hash(1), now)
        .await
        .expect("take");
    auth::take_refresh(&db.pool, &hash(1), now)
        .await
        .expect("replay");

    issue(&db, account, laptop, 3).await;
    assert!(
        matches!(
            auth::take_refresh(&db.pool, &hash(3), now)
                .await
                .expect("take"),
            RefreshOutcome::Rotated { .. }
        ),
        "revoking the phone's family logged the laptop out too"
    );
}

#[tokio::test]
async fn an_unknown_refresh_token_is_simply_unknown() {
    let db = TestDb::new().await;
    let outcome = auth::take_refresh(&db.pool, &hash(9), OffsetDateTime::now_utc())
        .await
        .expect("take");
    assert_eq!(outcome, RefreshOutcome::Unknown);
}

/// Thirty days (CLD-011), and the expiry has to be checked against the
/// caller's clock rather than left to a sweep that may not have run.
#[tokio::test]
async fn an_expired_refresh_token_is_refused_before_anything_is_swept() {
    let db = TestDb::new().await;
    let account = an_account(&db, "stale@example.com").await;
    let issued = OffsetDateTime::now_utc() - Duration::days(40);
    auth::store_refresh(
        &db.pool,
        account,
        Uuid::new_v4(),
        &hash(1),
        issued + Duration::days(30),
    )
    .await
    .expect("store");

    let outcome = auth::take_refresh(&db.pool, &hash(1), OffsetDateTime::now_utc())
        .await
        .expect("take");
    assert_eq!(outcome, RefreshOutcome::Expired);
}

/// Logging out ends that session and no other.
#[tokio::test]
async fn logging_out_revokes_only_that_family() {
    let db = TestDb::new().await;
    let account = an_account(&db, "logout@example.com").await;
    let here = Uuid::new_v4();
    let elsewhere = Uuid::new_v4();
    issue(&db, account, here, 1).await;
    issue(&db, account, elsewhere, 2).await;

    auth::revoke_family(&db.pool, here).await.expect("revoke");

    let now = OffsetDateTime::now_utc();
    assert_eq!(
        auth::take_refresh(&db.pool, &hash(1), now)
            .await
            .expect("take"),
        RefreshOutcome::Revoked
    );
    assert!(matches!(
        auth::take_refresh(&db.pool, &hash(2), now)
            .await
            .expect("take"),
        RefreshOutcome::Rotated { .. }
    ));
}

/// Changing a password ends every session. Somebody resetting their password
/// because they think they have been compromised has to actually remove the
/// other party.
#[tokio::test]
async fn changing_the_password_ends_every_session() {
    let db = TestDb::new().await;
    let account = an_account(&db, "reset@example.com").await;
    issue(&db, account, Uuid::new_v4(), 1).await;
    issue(&db, account, Uuid::new_v4(), 2).await;

    auth::set_password(&db.pool, account, "$argon2id$new")
        .await
        .expect("set password");

    let now = OffsetDateTime::now_utc();
    for seed in [1, 2] {
        assert_eq!(
            auth::take_refresh(&db.pool, &hash(seed), now)
                .await
                .expect("take"),
            RefreshOutcome::Revoked,
            "session {seed} survived a password change"
        );
    }
}

/// Two requests racing to spend the same refresh token: exactly one may get
/// a rotation, and the other must be told it is a replay. If both won, a
/// stolen token would be indistinguishable from a retry on a flaky network.
#[tokio::test]
async fn two_requests_racing_for_one_token_produce_one_rotation() {
    let db = TestDb::new().await;
    let account = an_account(&db, "race@example.com").await;
    issue(&db, account, Uuid::new_v4(), 1).await;

    let now = OffsetDateTime::now_utc();
    let token = hash(1);
    let (a, b) = tokio::join!(
        auth::take_refresh(&db.pool, &token, now),
        auth::take_refresh(&db.pool, &token, now),
    );
    let outcomes = [a.expect("a"), b.expect("b")];
    let rotated = outcomes
        .iter()
        .filter(|o| matches!(o, RefreshOutcome::Rotated { .. }))
        .count();
    assert_eq!(rotated, 1, "both requests rotated: {outcomes:?}");
    assert!(
        outcomes
            .iter()
            .any(|o| matches!(o, RefreshOutcome::Replayed { .. })),
        "the loser was not told it was a replay: {outcomes:?}"
    );
}

// --- the one-time links ---------------------------------------------------

#[tokio::test]
async fn an_email_token_works_once_and_only_for_its_purpose() {
    let db = TestDb::new().await;
    let account = an_account(&db, "link@example.com").await;
    let expires = OffsetDateTime::now_utc() + Duration::hours(24);
    auth::store_email_token(&db.pool, account, "verify", &hash(1), expires)
        .await
        .expect("store");

    let now = OffsetDateTime::now_utc();
    assert_eq!(
        auth::take_email_token(&db.pool, "reset", &hash(1), now)
            .await
            .expect("take"),
        None,
        "a verification link was accepted as a password reset"
    );
    assert_eq!(
        auth::take_email_token(&db.pool, "verify", &hash(1), now)
            .await
            .expect("take"),
        Some(account)
    );
    assert_eq!(
        auth::take_email_token(&db.pool, "verify", &hash(1), now)
            .await
            .expect("take"),
        None,
        "the link worked a second time"
    );
}

#[tokio::test]
async fn an_expired_email_token_is_refused() {
    let db = TestDb::new().await;
    let account = an_account(&db, "old-link@example.com").await;
    auth::store_email_token(
        &db.pool,
        account,
        "reset",
        &hash(1),
        OffsetDateTime::now_utc() - Duration::minutes(1),
    )
    .await
    .expect("store");

    assert_eq!(
        auth::take_email_token(&db.pool, "reset", &hash(1), OffsetDateTime::now_utc())
            .await
            .expect("take"),
        None
    );
}

/// Asking for a second reset link must invalidate the first, or a link from
/// an email the person has already forgotten about stays live for a day.
#[tokio::test]
async fn a_new_reset_link_invalidates_the_previous_one() {
    let db = TestDb::new().await;
    let account = an_account(&db, "again@example.com").await;
    let expires = OffsetDateTime::now_utc() + Duration::hours(1);
    auth::store_email_token(&db.pool, account, "reset", &hash(1), expires)
        .await
        .expect("first");
    auth::store_email_token(&db.pool, account, "reset", &hash(2), expires)
        .await
        .expect("second");

    let now = OffsetDateTime::now_utc();
    assert_eq!(
        auth::take_email_token(&db.pool, "reset", &hash(1), now)
            .await
            .expect("take"),
        None,
        "the superseded link still works"
    );
    assert_eq!(
        auth::take_email_token(&db.pool, "reset", &hash(2), now)
            .await
            .expect("take"),
        Some(account)
    );
}

/// Tokens nobody can use any more are rubbish, and `refresh_token` is the one
/// table that grows with every request rather than with the garden.
#[tokio::test]
async fn expired_tokens_are_swept() {
    let db = TestDb::new().await;
    let account = an_account(&db, "sweep@example.com").await;
    let long_ago = OffsetDateTime::now_utc() - Duration::days(40);
    auth::store_refresh(&db.pool, account, Uuid::new_v4(), &hash(1), long_ago)
        .await
        .expect("store");
    issue(&db, account, Uuid::new_v4(), 2).await;
    auth::store_email_token(&db.pool, account, "verify", &hash(3), long_ago)
        .await
        .expect("store");

    let removed = auth::sweep_expired(&db.pool, OffsetDateTime::now_utc())
        .await
        .expect("sweep");
    assert_eq!(removed, 2, "the sweep removed {removed} rows");

    assert!(
        matches!(
            auth::take_refresh(&db.pool, &hash(2), OffsetDateTime::now_utc())
                .await
                .expect("take"),
            RefreshOutcome::Rotated { .. }
        ),
        "the sweep took a live token with it"
    );
}

/// Nothing about a session should be readable from a database dump.
#[tokio::test]
async fn no_token_is_stored_in_a_form_that_can_be_presented() {
    let db = TestDb::new().await;
    let account = an_account(&db, "dump@example.com").await;
    let secret = b"the-actual-token-the-client-holds";
    let digest = auth::digest(secret);
    auth::store_refresh(
        &db.pool,
        account,
        Uuid::new_v4(),
        &digest,
        OffsetDateTime::now_utc() + Duration::days(30),
    )
    .await
    .expect("store");

    let stored: Vec<Vec<u8>> = sqlx::query_scalar("select token_hash from refresh_token")
        .fetch_all(&db.pool)
        .await
        .expect("read");
    for row in stored {
        assert_ne!(
            row.as_slice(),
            secret.as_slice(),
            "the token itself is in the database"
        );
        assert_eq!(row.len(), 32, "the stored value is not a SHA-256");
    }
}
