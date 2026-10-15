//! What `canopy-api` needs beyond what every service needs.
//!
//! Same shape as `canopy_common::Config`, and testable the same way: the
//! lookup is a parameter, so a test does not have to set a process-wide
//! environment variable and race every other test in the binary.

use std::net::SocketAddr;

use tendrix_canopy_common::config::Secret;

use crate::token::{KeyError, SigningKey};

#[derive(Debug, Clone)]
pub struct ApiConfig {
    /// Where the device CA lives (CLD-002). Shared read-only with EMQX.
    pub ca_dir: std::path::PathBuf,
    /// The names devices will reach the MQTT listener at, for the server
    /// certificate's subject alternative names.
    pub mqtt_hosts: Vec<String>,
    /// Where the REST API listens. Caddy proxies to this; it is not
    /// published to the host.
    pub listen: SocketAddr,
    /// The address people reach Canopy at, for the links in emails.
    pub public_url: String,
    pub signing_key: SigningKey,
    /// `None` means log the mail instead of sending it (development).
    pub smtp_url: Option<Secret>,
    pub mail_from: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ApiConfigError {
    #[error("{0} is not set (or is empty); see infra/canopy/.env.example")]
    Missing(&'static str),
    #[error("{var} is not a valid {what}: {value}")]
    Invalid {
        var: &'static str,
        what: &'static str,
        value: String,
    },
    #[error(transparent)]
    Key(#[from] KeyError),
}

impl ApiConfig {
    /// # Errors
    /// If a variable is missing, empty or unusable.
    pub fn from_env() -> Result<Self, ApiConfigError> {
        Self::from_vars(|k| std::env::var(k).ok())
    }

    /// # Errors
    /// If a variable is missing, empty or unusable.
    pub fn from_vars<F>(lookup: F) -> Result<Self, ApiConfigError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let required = |name: &'static str| -> Result<String, ApiConfigError> {
            lookup(name)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
                .ok_or(ApiConfigError::Missing(name))
        };

        let raw_listen = required("CANOPY_API_ADDR")?;
        let listen = raw_listen.parse().map_err(|_| ApiConfigError::Invalid {
            var: "CANOPY_API_ADDR",
            what: "socket address",
            value: raw_listen,
        })?;

        let signing_key = SigningKey::from_hex(&required("CANOPY_JWT_SIGNING_KEY")?)?;

        // The only optional one. Empty means "log it", which is right for a
        // laptop and wrong for a VPS — `canopy-api` says which it chose.
        let smtp_url = lookup("CANOPY_SMTP_URL")
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
            .map(Secret::new);

        Ok(Self {
            ca_dir: std::path::PathBuf::from(required("CANOPY_CA_DIR")?),
            mqtt_hosts: required("CANOPY_MQTT_HOSTS")?
                .split(',')
                .map(|h| h.trim().to_owned())
                .filter(|h| !h.is_empty())
                .collect(),
            listen,
            public_url: required("CANOPY_SITE_ADDRESS")?
                .trim_end_matches('/')
                .to_owned(),
            signing_key,
            smtp_url,
            mail_from: required("CANOPY_MAIL_FROM")?,
        })
    }
}
