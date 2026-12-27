//! Canopy's REST API (spec 07 §7.4).
//!
//! The router and its state are here rather than in `main.rs`, so the
//! contract tests can drive the whole API in-process without a socket or a
//! certificate — the same split `tendrix-hub-api` uses on the hub side.
//!
//! At P3-T03 the API is `/v1/auth/*`: accounts, sessions, and the two links
//! sent by email. Everything else in §7.4 is P3-T06.

pub mod ca;
pub mod caller;
pub mod castore;
pub mod commands;
pub mod config;
pub mod enrol;
pub mod history;
pub mod mail;
pub mod openapi;
pub mod password;
pub mod problem;
pub mod push;
pub mod ratelimit;
pub mod reset_page;
pub mod routes;
pub mod sites;
pub mod token;

pub use config::ApiConfig;
pub use routes::{router, AppState};
