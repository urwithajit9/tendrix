//! Driving a command-key rotation to its end (P6-T09, CLD-003).
//!
//! The rotation is a command like any other — a row, signed and sent by
//! the downlink, closed out by the hub's `CommandOutcome`. What this pins
//! down is when Canopy *switches*: only once the hub has said it moved, or
//! has shown it already has. Switching early is every command in between
//! refused; never switching is a rotation that never finishes.
//!
//! Needs a real PostgreSQL, like the rest of Canopy's database tests.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::sync::atomic::{AtomicU32, Ordering};

use sqlx::postgres::PgPoolOptions;
use sqlx::{Executor, PgPool};
use tendrix_canopy_common::sitekeys::SiteKeys;
use tendrix_canopy_db::api;
use tendrix_canopy_workers::rotation::{self, RESEND_AFTER};
use time::OffsetDateTime;
use uuid::Uuid;

const MISSING: &str = "\
CANOPY_TEST_DATABASE_URL is not set, and these tests need a real
PostgreSQL with TimescaleDB.

    eval \"$(./scripts/canopy-test-db.sh)\"
";

const GLOBAL: &str = "4242424242424242424242424242424242424242424242424242424242424242";

static NEXT: AtomicU32 = AtomicU32::new(0);

async fn database() -> PgPool {
    let base = std::env::var("CANOPY_TEST_DATABASE_URL").unwrap_or_else(|_| panic!("{MISSING}"));
    let (prefix, _) = base.rsplit_once('/').expect("a database in the URL");
    let name = format!(
        "canopy_rot_t{}_{}",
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
        .expect("connect");
    tendrix_canopy_db::migrate(&pool).await.expect("migrate");
    pool
}

async fn site(pool: &PgPool) -> Uuid {
    sqlx::query_scalar(
        "insert into site (name, lat, lon, tz, topology)
         values ('rotating', 0, 0, 'UTC', 'hub') returning id",
    )
    .fetch_one(pool)
    .await
    .expect("site")
}

struct Fixture {
    _dir: tempfile::TempDir,
    keys: SiteKeys,
    pool: PgPool,
    site: Uuid,
}

/// A site with its own key and a rotation begun.
async fn rotating() -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("command.key"), GLOBAL).expect("global");
    let keys = SiteKeys::new(dir.path());
    let pool = database().await;
    let site = site(&pool).await;
    keys.create(site).expect("create");
    keys.begin_rotation(site).expect("begin");
    Fixture {
        _dir: dir,
        keys,
        pool,
        site,
    }
}

impl Fixture {
    fn current(&self) -> String {
        self.keys
            .current(self.site)
            .expect("current")
            .public_key_hex()
    }
    fn next(&self) -> Option<String> {
        self.keys
            .next(self.site)
            .expect("next")
            .map(|s| s.public_key_hex())
    }
    async fn advance(&self, now: OffsetDateTime) {
        rotation::advance(&self.pool, &self.keys, now)
            .await
            .expect("advance");
    }
    fn command(&self) -> Uuid {
        self.keys
            .rotation_command(self.site)
            .expect("a rotation command is in flight")
    }
    async fn outcome(&self, ok: bool, reason: Option<&str>, now: OffsetDateTime) {
        assert!(
            api::record_outcome(&self.pool, self.site, self.command(), ok, reason, now)
                .await
                .expect("record")
        );
    }
}

/// The first pass turns the pending key into a command for the downlink to
/// sign and send, naming the next key — and does not switch.
#[tokio::test]
async fn a_rotation_becomes_a_command_naming_the_next_key() {
    let f = rotating().await;
    let before = f.current();
    let now = OffsetDateTime::now_utc();
    f.advance(now).await;

    let pending = api::pending_commands(&f.pool, 10).await.expect("pending");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].site_id, f.site);
    assert_eq!(
        pending[0].body,
        rotation::body(&f.keys.next(f.site).unwrap().unwrap())
    );
    assert_eq!(pending[0].id, f.command());
    assert_eq!(f.current(), before, "Canopy switched before the hub did");

    // A second pass with nothing new does not issue a second command.
    f.advance(now).await;
    assert_eq!(
        api::pending_commands(&f.pool, 10)
            .await
            .expect("pending")
            .len(),
        1
    );
}

#[tokio::test]
async fn the_hub_saying_it_moved_finishes_the_rotation() {
    let f = rotating().await;
    let next = f.next().expect("next");
    let now = OffsetDateTime::now_utc();
    f.advance(now).await;
    f.outcome(true, None, now).await;
    f.advance(now).await;

    assert_eq!(f.current(), next);
    assert!(f.next().is_none());
    assert!(f.keys.rotation_command(f.site).is_none());
}

/// The hub moved but its answer was lost, so the rotation was sent again —
/// signed with the old key, which the hub now refuses. That refusal is
/// itself the evidence the hub has moved; without this, a lost
/// acknowledgement would strand the hub on a key Canopy never switches to.
#[tokio::test]
async fn a_hub_that_already_moved_finishes_the_rotation_too() {
    let f = rotating().await;
    let next = f.next().expect("next");
    let now = OffsetDateTime::now_utc();
    f.advance(now).await;
    f.outcome(false, Some("signature"), now).await;
    f.advance(now).await;
    assert_eq!(f.current(), next);
}

/// Any other refusal — an older Pollen that does not know the target, a
/// malformed key — means the hub is still on the current key. Canopy keeps
/// it, and the rotation is dropped rather than retried every second.
#[tokio::test]
async fn a_hub_that_refuses_the_rotation_keeps_the_current_key() {
    for reason in ["unknown_target", "malformed"] {
        let f = rotating().await;
        let before = f.current();
        let now = OffsetDateTime::now_utc();
        f.advance(now).await;
        f.outcome(false, Some(reason), now).await;
        f.advance(now).await;
        assert_eq!(f.current(), before, "{reason}: Canopy switched anyway");
        assert!(
            f.next().is_none(),
            "{reason}: the rotation is still pending"
        );
    }
}

/// A hub that is offline says nothing. The command is re-issued after a
/// while, with a fresh deadline — not every second, and not never.
#[tokio::test]
async fn silence_reissues_the_rotation_after_a_while() {
    let f = rotating().await;
    let before = f.current();
    let now = OffsetDateTime::now_utc();
    f.advance(now).await;
    let first = f.command();
    api::mark_sent(&f.pool, first, now).await.expect("sent");

    f.advance(now + RESEND_AFTER - time::Duration::seconds(1))
        .await;
    assert_eq!(f.command(), first, "re-issued too early");

    f.advance(now + RESEND_AFTER + time::Duration::seconds(1))
        .await;
    f.advance(now + RESEND_AFTER + time::Duration::seconds(2))
        .await;
    assert_ne!(f.command(), first, "never re-issued");
    assert_eq!(f.current(), before);
    assert!(f.next().is_some());
}

/// An expired rotation was delivered too late to act on; the hub is still
/// on the current key, so it is sent again rather than abandoned.
#[tokio::test]
async fn an_expired_rotation_is_sent_again() {
    let f = rotating().await;
    let before = f.current();
    let now = OffsetDateTime::now_utc();
    f.advance(now).await;
    let first = f.command();
    f.outcome(false, Some("expired"), now).await;
    f.advance(now).await;
    f.advance(now).await;
    assert_ne!(f.command(), first);
    assert_eq!(f.current(), before);
}

/// The rotation command is Canopy's, not a person's: no account sees it in
/// its command history.
#[tokio::test]
async fn the_rotation_command_belongs_to_no_account() {
    let f = rotating().await;
    f.advance(OffsetDateTime::now_utc()).await;
    let account: Option<Uuid> = sqlx::query_scalar("select account_id from command where id = $1")
        .bind(f.command())
        .fetch_one(&f.pool)
        .await
        .expect("row");
    assert!(account.is_none());
}
