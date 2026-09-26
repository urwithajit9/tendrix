//! # Terrarium — the Tendrix garden simulator
//!
//! Runs the real Cambium and Heartwood code against a virtual garden (soil
//! water balance, weather, plumbing, faults), side by side with a
//! conventional fixed irrigation timer. Used to test rules before they reach
//! real plants, and to catch regressions in CI.
//!
//! Terrarium is a development tool and never ships to devices, so it relaxes
//! a few of the workspace lints that exist for production code.
#![allow(
    clippy::indexing_slicing,
    clippy::expect_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

pub mod model;
pub mod run;
pub mod scenarios;
