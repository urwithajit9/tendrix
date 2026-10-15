//! The demo site (CLD-008), and starting against a database.
//!
//! `make canopy-dev` is supposed to give somebody a working Canopy with
//! something in it. A seed that only works on an empty database is a seed
//! that works once, so the interesting property is that running it again is
//! harmless — which is also what makes it safe to put in a Makefile target
//! people run all day.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

mod harness;

use harness::TestDb;
use std::time::Duration;
use uuid::Uuid;

#[tokio::test]
async fn the_demo_seed_creates_a_site_with_something_in_it() {
    let db = TestDb::new().await;
    let site = tendrix_canopy_db::seed::demo(&db.pool).await.expect("seed");

    let counts = |table: &'static str| {
        let pool = db.pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>(&format!(
                "select count(*) from {table} where site_id = $1"
            ))
            .bind(site)
            .fetch_one(&pool)
            .await
            .unwrap_or_else(|e| panic!("count {table}: {e}"))
        }
    };

    assert!(
        counts("zone").await >= 2,
        "a demo with one zone shows nothing"
    );
    assert!(counts("device").await >= 2, "no devices");
    assert!(
        counts("reading").await > 100,
        "a chart needs more than a handful of points"
    );
    assert!(
        counts("event").await >= 1,
        "no events, so no history to look at"
    );
}

/// `make canopy-dev` runs this every time. Twice must mean the same thing as
/// once, or a developer's demo site multiplies every morning.
#[tokio::test]
async fn seeding_twice_leaves_one_site() {
    let db = TestDb::new().await;
    let first = tendrix_canopy_db::seed::demo(&db.pool).await.expect("seed");
    let second = tendrix_canopy_db::seed::demo(&db.pool)
        .await
        .expect("seed again");
    assert_eq!(first, second, "the second seed made a different site");

    let sites: i64 = sqlx::query_scalar("select count(*) from site")
        .fetch_one(&db.pool)
        .await
        .expect("count");
    assert_eq!(sites, 1, "seeding twice made {sites} sites");

    let accounts: i64 = sqlx::query_scalar("select count(*) from account")
        .fetch_one(&db.pool)
        .await
        .expect("count");
    assert_eq!(accounts, 1, "seeding twice made {accounts} accounts");
}

/// The seeded readings have to reach the hourly aggregate, because that is
/// what the app draws. This is the one test that exercises the whole path
/// the schema exists for.
#[tokio::test]
async fn the_seeded_readings_roll_up_into_the_hourly_aggregate() {
    let db = TestDb::new().await;
    let site = tendrix_canopy_db::seed::demo(&db.pool).await.expect("seed");

    let buckets: i64 = sqlx::query_scalar("select count(*) from reading_hourly where site_id = $1")
        .bind(site)
        .fetch_one(&db.pool)
        .await
        .expect("count buckets");
    assert!(
        buckets > 20,
        "the demo readings produced {buckets} hourly rows"
    );
}

/// A demo account with a password somebody could guess is how a convenience
/// becomes a way in. The seed leaves it unusable; P3-T03 is what makes any
/// account loggable-into at all.
#[tokio::test]
async fn the_demo_account_cannot_be_logged_into() {
    let db = TestDb::new().await;
    tendrix_canopy_db::seed::demo(&db.pool).await.expect("seed");

    let hash: String = sqlx::query_scalar("select password_hash from account")
        .fetch_one(&db.pool)
        .await
        .expect("hash");
    assert!(
        !hash.starts_with('$'),
        "the demo account has what looks like a real password hash: {hash}"
    );
}

// --- starting against a database ------------------------------------------

/// `canopy-api` migrates on start (CLD-007); the other two must not begin
/// reading tables that are not there yet. Waiting beats a crash loop that
/// reads like a code fault.
#[tokio::test]
async fn waiting_for_the_schema_gives_up_when_there_is_none() {
    let db = TestDb::empty().await;
    let waited = tendrix_canopy_db::wait_for_schema(&db.pool, Duration::from_millis(600)).await;
    assert!(
        waited.is_err(),
        "an unmigrated database was reported as ready"
    );
}

#[tokio::test]
async fn waiting_for_the_schema_returns_once_it_is_there() {
    let db = TestDb::new().await;
    tendrix_canopy_db::wait_for_schema(&db.pool, Duration::from_secs(5))
        .await
        .expect("a migrated database was not reported as ready");
}

/// What the container healthcheck will ask. It has to be able to say no.
#[tokio::test]
async fn the_database_ping_fails_once_the_pool_is_closed() {
    let db = TestDb::new().await;
    tendrix_canopy_db::ping(&db.pool)
        .await
        .expect("a live pool");

    db.pool.close().await;
    assert!(
        tendrix_canopy_db::ping(&db.pool).await.is_err(),
        "a closed pool reported itself healthy"
    );
}

/// The demo site's id is fixed so that documentation, the Console's dev
/// bookmarks and these tests can all name it.
#[tokio::test]
async fn the_demo_site_has_a_stable_id() {
    let db = TestDb::new().await;
    let site = tendrix_canopy_db::seed::demo(&db.pool).await.expect("seed");
    assert_eq!(site, tendrix_canopy_db::seed::DEMO_SITE_ID);
    assert_ne!(site, Uuid::nil());
}
