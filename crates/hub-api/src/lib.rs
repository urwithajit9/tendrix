//! # hub-api — the hub's local REST API
//!
//! HTTPS on `:8443`, advertised over mDNS as `_tendrix._tcp`, serving the same
//! resource model as Canopy under `/local/v1` (HUB-060…063, spec 07 §7.4).
//!
//! The app uses this whenever it is on the same network as the hub, and the
//! Home Assistant integration uses nothing else. That is the point of PRD-021:
//! a garden keeps working — and stays controllable — when the internet does
//! not.
//!
//! ## Shape of the crate
//!
//! The **router and its state live in the library**, and TLS, mDNS and the MQTT
//! connection live in the binary. So the contract tests drive real handlers
//! over real extractors with no sockets, no certificates and no broker, which
//! is what makes it practical to assert on every endpoint's JSON on every push.
//!
//! ## What it may do
//!
//! Nothing here opens a valve. Every command becomes a message on
//! `hub/cambium/cmd` or `hub/cmd`, and Heartwood judges it exactly as it judges
//! automation (SAF-033). The broker enforces the same thing from outside:
//! `Service::HubApi` in `vein::acl` may write those two topics and no others,
//! so a mistake in this crate cannot reach a Stem.

pub mod auth;
/// The JSON resource model, shared with Canopy (DEC-025).
///
/// It lives in `tendrix-wire` so that `canopy-api` can depend on the shapes
/// without depending on the hub; re-exported here because this is the name
/// every caller already uses and the contract tests live beside it.
pub use tendrix_wire as dto;
pub mod live;
pub mod openapi;
pub mod outbox;
pub mod problem;
pub mod routes;
pub mod serve;

use std::path::Path;
use std::sync::Arc;

use tendrix_cambium_svc::Store;
use tendrix_hub_common::{Clock, SystemClock, Topics};
use tendrix_rings::Rings;
use tendrix_seed::almanac::Almanac;
use tokio::sync::RwLock;

pub use auth::Tokens;
pub use outbox::{Outbox, OutboxRx, Publish};
pub use problem::{ApiError, Problem};
pub use routes::router;

/// Where the API listens (HUB-060). Not 443: the hub is not the only thing on
/// a home network, and binding a privileged port would mean running as root.
pub const DEFAULT_PORT: u16 = 8443;

/// How often the token table may be re-read from disk. A correct token never
/// triggers a read at all; this bounds what an unauthenticated flood costs.
const RELOAD_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

/// The mDNS service type the app browses for (HUB-060).
pub const SERVICE_TYPE: &str = "_tendrix._tcp.local.";

/// Who this hub is, from `site.toml`.
#[derive(Debug, Clone)]
pub struct SiteIdentity {
    pub id: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub utc_offset_s: i32,
}

impl From<&tendrix_hub_common::SiteConfig> for SiteIdentity {
    fn from(c: &tendrix_hub_common::SiteConfig) -> Self {
        Self {
            id: c.site_id.clone(),
            name: c.name.clone(),
            lat: c.lat,
            lon: c.lon,
            utc_offset_s: c.utc_offset_s,
        }
    }
}

struct Inner {
    site: SiteIdentity,
    topics: Topics,
    store: Store,
    rings: Rings,
    almanac: RwLock<Almanac>,
    tokens: RwLock<Tokens>,
    /// Where the table lives, when it came from a file. `trowel pair` writes
    /// to it while this process is running — that is the only order the
    /// command can be used in — so the copy in memory has to be able to
    /// catch up (HUB-072).
    tokens_path: Option<std::path::PathBuf>,
    /// When it was last re-read, so a flood of wrong tokens cannot turn
    /// authentication into disk I/O on demand.
    tokens_reloaded: tokio::sync::Mutex<std::time::Instant>,
    live: RwLock<live::Live>,
    commands: RwLock<outbox::CommandLog>,
    outbox: Outbox,
    /// Held only by [`ApiState::for_tests`]: keeps the channel open and lets a
    /// test read what a handler published without standing up a broker.
    held: tokio::sync::Mutex<Option<OutboxRx>>,
    clock: Arc<dyn Clock>,
    started: std::time::Instant,
}

/// Everything the handlers share. Cheap to clone — it is an `Arc`.
#[derive(Clone)]
pub struct ApiState(Arc<Inner>);

impl core::fmt::Debug for ApiState {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ApiState")
            .field("site", &self.0.site.id)
            .finish_non_exhaustive()
    }
}

impl ApiState {
    /// # Errors
    /// If the site id is not topic-safe.
    pub fn new(
        site: SiteIdentity,
        store: Store,
        rings: Rings,
        tokens: Tokens,
        outbox: Outbox,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, tendrix_hub_common::ConfigError> {
        let topics = Topics::new(&site.id)?;
        Ok(Self(Arc::new(Inner {
            site,
            topics,
            store,
            rings,
            almanac: RwLock::new(Almanac::builtin()),
            tokens: RwLock::new(tokens),
            tokens_path: None,
            tokens_reloaded: tokio::sync::Mutex::new(std::time::Instant::now() - RELOAD_EVERY),
            live: RwLock::new(live::Live::new()),
            commands: RwLock::new(outbox::CommandLog::default()),
            outbox,
            held: tokio::sync::Mutex::new(None),
            clock,
            started: std::time::Instant::now(),
        })))
    }

    #[must_use]
    pub fn site(&self) -> &SiteIdentity {
        &self.0.site
    }

    #[must_use]
    pub fn topics(&self) -> &Topics {
        &self.0.topics
    }

    #[must_use]
    pub fn store(&self) -> &Store {
        &self.0.store
    }

    #[must_use]
    pub fn rings(&self) -> &Rings {
        &self.0.rings
    }

    #[must_use]
    pub fn outbox(&self) -> &Outbox {
        &self.0.outbox
    }

    #[must_use]
    pub fn now(&self) -> tendrix_seed::time::Ts {
        self.0.clock.now()
    }

    #[must_use]
    pub fn uptime_s(&self) -> u64 {
        self.0.started.elapsed().as_secs()
    }

    pub async fn tokens(&self) -> tokio::sync::RwLockReadGuard<'_, Tokens> {
        self.0.tokens.read().await
    }

    /// Whether this token is current, re-reading the table once if it is not.
    ///
    /// A token that is already known costs nothing. One that is not may have
    /// been issued by `trowel pair` since this process started — the normal
    /// case, since the API has to be running for anyone to pair with it — so
    /// the table is re-read before the request is refused. Rate limited, so
    /// that refusing wrong tokens cannot be turned into disk I/O on demand.
    pub async fn accepts_token(&self, token: &str) -> bool {
        if self.0.tokens.read().await.accepts(token) {
            return true;
        }
        let Some(path) = self.0.tokens_path.as_ref() else {
            return false;
        };
        {
            let mut last = self.0.tokens_reloaded.lock().await;
            if last.elapsed() < RELOAD_EVERY {
                return false;
            }
            *last = std::time::Instant::now();
        }
        match Tokens::load(path) {
            Ok(fresh) => {
                let accepted = fresh.accepts(token);
                *self.0.tokens.write().await = fresh;
                accepted
            }
            Err(e) => {
                tracing::warn!(error = %e, path = %path.display(), "could not re-read the token table");
                false
            }
        }
    }

    /// Reads the table from `path` and keeps watching it (HUB-072).
    ///
    /// # Errors
    /// If the table exists but cannot be read.
    pub fn with_token_file(mut self, path: &std::path::Path) -> std::io::Result<Self> {
        let tokens = Tokens::load(path)?;
        let inner = Arc::get_mut(&mut self.0)
            .ok_or_else(|| std::io::Error::other("the state is already shared"))?;
        inner.tokens_path = Some(path.to_owned());
        *inner.tokens.get_mut() = tokens;
        Ok(self)
    }

    pub async fn tokens_mut(&self) -> tokio::sync::RwLockWriteGuard<'_, Tokens> {
        self.0.tokens.write().await
    }

    pub async fn almanac(&self) -> tokio::sync::RwLockReadGuard<'_, Almanac> {
        self.0.almanac.read().await
    }

    pub async fn live(&self) -> tokio::sync::RwLockReadGuard<'_, live::Live> {
        self.0.live.read().await
    }

    pub async fn commands(&self) -> tokio::sync::RwLockReadGuard<'_, outbox::CommandLog> {
        self.0.commands.read().await
    }

    pub async fn commands_mut(&self) -> tokio::sync::RwLockWriteGuard<'_, outbox::CommandLog> {
        self.0.commands.write().await
    }

    /// Folds one bus message into the live view.
    pub async fn observe(&self, topic: &str, payload: &[u8]) {
        self.0
            .live
            .write()
            .await
            .apply(&self.0.topics, topic, payload);
        self.resolve_commands(topic, payload).await;
    }

    /// Lets `GET /commands/{id}` answer, by watching what Heartwood did.
    async fn resolve_commands(&self, topic: &str, payload: &[u8]) {
        use prost::Message as _;
        if topic != self.0.topics.hub_action() {
            return;
        }
        let Ok(wire) = tendrix_genome::v1::Action::decode(payload) else {
            return;
        };
        let Ok(action) = tendrix_seed::msg::Action::try_from(wire) else {
            return;
        };
        use dto::CommandStatus;
        use tendrix_seed::msg::Action;
        let mut log = self.0.commands.write().await;
        match action {
            Action::OpenValve { valve, .. } => log.resolve(valve, CommandStatus::Done, None),
            Action::Rejected {
                valve: Some(valve),
                reason,
            } => log.resolve(valve, CommandStatus::Rejected, Some(format!("{reason:?}"))),
            _ => {}
        }
    }

    /// As [`ApiState::for_tests`], but reading its tokens from a file it
    /// keeps watching — the arrangement a real hub is in.
    ///
    /// # Errors
    /// If the databases or the token table cannot be opened.
    pub async fn for_tests_with_token_file(
        site_id: &str,
        rings_path: &Path,
        tokens_path: &Path,
    ) -> anyhow::Result<Self> {
        let state = Self::for_tests(site_id, rings_path, Tokens::new()).await?;
        state.with_token_file(tokens_path).map_err(Into::into)
    }

    /// A state backed by temporary databases and two seeded zones, for tests.
    ///
    /// Seeded rather than empty because an API with no zones cannot be asked
    /// most of the questions that matter.
    ///
    /// # Errors
    /// If the databases cannot be opened.
    pub async fn for_tests(
        site_id: &str,
        rings_path: &Path,
        tokens: Tokens,
    ) -> anyhow::Result<Self> {
        use tendrix_seed::zone::{Mode, ZoneConfig};
        use tendrix_seed::{ValveId, ZoneId};

        let dir = rings_path.parent().unwrap_or(Path::new("."));
        let store = Store::open(&dir.join("cambium.db")).await?;
        let rings = Rings::open(rings_path).await?;
        store
            .save_zone(&ZoneConfig::new(ZoneId(1), "Basil", "basil", ValveId(1)).outdoor())
            .await?;
        store
            .save_zone(&ZoneConfig::new(ZoneId(2), "Fern", "fern", ValveId(2)).with_mode(Mode::Ask))
            .await?;
        let (outbox, rx) = Outbox::new();
        let state = Self::new(
            SiteIdentity {
                id: site_id.to_owned(),
                name: "Test site".to_owned(),
                lat: 37.56,
                lon: 126.98,
                utc_offset_s: 9 * 3600,
            },
            store,
            rings,
            tokens,
            outbox,
            Arc::new(SystemClock),
        )?;
        // Keeping the receiver alive means a handler that publishes does not
        // see a closed channel, and `published()` can read what it sent.
        *state.0.held.lock().await = Some(rx);
        Ok(state)
    }

    /// Everything the handlers have published so far, or `None` on a state
    /// that is not from [`ApiState::for_tests`] — the real service's receiver
    /// belongs to the task that owns the `Bus`.
    ///
    /// `None` rather than an empty list: "nothing was published" and "you
    /// cannot see what was published" are different answers, and a test that
    /// confused them would pass without checking anything.
    pub async fn published(&self) -> Option<Vec<Publish>> {
        self.0.held.lock().await.as_mut().map(OutboxRx::drain)
    }
}
