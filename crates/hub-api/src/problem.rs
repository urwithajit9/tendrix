//! RFC 9457 problem details.
//!
//! The app shows `detail` to the person, so every error carries one that says
//! what to change — "duration_s must be 60–900 seconds", not "bad request".
//! Canopy returns the same shape (spec 07 §7.4), which is the point: a client
//! that can read one hub's errors can read the cloud's.
//!
//! What is deliberately *not* in a problem: anything a stranger could learn
//! from. An unauthenticated caller gets the same body whatever they asked for.

use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

/// The media type RFC 9457 defines. Not `application/json`: a client that
/// distinguishes them can route errors without inspecting the body.
pub const PROBLEM_JSON: &str = "application/problem+json";

/// The wire shape. `type` is a URN rather than a URL — the hub is offline as
/// often as not, so a dereferenceable link would be a promise it cannot keep.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, utoipa::ToSchema)]
pub struct Problem {
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub status: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Problem {
    #[must_use]
    pub fn new(status: StatusCode, kind: &str, title: &str, detail: Option<String>) -> Self {
        Self {
            kind: format!("urn:tendrix:error:{kind}"),
            title: title.to_owned(),
            status: status.as_u16(),
            detail,
        }
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let body = serde_json::to_string(&self).unwrap_or_else(|_| {
            // Serializing four owned strings cannot fail, but a panic in an
            // error path is the worst possible place for one.
            r#"{"type":"urn:tendrix:error:internal","title":"Internal error","status":500}"#
                .to_owned()
        });
        (status, [(header::CONTENT_TYPE, PROBLEM_JSON)], body).into_response()
    }
}

/// Everything a handler may fail with.
#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    /// No token, a malformed header, or a token that is not current.
    ///
    /// Carries no detail on purpose: telling an unauthenticated caller *why*
    /// their token was refused helps them more than it helps the owner.
    #[error("unauthorized")]
    Unauthorized,
    #[error("{0} not found")]
    NotFound(String),
    #[error("{0}")]
    BadRequest(String),
    /// A safety rule said no. 409 rather than 400: the request was well formed,
    /// the garden's state refused it.
    #[error("{0}")]
    Conflict(String),
    /// Something inside the hub broke. The person sees a generic message; the
    /// cause goes to the log.
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl ApiError {
    pub(crate) fn bad_request(detail: impl Into<String>) -> Self {
        Self::BadRequest(detail.into())
    }

    pub(crate) fn not_found(what: impl Into<String>) -> Self {
        Self::NotFound(what.into())
    }
}

impl From<tendrix_cambium_svc::StoreError> for ApiError {
    fn from(e: tendrix_cambium_svc::StoreError) -> Self {
        Self::Internal(anyhow::Error::new(e))
    }
}

impl From<tendrix_rings::RingsError> for ApiError {
    fn from(e: tendrix_rings::RingsError) -> Self {
        Self::Internal(anyhow::Error::new(e))
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let problem = match self {
            Self::Unauthorized => Problem::new(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Unauthorized",
                None,
            ),
            Self::NotFound(what) => Problem::new(
                StatusCode::NOT_FOUND,
                "not-found",
                "Not found",
                Some(format!("no such {what}")),
            ),
            Self::BadRequest(detail) => Problem::new(
                StatusCode::BAD_REQUEST,
                "bad-request",
                "Bad request",
                Some(detail),
            ),
            Self::Conflict(detail) => {
                Problem::new(StatusCode::CONFLICT, "conflict", "Refused", Some(detail))
            }
            Self::Internal(e) => {
                tracing::error!(error = ?e, "api handler failed");
                Problem::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal",
                    "Internal error",
                    None,
                )
            }
        };
        problem.into_response()
    }
}
