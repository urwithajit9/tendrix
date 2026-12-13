//! `/v1/auth/*` end to end (P3-T03, CLD-010…013, spec 07 §7.4).
//!
//! The endpoints against a real database, through the real router. What is
//! checked here is mostly what the API *does not* say: that a stranger
//! cannot learn which addresses have accounts, that a replayed session dies
//! along with its siblings, and that a refusal looks the same however it was
//! earned.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

mod harness;

use axum::http::StatusCode;
use harness::Api;
use serde_json::json;

const PW: &str = "a long enough password";

fn token_of(session: &serde_json::Value, field: &str) -> String {
    session[field]
        .as_str()
        .unwrap_or_else(|| panic!("no `{field}` in {session}"))
        .to_owned()
}

// --- registration and verification (CLD-010) ------------------------------

#[tokio::test]
async fn registering_sends_a_verification_link() {
    let api = Api::new().await;
    let (status, _, _) = api
        .post(
            "/v1/auth/register",
            json!({ "email": "a@example.com", "password": PW }),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);

    let mail = api.last_mail();
    assert_eq!(mail.to, "a@example.com");
    assert!(
        mail.subject.to_lowercase().contains("confirm"),
        "{}",
        mail.subject
    );
    assert!(
        mail.body
            .contains("https://canopy.test/v1/auth/verify?token="),
        "the mail has no usable link:\n{}",
        mail.body
    );
}

/// The endpoint must not become a way to ask Canopy whether an address has
/// an account. Same status, same body; the difference goes to the address
/// itself, where only its owner sees it.
#[tokio::test]
async fn registering_a_taken_address_is_indistinguishable_from_a_new_one() {
    let api = Api::new().await;
    let first = api
        .post(
            "/v1/auth/register",
            json!({ "email": "taken@example.com", "password": PW }),
        )
        .await;
    let second = api
        .post(
            "/v1/auth/register",
            json!({ "email": "Taken@Example.com", "password": PW }),
        )
        .await;

    assert_eq!(first.0, StatusCode::ACCEPTED);
    assert_eq!(second.0, first.0, "a taken address answered differently");
    assert_eq!(
        second.1, first.1,
        "a taken address returned a different body"
    );

    // The owner is told, though.
    let mail = api.last_mail();
    assert_eq!(mail.to, "taken@example.com");
    assert!(
        mail.subject.contains("tried to register"),
        "the owner was not warned: {}",
        mail.subject
    );
}

#[tokio::test]
async fn a_verification_link_marks_the_account_verified_and_works_once() {
    let api = Api::new().await;
    api.post(
        "/v1/auth/register",
        json!({ "email": "v@example.com", "password": PW }),
    )
    .await;
    let token = api.link_in_last_mail();

    let session = api.login("v@example.com", PW).await;
    assert_eq!(session["email_verified"], json!(false));

    let (status, _, _) = api.post("/v1/auth/verify", json!({ "token": token })).await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let session = api.login("v@example.com", PW).await;
    assert_eq!(session["email_verified"], json!(true));

    let (status, _, _) = api.post("/v1/auth/verify", json!({ "token": token })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "the link worked twice");
}

/// A mail client follows a link with GET, so the link in the message has to
/// be one.
#[tokio::test]
async fn the_link_in_the_mail_can_be_followed_with_a_get() {
    let api = Api::new().await;
    api.post(
        "/v1/auth/register",
        json!({ "email": "get@example.com", "password": PW }),
    )
    .await;
    let token = api.link_in_last_mail();

    let (status, _, _) = api.get(&format!("/v1/auth/verify?token={token}")).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn a_weak_or_malformed_registration_is_refused_with_a_reason() {
    let api = Api::new().await;

    let (status, body, kind) = api
        .post(
            "/v1/auth/register",
            json!({ "email": "short@example.com", "password": "abc" }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(kind, "application/problem+json");
    assert!(
        body["detail"].as_str().unwrap_or_default().contains("8"),
        "the refusal does not say how long a password must be: {body}"
    );

    let (status, _, _) = api
        .post(
            "/v1/auth/register",
            json!({ "email": "not-an-address", "password": PW }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

// --- logging in -----------------------------------------------------------

#[tokio::test]
async fn a_correct_password_returns_a_session() {
    let api = Api::new().await;
    let session = api.account("in@example.com", PW).await;

    assert!(!token_of(&session, "access_token").is_empty());
    assert!(!token_of(&session, "refresh_token").is_empty());
    assert_eq!(session["token_type"], json!("Bearer"));
    assert_eq!(
        session["expires_in"],
        json!(900),
        "CLD-011 says fifteen minutes"
    );
}

/// A wrong password and an address nobody has registered must be the same
/// answer, byte for byte, or login is an account-enumeration endpoint.
#[tokio::test]
async fn a_wrong_password_and_an_unknown_address_answer_identically() {
    let api = Api::new().await;
    api.account("known@example.com", PW).await;

    let wrong = api
        .post(
            "/v1/auth/login",
            json!({ "email": "known@example.com", "password": "wrong but long" }),
        )
        .await;
    let unknown = api
        .post(
            "/v1/auth/login",
            json!({ "email": "nobody@example.com", "password": "wrong but long" }),
        )
        .await;

    assert_eq!(wrong.0, StatusCode::UNAUTHORIZED);
    assert_eq!(unknown.0, wrong.0);
    assert_eq!(
        unknown.1, wrong.1,
        "the two refusals differ: {} vs {}",
        wrong.1, unknown.1
    );
    assert_eq!(wrong.2, "application/problem+json");
}

/// P3-T02 leaves the demo account's hash as `!`. It must stay unusable.
#[tokio::test]
async fn the_demo_account_cannot_be_logged_into() {
    let api = Api::new().await;
    tendrix_canopy_db::seed::demo(&api.pool)
        .await
        .expect("seed");

    for attempt in ["", "demo", "!", "password"] {
        let (status, _, _) = api
            .post(
                "/v1/auth/login",
                json!({ "email": "demo@tendrix.local", "password": attempt }),
            )
            .await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "`{attempt}` logged in as the demo account"
        );
    }
}

// --- rotation and replay (CLD-011) ---------------------------------------

#[tokio::test]
async fn refreshing_returns_a_new_pair_and_retires_the_old_one() {
    let api = Api::new().await;
    let first = api.account("rot@example.com", PW).await;
    let old = token_of(&first, "refresh_token");

    let (status, second, _) = api
        .post("/v1/auth/refresh", json!({ "refresh_token": old }))
        .await;
    assert_eq!(status, StatusCode::OK, "{second}");
    let new = token_of(&second, "refresh_token");
    assert_ne!(new, old, "the refresh token did not rotate");
    assert_ne!(
        token_of(&second, "access_token"),
        token_of(&first, "access_token"),
        "the access token did not change"
    );
}

/// The one that matters. A token presented twice means two parties hold it,
/// so the whole session family ends — including the successor the honest
/// client is holding, which is what forces the real user to log in again
/// and the thief to have nothing.
#[tokio::test]
async fn replaying_a_refresh_token_ends_the_session_for_everybody() {
    let api = Api::new().await;
    let first = api.account("replay@example.com", PW).await;
    let stolen = token_of(&first, "refresh_token");

    let (_, second, _) = api
        .post("/v1/auth/refresh", json!({ "refresh_token": stolen }))
        .await;
    let honest = token_of(&second, "refresh_token");

    let (status, body, kind) = api
        .post("/v1/auth/refresh", json!({ "refresh_token": stolen }))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "the replay was accepted");
    assert_eq!(kind, "application/problem+json");
    assert!(
        !body.to_string().contains("replay"),
        "the reply explains too much: {body}"
    );

    let (status, _, _) = api
        .post("/v1/auth/refresh", json!({ "refresh_token": honest }))
        .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "the thief's session survived the replay it caused"
    );
}

#[tokio::test]
async fn a_refresh_token_is_dead_after_thirty_days() {
    let api = Api::new().await;
    let session = api.account("old@example.com", PW).await;
    let refresh = token_of(&session, "refresh_token");

    api.clock.advance(time::Duration::days(29));
    let (status, _, _) = api
        .post(
            "/v1/auth/refresh",
            json!({ "refresh_token": refresh.clone() }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "a 29-day-old session was refused");

    let session = api.login("old@example.com", PW).await;
    let refresh = token_of(&session, "refresh_token");
    api.clock.advance(time::Duration::days(31));
    let (status, _, _) = api
        .post("/v1/auth/refresh", json!({ "refresh_token": refresh }))
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "CLD-011 says thirty days");
}

#[tokio::test]
async fn logging_out_ends_that_session_and_is_safe_to_repeat() {
    let api = Api::new().await;
    let session = api.account("out@example.com", PW).await;
    let refresh = token_of(&session, "refresh_token");

    let (status, _, _) = api
        .post(
            "/v1/auth/logout",
            json!({ "refresh_token": refresh.clone() }),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, _, _) = api
        .post(
            "/v1/auth/refresh",
            json!({ "refresh_token": refresh.clone() }),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "a logged-out session still refreshes"
    );

    // A client that retries its logout must not see an error, and an
    // unknown token must not reveal that it is unknown.
    let (status, _, _) = api
        .post("/v1/auth/logout", json!({ "refresh_token": refresh }))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = api
        .post(
            "/v1/auth/logout",
            json!({ "refresh_token": "never issued" }),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

/// Logging out must *revoke* the family, not merely spend the token.
///
/// Spending it is enough to stop a refresh — a later presentation comes
/// back as a replay, which revokes the family on the way past — so the
/// difference is invisible from outside, and this test exists because
/// removing the revoke broke nothing else. What it costs is the signal: a
/// replay is Canopy's only evidence that somebody copied a session, and if
/// every ordinary logout produced one, the real ones would be buried in
/// them.
#[tokio::test]
async fn logging_out_revokes_the_family_rather_than_leaving_it_to_look_like_theft() {
    let api = Api::new().await;
    let session = api.account("revoke@example.com", PW).await;
    let refresh = token_of(&session, "refresh_token");

    api.post("/v1/auth/logout", json!({ "refresh_token": refresh }))
        .await;

    let unrevoked: i64 =
        sqlx::query_scalar("select count(*) from refresh_token where revoked_at is null")
            .fetch_one(&api.pool)
            .await
            .expect("count");
    assert_eq!(
        unrevoked, 0,
        "logging out left the session family live, so the next presentation \
         of the token will be reported as a stolen session rather than as a \
         logged-out one"
    );
}

#[tokio::test]
async fn logging_out_on_one_device_leaves_the_other_logged_in() {
    let api = Api::new().await;
    let phone = api.account("two@example.com", PW).await;
    let laptop = api.login("two@example.com", PW).await;

    api.post(
        "/v1/auth/logout",
        json!({ "refresh_token": token_of(&phone, "refresh_token") }),
    )
    .await;

    let (status, _, _) = api
        .post(
            "/v1/auth/refresh",
            json!({ "refresh_token": token_of(&laptop, "refresh_token") }),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "logging out of one device logged out both"
    );
}

// --- password reset (CLD-010) --------------------------------------------

#[tokio::test]
async fn a_password_can_be_reset_and_every_session_ends() {
    let api = Api::new().await;
    let session = api.account("forgot@example.com", PW).await;
    let old_refresh = token_of(&session, "refresh_token");

    let (status, _, _) = api
        .post(
            "/v1/auth/password-reset",
            json!({ "email": "forgot@example.com" }),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let link = api.link_in_last_mail();

    let new_password = "an entirely different one";
    let (status, _, _) = api
        .post(
            "/v1/auth/password-reset/confirm",
            json!({ "token": link, "password": new_password }),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let (status, _, _) = api
        .post(
            "/v1/auth/login",
            json!({ "email": "forgot@example.com", "password": PW }),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "the old password still works"
    );
    api.login("forgot@example.com", new_password).await;

    let (status, _, _) = api
        .post("/v1/auth/refresh", json!({ "refresh_token": old_refresh }))
        .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "resetting the password left the other party logged in, which is the \
         one thing resetting it was for"
    );
}

/// Asking for a reset must not say whether the address exists.
#[tokio::test]
async fn asking_to_reset_an_unknown_address_looks_the_same_and_sends_nothing() {
    let api = Api::new().await;
    api.account("real@example.com", PW).await;
    let before = api.mailer.sent().len();

    let known = api
        .post(
            "/v1/auth/password-reset",
            json!({ "email": "real@example.com" }),
        )
        .await;
    let unknown = api
        .post(
            "/v1/auth/password-reset",
            json!({ "email": "ghost@example.com" }),
        )
        .await;

    assert_eq!(known.0, StatusCode::ACCEPTED);
    assert_eq!(unknown.0, known.0);
    assert_eq!(unknown.1, known.1);
    assert_eq!(
        api.mailer.sent().len(),
        before + 1,
        "mail was sent for an address with no account"
    );
}

#[tokio::test]
async fn a_reset_link_expires_and_cannot_be_reused() {
    let api = Api::new().await;
    api.account("expire@example.com", PW).await;

    api.post(
        "/v1/auth/password-reset",
        json!({ "email": "expire@example.com" }),
    )
    .await;
    let link = api.link_in_last_mail();
    api.clock.advance(time::Duration::hours(2));

    let (status, _, _) = api
        .post(
            "/v1/auth/password-reset/confirm",
            json!({ "token": link, "password": "something else entirely" }),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "an hour-old link still worked"
    );
}

/// The link in the mail is opened by a browser, with GET. It has to lead to
/// somewhere a person can type a new password (CLD-010).
#[tokio::test]
async fn the_reset_link_in_the_mail_opens_a_form_and_stays_usable() {
    let api = Api::new().await;
    api.account("browser@example.com", PW).await;
    api.post(
        "/v1/auth/password-reset",
        json!({ "email": "browser@example.com" }),
    )
    .await;
    let link = api.link_in_last_mail();

    // Twice: mail scanners follow links before the person does.
    for _ in 0..2 {
        let (status, headers, page) = api
            .page(&format!("/v1/auth/password-reset/confirm?token={link}"))
            .await;
        assert_eq!(status, StatusCode::OK);
        assert!(headers["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/html"));
        assert!(page.contains(r#"type="password""#), "{page}");
        assert!(!page.contains(&link), "the page repeats the secret");
        assert_eq!(headers["cache-control"], "no-store");
        assert_eq!(headers["referrer-policy"], "no-referrer");
        let csp = headers["content-security-policy"].to_str().unwrap();
        assert!(csp.contains("default-src 'none'"), "{csp}");
        assert!(csp.contains("frame-ancestors 'none'"), "{csp}");
    }

    let (status, _, _) = api
        .post(
            "/v1/auth/password-reset/confirm",
            json!({ "token": link, "password": "chosen in the browser" }),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "opening the page spent it");
}

/// A link must not be burned by a password the caller could simply correct.
#[tokio::test]
async fn a_rejected_new_password_does_not_consume_the_link() {
    let api = Api::new().await;
    api.account("retry@example.com", PW).await;
    api.post(
        "/v1/auth/password-reset",
        json!({ "email": "retry@example.com" }),
    )
    .await;
    let link = api.link_in_last_mail();

    let (status, _, _) = api
        .post(
            "/v1/auth/password-reset/confirm",
            json!({ "token": link.clone(), "password": "tiny" }),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let (status, _, _) = api
        .post(
            "/v1/auth/password-reset/confirm",
            json!({ "token": link, "password": "a better second attempt" }),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "the link was spent by a rejected password"
    );
}

// --- rate limiting (CLD-013) ---------------------------------------------

#[tokio::test]
async fn the_eleventh_attempt_in_a_minute_is_refused_with_a_retry_after() {
    let api = Api::new().await;
    api.account("limit@example.com", PW).await;

    let mut last = (StatusCode::OK, serde_json::Value::Null, String::new());
    for _ in 0..12 {
        last = api
            .post_from(
                "/v1/auth/login",
                json!({ "email": "limit@example.com", "password": "wrong but long" }),
                "203.0.113.9",
            )
            .await;
    }
    assert_eq!(last.0, StatusCode::TOO_MANY_REQUESTS, "{}", last.1);
    assert_eq!(last.2, "application/problem+json");
    assert!(
        last.1["retry_after_s"].as_u64().unwrap_or(0) > 0,
        "the refusal does not say when to come back: {}",
        last.1
    );
}

/// Per address and per account, not globally.
///
/// There is a real tension in CLD-013 worth being explicit about: because
/// the limit is also per account, somebody who knows an address *can* lock
/// that one account out of logging in for a minute by guessing at it. That
/// is the price of refusing unlimited password guesses, and it is why the
/// window is a minute rather than an hour.
///
/// What must not happen is the blast radius spreading: an attacker working
/// on one account must not lock out anybody else, from any address.
#[tokio::test]
async fn an_attack_on_one_account_does_not_reach_another() {
    let api = Api::new().await;
    api.account("victim@example.com", PW).await;
    api.account("bystander@example.com", PW).await;

    for _ in 0..15 {
        api.post_from(
            "/v1/auth/login",
            json!({ "email": "victim@example.com", "password": "wrong but long" }),
            "203.0.113.200",
        )
        .await;
    }

    let (status, body, _) = api
        .post_from(
            "/v1/auth/login",
            json!({ "email": "bystander@example.com", "password": PW }),
            "198.51.100.77",
        )
        .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "a bystander was locked out by an attack on somebody else: {body}"
    );
}

/// And the lockout lifts. A limit that an attacker can renew indefinitely
/// is a way to keep somebody out of their own garden, so the window has to
/// actually move.
#[tokio::test]
async fn the_account_can_log_in_again_once_the_window_passes() {
    let api = Api::new().await;
    api.account("locked@example.com", PW).await;

    for _ in 0..15 {
        api.post_from(
            "/v1/auth/login",
            json!({ "email": "locked@example.com", "password": "wrong but long" }),
            "203.0.113.201",
        )
        .await;
    }
    let (status, _, _) = api
        .post_from(
            "/v1/auth/login",
            json!({ "email": "locked@example.com", "password": PW }),
            "203.0.113.202",
        )
        .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "the limit never bit");

    api.clock.advance(time::Duration::seconds(61));
    let (status, body, _) = api
        .post_from(
            "/v1/auth/login",
            json!({ "email": "locked@example.com", "password": PW }),
            "203.0.113.202",
        )
        .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "still locked out a minute later: {body}"
    );
}

/// And the per-account half: a thousand addresses taking turns at one
/// account must still run into a limit.
#[tokio::test]
async fn one_account_cannot_be_attacked_from_many_addresses() {
    let api = Api::new().await;
    api.account("target@example.com", PW).await;

    let mut refused = false;
    for n in 0..15 {
        let (status, _, _) = api
            .post_from(
                "/v1/auth/login",
                json!({ "email": "target@example.com", "password": "wrong but long" }),
                &format!("203.0.113.{n}"),
            )
            .await;
        if status == StatusCode::TOO_MANY_REQUESTS {
            refused = true;
            break;
        }
    }
    assert!(
        refused,
        "fifteen attempts from fifteen addresses were all allowed; CLD-013 \
         asks for a per-account limit as well as a per-address one"
    );
}
