//! The API, driven in process against a real database.
//!
//! No socket and no certificate: `routes::router` is a `tower::Service`, so
//! a test can hand it a request and read the response. The same split
//! `tendrix-hub-api` uses on the hub side, for the same reason — a contract
//! test should fail because the contract is wrong, not because a port was
//! in use.
//!
//! The database is real (see `canopy-db`'s harness for why) and the clock is
//! not, so a test can step fifteen minutes forward without sleeping.

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    dead_code
)]

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt as _;
use serde_json::Value;
use sqlx::postgres::PgPoolOptions;
use sqlx::{Executor, PgPool};
use tendrix_canopy_api::ca::{Ca, CaMaterial, CommandKey};
use tendrix_canopy_api::mail::{Message, RecordingMailer};
use tendrix_canopy_api::{routes::AppState, ApiConfig};
use time::OffsetDateTime;
use tower::ServiceExt as _;
use uuid::Uuid;

const MISSING: &str = "\
CANOPY_TEST_DATABASE_URL is not set, and these tests need a real
PostgreSQL with TimescaleDB.

    eval \"$(./scripts/canopy-test-db.sh)\"
";

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A clock the test moves by hand.
#[derive(Clone, Debug)]
pub struct TestClock(Arc<Mutex<OffsetDateTime>>);

impl TestClock {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(OffsetDateTime::now_utc())))
    }

    pub fn now(&self) -> OffsetDateTime {
        *self.0.lock().expect("clock")
    }

    pub fn advance(&self, by: time::Duration) {
        let mut at = self.0.lock().expect("clock");
        *at += by;
    }
}

pub struct Api {
    pub router: Router,
    pub pool: PgPool,
    pub mailer: Arc<RecordingMailer>,
    pub clock: TestClock,
}

impl Api {
    pub async fn new() -> Self {
        let base =
            std::env::var("CANOPY_TEST_DATABASE_URL").unwrap_or_else(|_| panic!("{MISSING}"));
        let (prefix, _) = base.rsplit_once('/').expect("a database in the URL");
        let name = format!(
            "canopy_api_t{}_{}",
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

        let signing_key = "ab".repeat(32);
        let config = ApiConfig::from_vars(|k| match k {
            "CANOPY_API_ADDR" => Some("127.0.0.1:0".to_owned()),
            "CANOPY_JWT_SIGNING_KEY" => Some(signing_key.clone()),
            "CANOPY_SITE_ADDRESS" => Some("https://canopy.test".to_owned()),
            "CANOPY_MAIL_FROM" => Some("tendrix@canopy.test".to_owned()),
            "CANOPY_CA_DIR" => Some("/nonexistent".to_owned()),
            "CANOPY_MQTT_HOSTS" => Some("localhost".to_owned()),
            _ => None,
        })
        .expect("a complete API configuration");

        // A throwaway authority per test. Generating one is a few
        // milliseconds and means no test can be affected by another's
        // certificates.
        let material = CaMaterial::generate("canopy.test").expect("generate a CA");
        let ca = Ca::load(
            &material.intermediate_cert_pem,
            &material.intermediate_key_pem,
            &material.root_cert_pem,
        )
        .expect("load the CA");
        let command_key = CommandKey::from_hex(&material.command_key_hex).expect("command key");

        let mailer = Arc::new(RecordingMailer::default());
        let clock = TestClock::new();
        let mut state = AppState::new(
            pool.clone(),
            config,
            mailer.clone(),
            Arc::new(ca),
            command_key.public_key_hex(),
        );
        let for_state = clock.clone();
        state.now = Arc::new(move || for_state.now());

        Self {
            router: tendrix_canopy_api::router(state),
            pool,
            mailer,
            clock,
        }
    }

    /// POST some JSON, from `1.2.3.4` unless told otherwise.
    pub async fn post(&self, path: &str, body: Value) -> (StatusCode, Value, String) {
        self.post_from(path, body, "198.51.100.1").await
    }

    pub async fn post_from(
        &self,
        path: &str,
        body: Value,
        ip: &str,
    ) -> (StatusCode, Value, String) {
        let request = Request::builder()
            .method("POST")
            .uri(path)
            .header("content-type", "application/json")
            .header("x-forwarded-for", ip)
            .body(Body::from(body.to_string()))
            .expect("request");
        self.send(request).await
    }

    pub async fn get(&self, path: &str) -> (StatusCode, Value, String) {
        let request = Request::builder()
            .method("GET")
            .uri(path)
            .header("x-forwarded-for", "198.51.100.1")
            .body(Body::empty())
            .expect("request");
        self.send(request).await
    }

    /// Returns the status, the parsed body (`Null` when there is none) and
    /// the content type.
    async fn send(&self, request: Request<Body>) -> (StatusCode, Value, String) {
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .expect("the router answered");
        let status = response.status();
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value, content_type)
    }

    /// Register, verify and log in, returning the session.
    pub async fn account(&self, email: &str, pw: &str) -> Value {
        let (status, _, _) = self
            .post(
                "/v1/auth/register",
                serde_json::json!({ "email": email, "password": pw }),
            )
            .await;
        assert_eq!(status, StatusCode::ACCEPTED);

        let token = self.link_in_last_mail();
        let (status, _, _) = self
            .post("/v1/auth/verify", serde_json::json!({ "token": token }))
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT);

        self.login(email, pw).await
    }

    pub async fn login(&self, email: &str, pw: &str) -> Value {
        let (status, body, _) = self
            .post(
                "/v1/auth/login",
                serde_json::json!({ "email": email, "password": pw }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "login failed: {body}");
        body
    }

    pub fn last_mail(&self) -> Message {
        self.mailer.sent().pop().expect("a message was sent")
    }

    /// POST as an authenticated caller, using the session's access token.
    pub async fn post_as(
        &self,
        path: &str,
        body: Value,
        session: &Value,
    ) -> (StatusCode, Value, String) {
        let token = session["access_token"].as_str().unwrap_or_default();
        let request = Request::builder()
            .method("POST")
            .uri(path)
            .header("content-type", "application/json")
            .header("x-forwarded-for", "198.51.100.1")
            .header("authorization", format!("Bearer {token}"))
            .body(Body::from(body.to_string()))
            .expect("request");
        self.send(request).await
    }

    /// An account that owns a new site, and the site's id.
    pub async fn a_site(&self, owner_email: &str) -> Uuid {
        let owner = self.account(owner_email, "a long enough password").await;
        let account: Uuid = sqlx::query_scalar("select id from account where email = $1")
            .bind(owner_email.to_lowercase())
            .fetch_one(&self.pool)
            .await
            .expect("the owner");
        let _ = owner;

        let site: Uuid = sqlx::query_scalar(
            "insert into site (name, lat, lon, tz, topology)
             values ('Balcony', 37.5665, 126.9780, 'Asia/Seoul', 'hub') returning id",
        )
        .fetch_one(&self.pool)
        .await
        .expect("the site");
        sqlx::query("insert into site_member (site_id, account_id, role) values ($1,$2,'owner')")
            .bind(site)
            .bind(account)
            .execute(&self.pool)
            .await
            .expect("the membership");
        site
    }

    pub async fn add_member(&self, site: Uuid, email: &str, role: &str) {
        let account: Uuid = sqlx::query_scalar("select id from account where email = $1")
            .bind(email.to_lowercase())
            .fetch_one(&self.pool)
            .await
            .expect("the account");
        sqlx::query("insert into site_member (site_id, account_id, role) values ($1,$2,$3)")
            .bind(site)
            .bind(account)
            .bind(role)
            .execute(&self.pool)
            .await
            .expect("the membership");
    }

    /// A claim token for a site, as its owner would ask for one.
    pub async fn claim_token(&self, site: Uuid) -> String {
        let owner: Uuid = sqlx::query_scalar(
            "select account_id from site_member where site_id = $1 and role = 'owner'",
        )
        .bind(site)
        .fetch_one(&self.pool)
        .await
        .expect("an owner");

        let secret = tendrix_canopy_api::routes::new_secret();
        let digest = tendrix_canopy_db::auth::digest(secret.as_bytes());
        tendrix_canopy_db::auth::create_claim_token(
            &self.pool,
            site,
            owner,
            &digest,
            self.clock.now() + tendrix_canopy_api::enrol::CLAIM_LIFETIME,
        )
        .await
        .expect("a claim token");
        secret
    }

    /// An enrolled device at a site.
    pub async fn enrol(&self, site: Uuid, kind: &str, name: &str) -> EnrolledDevice {
        use rcgen::{CertificateParams, KeyPair};
        let params = CertificateParams::default();
        let key = KeyPair::generate().expect("key");
        let csr = params
            .serialize_request(&key)
            .expect("csr")
            .pem()
            .expect("pem");

        let token = self.claim_token(site).await;
        let (status, body, _) = self
            .post(
                "/v1/devices/enroll",
                serde_json::json!({
                    "claim_token": token, "csr": csr, "kind": kind, "name": name
                }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "enrolment failed: {body}");

        EnrolledDevice {
            id: body["device_id"]
                .as_str()
                .and_then(|s| s.parse().ok())
                .expect("a device id"),
            certificate_pem: body["certificate"].as_str().unwrap_or_default().to_owned(),
            key_pem: key.serialize_pem(),
        }
    }

    /// The `?token=` out of the most recent message.
    pub fn link_in_last_mail(&self) -> String {
        let body = self.last_mail().body;
        body.split("token=")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .unwrap_or_else(|| panic!("no token in the mail:\n{body}"))
            .to_owned()
    }
}

#[derive(Debug, Clone)]
pub struct EnrolledDevice {
    pub id: Uuid,
    pub certificate_pem: String,
    pub key_pem: String,
}
