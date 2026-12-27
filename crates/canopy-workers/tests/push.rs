//! The queue against stand-ins for Google and Apple (P3-T10, CLD-005).
//!
//! What this cannot show is that the real ones accept it: that needs the
//! owner's Firebase project and Apple key.

#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::process::Command;
use std::sync::atomic::{AtomicU16, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use axum::http::{HeaderMap, StatusCode, Uri};
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine as _;
use ring::signature::{self, KeyPair as _};
use serde_json::{json, Value};
use sqlx::postgres::PgPoolOptions;
use sqlx::{Executor, PgPool};
use tendrix_canopy_db::push as queue;
use tendrix_canopy_workers::push::{
    apns_outcome, fcm_outcome, send_due, Apns, Fcm, Outcome, Sender,
};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

const MISSING: &str = "\
CANOPY_TEST_DATABASE_URL is not set, and these tests need a real
PostgreSQL with TimescaleDB.

    eval \"$(./scripts/canopy-test-db.sh)\"
";

static NEXT: AtomicU32 = AtomicU32::new(0);

async fn database() -> PgPool {
    let base = std::env::var("CANOPY_TEST_DATABASE_URL").unwrap_or_else(|_| panic!("{MISSING}"));
    let (prefix, _) = base.rsplit_once('/').expect("a database in the URL");
    let name = format!(
        "canopy_push_t{}_{}",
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

/// Now, in whole seconds: PostgreSQL keeps fewer digits than Rust does.
fn a_moment() -> OffsetDateTime {
    OffsetDateTime::now_utc()
        .replace_nanosecond(0)
        .expect("a time")
}

/// A site called "Balcony" whose owner has one phone of each kind.
async fn a_site(pool: &PgPool, now: OffsetDateTime) -> Uuid {
    let site: Uuid = sqlx::query_scalar(
        "insert into site (name, lat, lon, tz, topology)
         values ('Balcony', 0, 0, 'UTC', 'hub') returning id",
    )
    .fetch_one(pool)
    .await
    .expect("site");
    let account: Uuid = sqlx::query_scalar(
        "insert into account (email, password_hash) values ('me', 'x') returning id",
    )
    .fetch_one(pool)
    .await
    .expect("account");
    sqlx::query("insert into site_member (site_id, account_id, role) values ($1, $2, 'owner')")
        .bind(site)
        .bind(account)
        .execute(pool)
        .await
        .expect("member");
    tendrix_canopy_db::api::create_zone(pool, site, 2, "Basil", "basil", 1)
        .await
        .expect("zone");
    for (platform, token) in [("fcm", "android"), ("apns", "abc123")] {
        queue::register(pool, account, platform, token, now)
            .await
            .expect("phone");
    }
    site
}

async fn enqueue(pool: &PgPool, site: Uuid, kind: &str, now: OffsetDateTime) {
    let until = now + Duration::hours(1);
    queue::enqueue(pool, site, kind, Some(2), now, now, until)
        .await
        .expect("queue");
}

async fn count(pool: &PgPool, table: &str) -> i64 {
    sqlx::query_scalar(&format!("select count(*) from {table}"))
        .fetch_one(pool)
        .await
        .expect("count")
}

#[derive(Debug, Clone)]
struct Seen {
    path: String,
    headers: HeaderMap,
    body: String,
}

/// Google and Apple on one port, answering every push with `status`.
struct Services {
    url: String,
    status: Arc<AtomicU16>,
    seen: Arc<Mutex<Vec<Seen>>>,
}

impl Services {
    async fn start() -> Self {
        let status = Arc::new(AtomicU16::new(200));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let app = axum::Router::new().fallback({
            let (status, seen) = (status.clone(), seen.clone());
            move |uri: Uri, headers: HeaderMap, body: String| async move {
                let path = uri.path().to_owned();
                let login = path == "/token";
                seen.lock().expect("lock").push(Seen {
                    path,
                    headers,
                    body,
                });
                if login {
                    let token = json!({ "access_token": "google-says-yes", "expires_in": 3599 });
                    return (StatusCode::OK, token.to_string());
                }
                let code = status.load(Ordering::Relaxed);
                let answer = json!({ "reason": "Unregistered",
                    "error": { "details": [{ "errorCode": "UNREGISTERED" }] } });
                (
                    StatusCode::from_u16(code).expect("a status"),
                    answer.to_string(),
                )
            }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("addr"));
        tokio::spawn(async move { axum::serve(listener, app).await });
        Self { url, status, seen }
    }

    fn take(&self) -> Vec<Seen> {
        std::mem::take(&mut self.seen.lock().expect("lock"))
    }
}

struct Keys {
    rsa_pem: String,
    p256: ring::pkcs8::Document,
}

impl Keys {
    /// Made on the spot: a private key in the repository, even a useless
    /// one, is what a secret scanner exists to find.
    fn new() -> Self {
        let made = Command::new("openssl")
            .args([
                "genpkey",
                "-algorithm",
                "RSA",
                "-pkeyopt",
                "rsa_keygen_bits:2048",
            ])
            .output()
            .expect("openssl");
        assert!(made.status.success());
        let p256 = signature::EcdsaKeyPair::generate_pkcs8(
            &signature::ECDSA_P256_SHA256_FIXED_SIGNING,
            &ring::rand::SystemRandom::new(),
        )
        .expect("a P-256 key");
        Self {
            rsa_pem: String::from_utf8(made.stdout).expect("PEM"),
            p256,
        }
    }

    fn sender(&self, url: &str) -> Sender {
        let account = json!({
            "project_id": "tendrix-test",
            "client_email": "push@tendrix-test.example",
            "private_key": self.rsa_pem,
            "token_uri": format!("{url}/token"),
        });
        let fcm = Fcm::new(&account.to_string())
            .expect("fcm")
            .at(format!("{url}/fcm"));
        let pem = format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            STANDARD.encode(self.p256.as_ref())
        );
        let (kid, team) = ("KEY1".to_owned(), "TEAM1".to_owned());
        let apns = Apns::new(&pem, kid, team, "app.tendrix".to_owned(), url.to_owned());
        Sender::new(reqwest::Client::new(), Some(fcm), Some(apns.expect("apns")))
    }
}

/// The claims of a token whose signature `key` checks.
fn verified(token: &str, alg: &'static dyn signature::VerificationAlgorithm, key: &[u8]) -> Value {
    let (signed, sig) = token.rsplit_once('.').expect("three parts");
    let sig = URL_SAFE_NO_PAD.decode(sig).expect("base64");
    signature::UnparsedPublicKey::new(alg, key)
        .verify(signed.as_bytes(), &sig)
        .expect("a valid signature");
    let claims = signed.split_once('.').expect("claims").1;
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(claims).expect("base64")).expect("json")
}

#[tokio::test]
async fn a_notification_reaches_both_kinds_of_phone_once() {
    let (pool, services, keys) = (database().await, Services::start().await, Keys::new());
    let mut sender = keys.sender(&services.url);
    let now = a_moment();
    let site = a_site(&pool, now).await;
    enqueue(&pool, site, "zone_dry", now).await;

    assert_eq!(send_due(&pool, &mut sender, now).await.expect("pass"), 2);
    assert_eq!(send_due(&pool, &mut sender, now).await.expect("pass"), 0);

    let seen = services.take();
    let to = |path: &str| {
        let mut all = seen.iter().filter(|s| s.path == path);
        let one = all.next().unwrap_or_else(|| panic!("nothing to {path}"));
        assert!(all.next().is_none(), "{path} was asked twice");
        one.clone()
    };

    let login = to("/token");
    let assertion = login.body.split("assertion=").nth(1).expect("an assertion");
    let der = STANDARD
        .decode(
            keys.rsa_pem
                .lines()
                .filter(|l| !l.starts_with('-'))
                .collect::<String>(),
        )
        .expect("base64");
    let rsa = signature::RsaKeyPair::from_pkcs8(&der).expect("rsa");
    let claims = verified(
        assertion,
        &signature::RSA_PKCS1_2048_8192_SHA256,
        rsa.public_key().as_ref(),
    );
    assert_eq!(claims["iss"], "push@tendrix-test.example");

    let fcm = to("/fcm");
    assert_eq!(fcm.headers["authorization"], "Bearer google-says-yes");
    let message: Value = serde_json::from_str(&fcm.body).expect("json");
    let message = &message["message"];
    assert_eq!(message["token"], "android");
    assert_eq!(message["notification"]["title"], "Balcony");
    assert_eq!(message["notification"]["body"], "Basil is dry.");
    assert_eq!(message["data"]["site_id"], site.to_string());
    assert_eq!(message["android"]["ttl"], "3600s");
    assert_eq!(message["android"]["notification"]["channel_id"], "updates");

    let apns = to("/3/device/abc123");
    let bearer = apns.headers["authorization"].to_str().expect("text");
    let p256 = signature::EcdsaKeyPair::from_pkcs8(
        &signature::ECDSA_P256_SHA256_FIXED_SIGNING,
        keys.p256.as_ref(),
        &ring::rand::SystemRandom::new(),
    )
    .expect("p256");
    let claims = verified(
        bearer.strip_prefix("Bearer ").expect("bearer"),
        &signature::ECDSA_P256_SHA256_FIXED,
        p256.public_key().as_ref(),
    );
    assert_eq!(claims["iss"], "TEAM1");
    assert_eq!(apns.headers["apns-topic"], "app.tendrix");
    let body: Value = serde_json::from_str(&apns.body).expect("json");
    assert_eq!(body["aps"]["alert"]["body"], "Basil is dry.");
    assert_eq!(body["zone"], "2");
}

/// An outage costs one request per platform per pass, loses nothing, and the
/// alarm goes first when the service is back.
#[tokio::test]
async fn an_outage_is_waited_out_and_alarms_go_first() {
    let (pool, services, keys) = (database().await, Services::start().await, Keys::new());
    let mut sender = keys.sender(&services.url);
    let now = a_moment();
    let site = a_site(&pool, now).await;
    enqueue(&pool, site, "zone_dry", now).await;
    enqueue(&pool, site, "safety_alarm", now).await;

    services.status.store(503, Ordering::Relaxed);
    assert_eq!(send_due(&pool, &mut sender, now).await.expect("pass"), 0);
    let tried = services.take();
    assert_eq!(tried.iter().filter(|s| s.path != "/token").count(), 2);
    assert_eq!(count(&pool, "push").await, 4);

    services.status.store(200, Ordering::Relaxed);
    let later = now + Duration::seconds(31);
    assert_eq!(send_due(&pool, &mut sender, later).await.expect("pass"), 4);
    let first = services.take().into_iter().find(|s| s.path == "/fcm");
    let first = first.expect("a push").body;
    assert!(first.contains("Safety alarm"), "{first}");
    assert!(first.contains(r#""channel_id":"safety""#), "{first}");
}

#[tokio::test]
async fn an_uninstalled_app_is_forgotten() {
    let (pool, services, keys) = (database().await, Services::start().await, Keys::new());
    let mut sender = keys.sender(&services.url);
    let now = a_moment();
    let site = a_site(&pool, now).await;
    enqueue(&pool, site, "zone_dry", now).await;

    // 404 is Google's word for it and 410 Apple's.
    services.status.store(404, Ordering::Relaxed);
    send_due(&pool, &mut sender, now).await.expect("pass");
    assert_eq!(
        count(&pool, "push_token").await,
        1,
        "Apple's 404 is not that"
    );
    enqueue(&pool, site, "zone_dry", now).await;
    services.status.store(410, Ordering::Relaxed);
    send_due(&pool, &mut sender, now).await.expect("pass");
    assert_eq!(count(&pool, "push_token").await, 0);
    assert_eq!(count(&pool, "push").await, 0);
}

/// Queued, and then the reason to send it went away.
#[tokio::test]
async fn nothing_is_sent_too_late_or_to_somebody_removed() {
    let (pool, services, keys) = (database().await, Services::start().await, Keys::new());
    let mut sender = keys.sender(&services.url);
    let now = a_moment();
    let site = a_site(&pool, now).await;

    enqueue(&pool, site, "zone_dry", now).await;
    let late = now + Duration::hours(1);
    assert_eq!(send_due(&pool, &mut sender, late).await.expect("pass"), 0);
    assert_eq!(count(&pool, "push").await, 0, "it stayed in the queue");

    enqueue(&pool, site, "safety_alarm", now).await;
    // Somebody else still belongs there, so the site has a member; it is
    // this phone's owner who no longer does.
    for sql in [
        "insert into account (email, password_hash) values ('other', 'x')",
        "update site_member set account_id = (select id from account where email = 'other')",
    ] {
        sqlx::query(sql).execute(&pool).await.expect(sql);
    }
    assert_eq!(send_due(&pool, &mut sender, now).await.expect("pass"), 0);
    assert_eq!(services.take().len(), 0);
}

/// A wrong setting looks the same for every phone. It must not cost the
/// owner every registration.
#[test]
fn a_wrong_setting_does_not_forget_a_phone() {
    let project = r#"{"error":{"status":"NOT_FOUND"}}"#;
    let sandbox = r#"{"reason":"BadDeviceToken"}"#;
    assert!(matches!(fcm_outcome(404, project), Outcome::Refused(_)));
    assert!(matches!(fcm_outcome(403, "{}"), Outcome::Later(_)));
    assert!(matches!(apns_outcome(400, sandbox), Outcome::Refused(_)));
    assert!(matches!(apns_outcome(403, "{}"), Outcome::Later(_)));
}
