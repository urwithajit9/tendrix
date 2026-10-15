//! Configuration from the environment (CLD-001).
//!
//! Compose passes everything in as environment variables, so this is where a
//! deployment is wrong in the way that is hardest to see: a missing variable
//! becomes an empty string, an empty string becomes a default, and the service
//! starts, reports healthy and talks to the wrong database.
//!
//! The rule here is that a required variable that is absent *or empty* stops
//! the process with its name in the message. `tests/compose.rs` checks the
//! other end — that `.env.example` and the compose file agree about what the
//! names are.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::collections::BTreeMap;

use tendrix_canopy_common::config::{Config, ConfigError};

fn vars(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn complete() -> BTreeMap<String, String> {
    vars(&[
        ("CANOPY_ADMIN_ADDR", "0.0.0.0:9100"),
        ("CANOPY_DATABASE_URL", "postgres://canopy@postgres/canopy"),
    ])
}

fn load(v: &BTreeMap<String, String>) -> Result<Config, ConfigError> {
    Config::from_vars("canopy-api", |k| v.get(k).cloned())
}

#[test]
fn a_complete_environment_loads() {
    let config = load(&complete()).expect("a complete environment");
    assert_eq!(config.service, "canopy-api");
    assert_eq!(config.admin_addr.port(), 9100);
    assert_eq!(config.database_url, "postgres://canopy@postgres/canopy");
}

#[test]
fn a_missing_variable_names_itself() {
    for missing in ["CANOPY_ADMIN_ADDR", "CANOPY_DATABASE_URL"] {
        let mut v = complete();
        v.remove(missing);
        let err = load(&v).expect_err("{missing} was not required");
        assert!(
            err.to_string().contains(missing),
            "the error for a missing {missing} was `{err}`, which does not name it"
        );
    }
}

/// `POSTGRES_PASSWORD=` in a `.env` file is the realistic mistake, and it is
/// worse than absence: Compose passes an empty string through happily.
#[test]
fn an_empty_variable_is_a_missing_variable() {
    for empty in ["CANOPY_ADMIN_ADDR", "CANOPY_DATABASE_URL"] {
        let mut v = complete();
        v.insert(empty.to_owned(), String::new());
        let err = load(&v).expect_err("an empty {empty} was accepted");
        assert!(
            err.to_string().contains(empty),
            "`{err}` does not name {empty}"
        );
    }
}

#[test]
fn an_unparseable_address_is_refused_with_its_value() {
    let mut v = complete();
    v.insert("CANOPY_ADMIN_ADDR".to_owned(), "nine thousand".to_owned());
    let err = load(&v).expect_err("`nine thousand` was accepted as an address");
    assert!(err.to_string().contains("CANOPY_ADMIN_ADDR"), "{err}");
    assert!(
        err.to_string().contains("nine thousand"),
        "the error does not say what the bad value was: {err}"
    );
}

/// The database URL carries a password. It must not reach a log line —
/// SEC-008 on the hub side, and the same rule applies here.
#[test]
fn the_debug_output_does_not_contain_the_database_password() {
    let mut v = complete();
    v.insert(
        "CANOPY_DATABASE_URL".to_owned(),
        "postgres://canopy:hunter2@postgres/canopy".to_owned(),
    );
    let config = load(&v).unwrap();
    let rendered = format!("{config:?}");
    assert!(
        !rendered.contains("hunter2"),
        "the password is in the Debug output, which is what ends up in a log \
         line the first time somebody debugs a connection failure: {rendered}"
    );
}
