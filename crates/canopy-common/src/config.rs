//! Configuration from the environment (CLD-001).
//!
//! Compose has exactly one way to configure a container, so this is it. The
//! only interesting decision is what happens when a variable is wrong, and
//! the answer is: the process refuses to start and says which one. A service
//! that falls back to a default database is a service that reports healthy
//! while writing nowhere.

use std::fmt;
use std::net::SocketAddr;

/// A value that must not be logged.
///
/// `CANOPY_DATABASE_URL` contains the database password. The first time
/// somebody debugs a connection failure they will print the config, and
/// without this that password is in the journal forever (SEC-008 on the hub
/// side; the same rule applies in the cloud). Reading it has to be a
/// deliberate `.expose()`.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The value itself. Call this where it is used, never where it is logged.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

impl PartialEq<&str> for Secret {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

/// What every Canopy service needs before it can do anything.
#[derive(Clone, Debug)]
pub struct Config {
    /// Which service this is, for logs and for `canopy_build_info`.
    pub service: &'static str,
    /// Where `/healthz` and `/metrics` are served (CLD-006).
    pub admin_addr: SocketAddr,
    /// PostgreSQL connection string, password included.
    pub database_url: Secret,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("{0} is not set (or is empty); see infra/canopy/.env.example")]
    Missing(&'static str),
    #[error("{var} is not a valid {what}: {value}")]
    Invalid {
        var: &'static str,
        what: &'static str,
        value: String,
    },
}

impl Config {
    /// Read the process environment.
    ///
    /// # Errors
    /// If a variable is missing, empty or unparseable.
    pub fn from_env(service: &'static str) -> Result<Self, ConfigError> {
        Self::from_vars(service, |k| std::env::var(k).ok())
    }

    /// The same, from any source of variables.
    ///
    /// Taking the lookup as an argument is what makes this testable without
    /// `set_var`, which is process-wide and races every other test in the
    /// binary.
    ///
    /// # Errors
    /// If a variable is missing, empty or unparseable.
    pub fn from_vars<F>(service: &'static str, lookup: F) -> Result<Self, ConfigError>
    where
        F: Fn(&str) -> Option<String>,
    {
        // An empty string is Compose's way of saying "not set": an undeclared
        // `${VAR}` and a `VAR=` line in `.env` both arrive this way, and
        // treating them as a value is how a service binds to nothing.
        let required = |name: &'static str| -> Result<String, ConfigError> {
            lookup(name)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
                .ok_or(ConfigError::Missing(name))
        };

        let raw_addr = required("CANOPY_ADMIN_ADDR")?;
        let admin_addr = raw_addr.parse().map_err(|_| ConfigError::Invalid {
            var: "CANOPY_ADMIN_ADDR",
            what: "socket address",
            value: raw_addr,
        })?;

        Ok(Self {
            service,
            admin_addr,
            database_url: Secret(required("CANOPY_DATABASE_URL")?),
        })
    }
}
