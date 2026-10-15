//! RFC 9457 problem details (spec 07 §7.4).
//!
//! One response shape for every failure, so a client has one thing to parse.
//! `type` is a URN rather than a URL: there is no documentation page to
//! serve yet, and a link that 404s is worse than an identifier that is
//! honestly just an identifier.
//!
//! What a problem must never do is explain more than the caller is entitled
//! to know. "That address already has an account" on registration and "no
//! such account" on login both hand over a list of who has one, so the auth
//! endpoints deliberately answer the same way whether or not the account
//! exists — see `routes`.

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct Problem {
    /// `urn:tendrix:canopy:<slug>`
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub status: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "retry_after_s")]
    pub retry_after_s: Option<u64>,
}

impl Problem {
    #[must_use]
    pub fn new(status: StatusCode, slug: &str, title: &str) -> Self {
        Self {
            kind: format!("urn:tendrix:canopy:{slug}"),
            title: title.to_owned(),
            status: status.as_u16(),
            detail: None,
            retry_after_s: None,
        }
    }

    #[must_use]
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    #[must_use]
    pub fn retry_after(mut self, seconds: u64) -> Self {
        self.retry_after_s = Some(seconds);
        self
    }

    #[must_use]
    pub fn bad_request(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad-request", "Bad request").with_detail(detail)
    }

    /// The one answer every failed credential gets, whatever was actually
    /// wrong with it.
    #[must_use]
    pub fn invalid_credentials() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "invalid-credentials",
            "Those credentials are not valid",
        )
    }

    #[must_use]
    pub fn rate_limited(seconds: u64) -> Self {
        Self::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate-limited",
            "Too many attempts",
        )
        .retry_after(seconds)
    }

    #[must_use]
    pub fn internal() -> Self {
        // Deliberately says nothing: the cause is in the log, where only an
        // operator can read it.
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "Something went wrong",
        )
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        let status = StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let retry_after = self.retry_after_s;
        let body = serde_json::to_vec(&self).unwrap_or_else(|_| b"{}".to_vec());

        let mut response = (status, body).into_response();
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/problem+json"),
        );
        if let Some(seconds) = retry_after {
            if let Ok(value) = HeaderValue::from_str(&seconds.to_string()) {
                response.headers_mut().insert(header::RETRY_AFTER, value);
            }
        }
        response
    }
}
