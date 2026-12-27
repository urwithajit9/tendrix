//! `/v1/push-tokens` (P3-T10, CLD-005): which phones to notify.

use axum::extract::State;
use axum::http::StatusCode;
use axum::Json;
use tendrix_canopy_db::push;
use tendrix_wire as wire;

use crate::caller::Caller;
use crate::problem::Problem;
use crate::routes::AppState;
use crate::sites::failed;

/// `PUT /v1/push-tokens`. Safe to repeat; the app calls it on every start,
/// because both services replace a token without warning.
pub async fn register(
    State(state): State<AppState>,
    caller: Caller,
    Json(body): Json<wire::PushTokenRequest>,
) -> Result<StatusCode, Problem> {
    let platform = checked(&body)?;
    push::register(
        &state.pool,
        caller.account,
        platform,
        &body.token,
        state.now(),
    )
    .await
    .map_err(|e| failed("cannot register a phone", &e))?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /v1/push-tokens`, on signing out. Answers the same whether or not
/// the token was the caller's, so it cannot be used to ask who has one.
pub async fn unregister(
    State(state): State<AppState>,
    caller: Caller,
    Json(body): Json<wire::PushTokenRequest>,
) -> Result<StatusCode, Problem> {
    let platform = checked(&body)?;
    push::unregister(&state.pool, caller.account, platform, &body.token)
        .await
        .map_err(|e| failed("cannot forget a phone", &e))?;
    Ok(StatusCode::NO_CONTENT)
}

/// The platform's name in the database, if the token could be one of its.
///
/// Apple's goes into the path of a URL, so anything but hexadecimal could
/// address something other than a phone.
fn checked(body: &wire::PushTokenRequest) -> Result<&'static str, Problem> {
    let token = body.token.as_bytes();
    let (platform, valid) = match body.platform {
        wire::PushPlatform::Fcm => (
            "fcm",
            token.len() <= 1024 && token.iter().all(u8::is_ascii_graphic),
        ),
        wire::PushPlatform::Apns => (
            "apns",
            token.len() <= 200 && token.iter().all(u8::is_ascii_hexdigit),
        ),
    };
    if token.is_empty() || !valid {
        return Err(Problem::bad_request("that is not a push token"));
    }
    Ok(platform)
}
