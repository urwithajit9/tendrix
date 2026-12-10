//! Canopy's REST API for the app and the Console (spec 07 §7.4).
//!
//! The binary: it reads the environment, applies the migrations (CLD-007),
//! and serves two things on two ports — the API on `CANOPY_API_ADDR`, which
//! only Caddy can reach, and `/healthz` and `/metrics` on
//! `CANOPY_ADMIN_ADDR`, which only Compose does.
//!
//! The router itself is in the library, so the contract tests drive it
//! without a socket.

use std::error::Error;
use std::net::SocketAddr;
use std::sync::Arc;

use tendrix_canopy_api::mail::{LogMailer, Mailer};
use tendrix_canopy_api::{castore, router, ApiConfig, AppState};
use tendrix_canopy_common::service;
use tendrix_canopy_db as db;

/// `canopy-api seed-demo` fills an empty Canopy with something to look at
/// (CLD-008). It is a separate command rather than a flag on startup: a
/// demo site is for a laptop, and a VPS should have to ask for it by name.
const SEED: &str = "seed-demo";

/// `canopy-api ca-init` creates the device CA (CLD-002). Run once, before
/// the stack starts: EMQX cannot bring up its mTLS listener without the
/// chain, and `canopy-api` refuses to start without an intermediate to sign
/// with rather than quietly inventing one on a machine that may be live.
const CA_INIT: &str = "ca-init";

/// `canopy-api rotate-command-key <site-id>` starts moving a site's hubs to
/// a new command key (CLD-003, P6-T09). `canopy-workers` carries it to the
/// hubs and finishes it; see `docs/operations/command-key-rotation.md`.
const ROTATE: &str = "rotate-command-key";

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    if std::env::args().nth(1).as_deref() == Some(ROTATE) {
        tendrix_canopy_common::telemetry::init("canopy-api");
        let site: uuid::Uuid = std::env::args()
            .nth(2)
            .ok_or_else(|| anyhow::anyhow!("usage: canopy-api {ROTATE} <site-id>"))?
            .parse()?;
        let ca_dir = std::env::var("CANOPY_CA_DIR")?;
        let keys = tendrix_canopy_common::sitekeys::SiteKeys::new(std::path::Path::new(&ca_dir));
        let from = keys.current(site)?.public_key_hex();
        let to = keys.begin_rotation(site)?.public_key_hex();
        // Public halves only: the private ones never leave the CA volume.
        tracing::info!(%site, %from, %to, "rotation started; canopy-workers sends it to the site's hubs");
        return Ok(());
    }

    if std::env::args().nth(1).as_deref() == Some(SEED) {
        tendrix_canopy_common::telemetry::init("canopy-api");
        let config = tendrix_canopy_common::Config::from_env("canopy-api")?;
        let pool = db::connect(config.database_url.expose(), 2).await?;
        db::migrate(&pool).await?;
        let site = db::seed::demo(&pool).await?;
        tracing::info!(%site, "the demo site is ready");
        return Ok(());
    }

    if std::env::args().nth(1).as_deref() == Some(CA_INIT) {
        tendrix_canopy_common::telemetry::init("canopy-api");
        let config = ApiConfig::from_env()?;
        let api_user = std::env::var("EMQX_API_USER").unwrap_or_default();
        let api_secret = std::env::var("EMQX_API_SECRET").unwrap_or_default();
        let material = castore::init(
            &config.ca_dir,
            &config.public_url,
            &config.mqtt_hosts,
            (&api_user, &api_secret),
        )?;
        let _ = material;
        let root_key = config.ca_dir.join("root.key");
        tracing::warn!(
            path = %root_key.display(),
            "the device CA is ready. MOVE root.key OFF THIS MACHINE AND DELETE \
             IT: it is the trust anchor every Tendrix device will carry, \
             Canopy never reads it again, and the only thing it is needed for \
             is issuing a replacement intermediate years from now."
        );
        return Ok(());
    }

    service::run(
        "canopy-api",
        env!("CARGO_PKG_VERSION"),
        |config, _metrics, readiness| async move {
            let api_config = ApiConfig::from_env()?;
            let pool = db::connect(config.database_url.expose(), 8).await?;

            // CLD-007: the schema is applied here, on every start, by the
            // service that carries it. There is no separate migration step
            // for an owner of a VPS to forget.
            db::migrate(&pool).await?;
            tracing::info!("the schema is up to date");

            readiness.set({
                let pool = pool.clone();
                move || {
                    let pool = pool.clone();
                    async move { db::ping(&pool).await.map_err(|e| e.to_string()) }
                }
            });

            let mailer = mailer(&api_config)?;
            let loaded = castore::load(&api_config.ca_dir)?;
            if castore::root_key_present(&api_config.ca_dir) {
                tracing::warn!(
                    "root.key is still in {}. The two-level authority only \
                     buys anything once it is somewhere else.",
                    api_config.ca_dir.display()
                );
            }
            if !loaded.ca.can_delegate() {
                tracing::warn!(
                    "this intermediate predates per-site authorities (P6-T09), so \
                     every site's devices are still issued from it. Per-site \
                     command keys work regardless; see \
                     docs/operations/command-key-rotation.md."
                );
            }
            // The shared key: what sites from before P6-T09 still sign with.
            let command_public_key = loaded.command_key.public_key_hex();
            tracing::info!(%command_public_key, "the device CA is loaded");

            let listen = api_config.listen;
            let state = AppState::new(
                pool,
                api_config,
                mailer,
                Arc::new(loaded.ca),
                command_public_key,
            );

            let listener = tokio::net::TcpListener::bind(listen).await?;
            tracing::info!(%listen, "the API is on /v1");
            // `into_make_service_with_connect_info` so the rate limiter has
            // a peer address to fall back on when there is no
            // `X-Forwarded-For` (CLD-013).
            axum::serve(
                listener,
                router(state).into_make_service_with_connect_info::<SocketAddr>(),
            )
            .with_graceful_shutdown(tendrix_canopy_common::shutdown_signal())
            .await?;
            Ok::<(), Box<dyn Error + Send + Sync>>(())
        },
    )
    .await?;
    Ok(())
}

/// How the verification and reset links get to people.
///
/// There is exactly one implementation today, and it writes the message to
/// the log. A configured `CANOPY_SMTP_URL` is therefore refused rather than
/// ignored: a VPS whose operator believes mail is being sent, while every
/// password-reset link goes to the container log instead, is a worse
/// outcome than a service that will not start and says why.
fn mailer(config: &ApiConfig) -> Result<Arc<dyn Mailer>, Box<dyn Error + Send + Sync>> {
    if config.smtp_url.is_some() {
        return Err(
            "CANOPY_SMTP_URL is set, but SMTP delivery is not implemented yet (P3-T12). \
             Leave it empty: verification and reset links are written to this \
             service's log, where only an operator can read them."
                .into(),
        );
    }
    tracing::warn!(
        "no SMTP server configured: verification and password-reset links \
         will be written to this log instead of being sent (P3-T12)"
    );
    Ok(Arc::new(LogMailer))
}
