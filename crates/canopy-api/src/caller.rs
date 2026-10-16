//! Who is calling, and what they may do here (spec 07 §7.4).
//!
//! Two extractors. [`Caller`] turns a bearer token into an account, and
//! [`SiteRole`] turns an account plus a site into what that account may do
//! there.
//!
//! The one decision worth stating: an account with no part in a site is
//! told **404**, not 403. A 403 confirms the site exists, and site
//! identifiers appear in links people share; CLD-015 says no auth endpoint
//! reveals who has an account, and the same reasoning applies to who has a
//! garden.

use std::collections::HashMap;

use axum::extract::{FromRef, FromRequestParts, Path};
use axum::http::request::Parts;
use axum::http::StatusCode;
use tendrix_canopy_db::auth;
use uuid::Uuid;

use crate::problem::Problem;
use crate::routes::AppState;

/// An authenticated account.
#[derive(Debug, Clone, Copy)]
pub struct Caller {
    pub account: Uuid,
    pub email_verified: bool,
}

impl<S> FromRequestParts<S> for Caller
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let state = AppState::from_ref(state);

        let token = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .ok_or_else(unauthenticated)?;

        let claims = state
            .config
            .signing_key
            .verify(token, state.now())
            .map_err(|_| unauthenticated())?;

        Ok(Self {
            account: claims.account().ok_or_else(unauthenticated)?,
            email_verified: claims.email_verified,
        })
    }
}

fn unauthenticated() -> Problem {
    Problem::new(
        StatusCode::UNAUTHORIZED,
        "unauthenticated",
        "This needs a bearer token",
    )
}

/// What the caller may do at the site named in the path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Owner,
    Member,
    Guest,
}

impl Role {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "owner" => Some(Self::Owner),
            "member" => Some(Self::Member),
            "guest" => Some(Self::Guest),
            _ => None,
        }
    }
}

/// The caller's role at `{id}`, extracted from the path.
#[derive(Debug, Clone, Copy)]
pub struct SiteRole {
    pub caller: Caller,
    pub site: Uuid,
    pub role: Role,
}

impl SiteRole {
    /// # Errors
    /// 403 unless the caller is the owner. A site they cannot see at all
    /// is already a 404 by the time this runs, so there is nothing left to
    /// conceal: the caller knows the site exists because they are in it.
    pub fn require_owner(self) -> Result<Self, Problem> {
        self.require(
            Role::Owner == self.role,
            "Only the owner of this site may do that",
        )
    }

    /// Member or owner. Spec 07 §7.4's "member+": the things a neighbour
    /// with a key should not do — changing how a zone decides to water,
    /// clearing a safety lockout.
    ///
    /// # Errors
    /// 403 for a guest.
    pub fn require_member(self) -> Result<Self, Problem> {
        self.require(
            matches!(self.role, Role::Owner | Role::Member),
            "A guest may not do that",
        )
    }

    fn require(self, ok: bool, why: &str) -> Result<Self, Problem> {
        if ok {
            Ok(self)
        } else {
            Err(Problem::new(StatusCode::FORBIDDEN, "not-allowed", why))
        }
    }
}

impl<S> FromRequestParts<S> for SiteRole
where
    AppState: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = Problem;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let caller = Caller::from_request_parts(parts, state).await?;
        let app = AppState::from_ref(state);

        // By name, not by position: half these routes are
        // `/sites/{id}/zones/{zid}` and extracting a bare `Path<Uuid>`
        // from a two-parameter path fails with a 400 that looks like a
        // malformed request rather than a bug here.
        let Path(params) = Path::<HashMap<String, String>>::from_request_parts(parts, state)
            .await
            .map_err(|_| Problem::bad_request("that is not a site identifier"))?;
        let site: Uuid = params
            .get("id")
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| Problem::bad_request("that is not a site identifier"))?;

        let role = auth::role_at_site(&app.pool, caller.account, site, app.now())
            .await
            .map_err(|e| {
                tracing::error!(error = %e, "cannot read a site membership");
                Problem::internal()
            })?
            .and_then(|r| Role::parse(&r))
            .ok_or_else(no_such_site)?;

        Ok(Self { caller, site, role })
    }
}

fn no_such_site() -> Problem {
    Problem::new(StatusCode::NOT_FOUND, "no-such-site", "No such site")
}
