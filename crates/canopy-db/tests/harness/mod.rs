//! A real PostgreSQL + TimescaleDB for each test.
//!
//! These tests do not mock the database. Almost everything P3-T02 is about —
//! hypertables, a continuous aggregate, retention jobs, `on delete cascade`
//! across a hypertable — is behaviour of the *server*, and a fake would be a
//! statement of what I believe TimescaleDB does. The hub's Vein tests take the
//! same line with a real broker (DEC-023), for the same reason.
//!
//! Each test gets its own database so nothing has to be ordered or cleaned up
//! between them; the container is disposable, so the databases are left behind.

#![allow(clippy::expect_used, clippy::panic, dead_code)]

use std::sync::atomic::{AtomicU32, Ordering};

use sqlx::postgres::PgPoolOptions;
use sqlx::{Executor, PgPool};

const MISSING: &str = "\
CANOPY_TEST_DATABASE_URL is not set, and these tests need a real
PostgreSQL with TimescaleDB — hypertables, continuous aggregates and
retention policies have no meaning without one, and a test that skipped
when the server was absent would prove nothing.

    eval \"$(./scripts/canopy-test-db.sh)\"
";

static NEXT: AtomicU32 = AtomicU32::new(0);

pub struct TestDb {
    pub pool: PgPool,
    pub name: String,
}

impl TestDb {
    /// A fresh database with every migration applied.
    pub async fn new() -> Self {
        let db = Self::empty().await;
        tendrix_canopy_db::migrate(&db.pool)
            .await
            .expect("the migrations apply to an empty database");
        db
    }

    /// A fresh database with nothing in it.
    pub async fn empty() -> Self {
        let base =
            std::env::var("CANOPY_TEST_DATABASE_URL").unwrap_or_else(|_| panic!("{MISSING}"));
        let (prefix, _) = base
            .rsplit_once('/')
            .expect("CANOPY_TEST_DATABASE_URL names a database");

        let name = format!(
            "canopy_t{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );

        let admin = PgPoolOptions::new()
            .max_connections(1)
            .connect(&base)
            .await
            .unwrap_or_else(|e| panic!("cannot reach {base}: {e}\n\n{MISSING}"));
        admin
            .execute(format!(r#"create database "{name}""#).as_str())
            .await
            .expect("create database");
        admin.close().await;

        let pool = PgPoolOptions::new()
            .max_connections(4)
            .connect(&format!("{prefix}/{name}"))
            .await
            .expect("connect to the new database");

        Self { pool, name }
    }
}
