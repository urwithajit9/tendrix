//! # cambium-svc — the rules engine as a process
//!
//! Wraps the pure `tendrix-cambium` library in what a running service needs:
//! zones and approvals on disk, notifications shaped by quiet hours, and a tick
//! that is both periodic and reading-driven.
//!
//! * [`quiet`] — HUB-025's quiet hours. Pure, so a whole night is a fast test.
//! * [`store`] — `cambium.db`: zones, state and approvals (HUB-026).

pub mod commands;
pub mod quiet;
pub mod service;
pub mod store;

pub use commands::SiteCommand;
pub use quiet::{Delivery, NotificationQueue, QuietHours};
pub use service::Service;
pub use store::{Store, StoreError};
