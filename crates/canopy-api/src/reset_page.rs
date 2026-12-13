//! The page behind the link in a password-reset mail (CLD-010).
//!
//! A browser follows the link with GET, and the API takes the new password
//! as a JSON POST to the same address, so something has to stand between the
//! two. The page is the same for every link: the script reads the token from
//! the address bar, so the secret is never written into HTML, and opening
//! the page does not spend the link (mail scanners open links too).

use axum::http::header;
use axum::response::IntoResponse;
use base64::Engine as _;
use sha2::{Digest as _, Sha256};

const SCRIPT: &str = include_str!("reset_page/form.js");
const BODY: &str = include_str!("reset_page/form.html");

pub async fn show() -> impl IntoResponse {
    // Naming the script by its hash lets this one run and nothing else.
    let hash = base64::engine::general_purpose::STANDARD.encode(Sha256::digest(SCRIPT));
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8".to_owned()),
            (header::CACHE_CONTROL, "no-store".to_owned()),
            // The address holds the secret; it must not travel as a referrer.
            (header::REFERRER_POLICY, "no-referrer".to_owned()),
            (
                header::CONTENT_SECURITY_POLICY,
                format!(
                    "default-src 'none'; connect-src 'self'; style-src 'unsafe-inline'; \
                     script-src 'sha256-{hash}'; base-uri 'none'; form-action 'none'; \
                     frame-ancestors 'none'"
                ),
            ),
        ],
        format!("{BODY}<script>{SCRIPT}</script>\n"),
    )
}
