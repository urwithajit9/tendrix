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
    /// The CA directory, where per-site keys and authorities land.
    pub ca_dir: tempfile::TempDir,
    /// The one key every site used before P6-T09, still the key of a site
    /// whose hubs pinned it.
    pub global_command_key: String,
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
        // Per-site keys and authorities are files under the CA directory
        // (P6-T09), so each test gets a directory of its own.
        let ca_dir = tempfile::tempdir().expect("a CA directory");
        let ca_path = ca_dir.path().display().to_string();
        let config = ApiConfig::from_vars(|k| match k {
            "CANOPY_API_ADDR" => Some("127.0.0.1:0".to_owned()),
            "CANOPY_JWT_SIGNING_KEY" => Some(signing_key.clone()),
            "CANOPY_SITE_ADDRESS" => Some("https://canopy.test".to_owned()),
            "CANOPY_MAIL_FROM" => Some("tendrix@canopy.test".to_owned()),
            "CANOPY_CA_DIR" => Some(ca_path.clone()),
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
        std::fs::write(ca_dir.path().join("command.key"), &material.command_key_hex)
            .expect("the shared command key");
        let global_command_key = command_key.public_key_hex();

        let mailer = Arc::new(RecordingMailer::default());
        let clock = TestClock::new();
        let mut state = AppState::new(
            pool.clone(),
            config,
            mailer.clone(),
            Arc::new(ca),
            global_command_key.clone(),
        );
        let for_state = clock.clone();
        state.now = Arc::new(move || for_state.now());

        Self {
            router: tendrix_canopy_api::router(state),
            pool,
            mailer,
            clock,
            ca_dir,
            global_command_key,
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

    /// GET a page meant for a browser: the status, every header, the text.
    pub async fn page(&self, path: &str) -> (StatusCode, axum::http::HeaderMap, String) {
        let request = Request::get(path).body(Body::empty()).expect("request");
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .expect("infallible");
        let (parts, body) = response.into_parts();
        let bytes = body.collect().await.expect("body").to_bytes();
        let text = String::from_utf8(bytes.to_vec()).expect("UTF-8");
        (parts.status, parts.headers, text)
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
            .post_from(
                "/v1/auth/register",
                serde_json::json!({ "email": email, "password": pw }),
                &client_of(email),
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
            .post_from(
                "/v1/auth/login",
                serde_json::json!({ "email": email, "password": pw }),
                &client_of(email),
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

    /// GET as an authenticated caller.
    pub async fn get_as(&self, path: &str, session: &Value) -> (StatusCode, Value, String) {
        self.call_as("GET", path, Value::Null, session).await
    }

    pub async fn patch_as(
        &self,
        path: &str,
        body: Value,
        session: &Value,
    ) -> (StatusCode, Value, String) {
        self.call_as("PATCH", path, body, session).await
    }

    pub async fn delete_as(&self, path: &str, session: &Value) -> (StatusCode, Value, String) {
        self.call_as("DELETE", path, Value::Null, session).await
    }

    /// Any method, as an authenticated caller.
    pub async fn call_as(
        &self,
        method: &str,
        path: &str,
        body: Value,
        session: &Value,
    ) -> (StatusCode, Value, String) {
        let token = session["access_token"].as_str().unwrap_or_default();
        let body = if body.is_null() {
            Body::empty()
        } else {
            Body::from(body.to_string())
        };
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("x-forwarded-for", "198.51.100.1")
            .header("authorization", format!("Bearer {token}"))
            .body(body)
            .expect("request");
        self.send(request).await
    }

    /// Log in as an account the harness already created. Takes the session
    /// value `account()` returned, so a test can keep using one name.
    pub async fn login_value(&self, session: &Value) -> Value {
        let email = self.email_of(session).await;
        self.login(&email, "a long enough password").await
    }

    async fn email_of(&self, session: &Value) -> String {
        let token = session["access_token"].as_str().unwrap_or_default();
        let sub = token
            .split('.')
            .nth(1)
            .and_then(|p| {
                use base64::Engine as _;
                base64::engine::general_purpose::URL_SAFE_NO_PAD
                    .decode(p)
                    .ok()
            })
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .and_then(|c| c["sub"].as_str().map(str::to_owned))
            .expect("a subject in the token");
        sqlx::query_scalar("select email from account where id = $1::uuid")
            .bind(Uuid::parse_str(&sub).expect("a uuid"))
            .fetch_one(&self.pool)
            .await
            .expect("the account")
    }

    pub async fn account_id(&self, email: &str) -> Uuid {
        sqlx::query_scalar("select id from account where email = $1")
            .bind(email.to_lowercase())
            .fetch_one(&self.pool)
            .await
            .expect("the account")
    }

    /// A zone at a site, returning the hub zone id the API addresses it by.
    pub async fn a_zone(&self, site: Uuid, hub_zone_id: i32, name: &str) -> i32 {
        tendrix_canopy_db::api::create_zone(
            &self.pool,
            site,
            hub_zone_id,
            name,
            "tomato",
            hub_zone_id,
        )
        .await
        .expect("a zone");
        hub_zone_id
    }

    /// Two hours of readings on one sensor, and the hourly rollup of them.
    pub async fn some_readings(&self, site: Uuid, sensor: i32) {
        let base = OffsetDateTime::now_utc() - time::Duration::hours(3);
        for n in 0..24_i64 {
            let at = base + time::Duration::minutes(n * 5);
            tendrix_canopy_db::insert_reading(
                &self.pool,
                site,
                sensor,
                1,
                at,
                40.0 + n as f64 / 10.0,
            )
            .await
            .expect("a reading");
        }
        tendrix_canopy_db::refresh_hourly(
            &self.pool,
            base - time::Duration::hours(1),
            OffsetDateTime::now_utc(),
        )
        .await
        .expect("refresh");
    }

    /// More readings than one response may return, so that a test of the
    /// cap can actually fail. With a fixture of two dozen the assertion
    /// `len <= MAX_POINTS` is true however broken the cap is, which is how
    /// the first version of that test passed against no cap at all.
    pub async fn more_readings_than_a_page(&self, site: Uuid, sensor: i32, n: usize) {
        let base = OffsetDateTime::now_utc() - time::Duration::days(20);
        let mut at = Vec::with_capacity(n);
        let mut sensors = Vec::with_capacity(n);
        let mut kinds = Vec::with_capacity(n);
        let mut values = Vec::with_capacity(n);
        for i in 0..n {
            at.push(base + time::Duration::seconds(i as i64 * 10));
            sensors.push(sensor);
            kinds.push(1_i16);
            values.push(40.0 + (i % 20) as f64 / 10.0);
        }
        tendrix_canopy_db::insert_readings(&self.pool, site, &at, &sensors, &kinds, &values)
            .await
            .expect("a page of readings");
    }

    pub async fn some_events(&self, site: Uuid) {
        for (kind, ago) in [("watered", 2_i64), ("tank_low", 1)] {
            tendrix_canopy_db::insert_event(
                &self.pool,
                site,
                OffsetDateTime::now_utc() - time::Duration::hours(ago),
                kind,
                &serde_json::json!({ "note": kind }),
            )
            .await
            .expect("an event");
        }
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

/// A client address of this account's own.
///
/// CLD-013's limit is ten attempts a minute per address, and a test that
/// sets up four people would otherwise spend the budget of one. Four people
/// are four clients; giving them one address was the test lying about the
/// scenario, not the limit being wrong. `tests/auth_api.rs` still pins the
/// limiter with addresses it chooses deliberately.
fn client_of(email: &str) -> String {
    let n: u32 = email.bytes().map(u32::from).sum();
    format!("198.51.100.{}", n % 200 + 1)
}
