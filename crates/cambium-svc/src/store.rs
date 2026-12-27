//! `cambium.db`: zones, their state, approvals and the site switches
//! (HUB-026, spec 05).
//!
//! Two things here outlive a restart for reasons worth stating:
//!
//! * **Zone state** carries the daily watering counter. Losing it would let a
//!   zone spend its budget again after every reboot — Seed's half of the daily
//!   limit, the mirror of Heartwood's `max_daily_s`.
//! * **Hold** is a person's instruction to stop. A hub that resumed watering
//!   because it rebooted would be ignoring them (PRD-012).
//!
//! Approvals are the opposite case: they expire after 12 hours whether or not
//! the hub restarted. An approval is someone answering "yes, water that now",
//! and honouring it a week later is not what Ask mode promises.

use std::path::Path;

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row as _, SqlitePool};
use tendrix_seed::time::{Secs, Ts, HOUR};
use tendrix_seed::zone::{ZoneConfig, ZoneState};
use tendrix_seed::{Almanac, PlantProfile, ZoneId};

/// HUB-026: how long a person's approval stands.
pub const APPROVAL_TTL_S: Secs = 12 * HOUR;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("cambium database: {0}")]
    Db(#[from] sqlx::Error),
    #[error("{path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("stored {what} is unreadable: {source}")]
    Corrupt {
        what: &'static str,
        #[source]
        source: serde_json::Error,
    },
    #[error("stored plant profile is invalid: {0}")]
    Profile(String),
}

/// Cambium's own database.
#[derive(Debug, Clone)]
pub struct Store {
    pool: SqlitePool,
}

impl Store {
    /// # Errors
    /// If the directory cannot be created or the schema cannot be applied.
    pub async fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir).map_err(|source| StoreError::Io {
                    path: dir.display().to_string(),
                    source,
                })?;
            }
        }
        let opts = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
            .synchronous(sqlx::sqlite::SqliteSynchronous::Full);
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(opts)
            .await?;
        let me = Self { pool };
        me.migrate().await?;
        Ok(me)
    }

    async fn migrate(&self) -> Result<(), StoreError> {
        // Config and state are stored as JSON rather than exploded into
        // columns. They are read and written whole, never queried by field, and
        // serde already round-trips them (P1-T01) — so a column per field would
        // be a migration to maintain for no query it enables.
        for statement in [
            "CREATE TABLE IF NOT EXISTS zone (
                 id     INTEGER PRIMARY KEY,
                 config TEXT NOT NULL
             )",
            "CREATE TABLE IF NOT EXISTS profile (
                 key     TEXT PRIMARY KEY,
                 profile TEXT NOT NULL
             )",
            "CREATE TABLE IF NOT EXISTS zone_state (
                 id    INTEGER PRIMARY KEY,
                 state TEXT NOT NULL
             )",
            "CREATE TABLE IF NOT EXISTS approval (
                 zone       INTEGER PRIMARY KEY,
                 granted_at INTEGER NOT NULL
             )",
            "CREATE TABLE IF NOT EXISTS site_switch (
                 name  TEXT PRIMARY KEY,
                 value TEXT
             )",
        ] {
            sqlx::query(statement).execute(&self.pool).await?;
        }
        Ok(())
    }

    // --- zones ------------------------------------------------------------

    /// # Errors
    /// If the zone cannot be encoded or written.
    pub async fn save_zone(&self, zone: &ZoneConfig) -> Result<(), StoreError> {
        let json = serde_json::to_string(zone).map_err(|source| StoreError::Corrupt {
            what: "zone config",
            source,
        })?;
        sqlx::query(
            "INSERT INTO zone (id, config) VALUES (?, ?)
             ON CONFLICT (id) DO UPDATE SET config = excluded.config",
        )
        .bind(i64::from(zone.id.0))
        .bind(json)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// # Errors
    /// If a stored zone cannot be read back.
    pub async fn zones(&self) -> Result<Vec<ZoneConfig>, StoreError> {
        let rows = sqlx::query("SELECT config FROM zone ORDER BY id")
            .fetch_all(&self.pool)
            .await?;
        rows.into_iter()
            .map(|r| {
                let json: String = r.try_get("config")?;
                serde_json::from_str(&json).map_err(|source| StoreError::Corrupt {
                    what: "zone config",
                    source,
                })
            })
            .collect()
    }

    /// # Errors
    /// If the delete fails.
    pub async fn delete_zone(&self, zone: ZoneId) -> Result<(), StoreError> {
        for table in ["zone", "zone_state"] {
            sqlx::query(&format!("DELETE FROM {table} WHERE id = ?"))
                .bind(i64::from(zone.0))
                .execute(&self.pool)
                .await?;
        }
        sqlx::query("DELETE FROM approval WHERE zone = ?")
            .bind(i64::from(zone.0))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    // --- plant profiles (PRD-016) -----------------------------------------

    /// # Errors
    /// If the profile cannot be encoded or written.
    pub async fn save_profile(&self, profile: &PlantProfile) -> Result<(), StoreError> {
        let json = serde_json::to_string(profile).map_err(|source| StoreError::Corrupt {
            what: "plant profile",
            source,
        })?;
        sqlx::query(
            "INSERT INTO profile (key, profile) VALUES (?, ?)
             ON CONFLICT (key) DO UPDATE SET profile = excluded.profile",
        )
        .bind(profile.key.as_ref())
        .bind(json)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The built-in profiles with this site's own in place of them.
    ///
    /// # Errors
    /// If a stored profile cannot be read back.
    pub async fn almanac(&self) -> Result<Almanac, StoreError> {
        let mut almanac = Almanac::builtin();
        for row in sqlx::query("SELECT profile FROM profile ORDER BY key")
            .fetch_all(&self.pool)
            .await?
        {
            let json: String = row.try_get("profile")?;
            let profile = serde_json::from_str(&json).map_err(|source| StoreError::Corrupt {
                what: "plant profile",
                source,
            })?;
            almanac.upsert(profile).map_err(StoreError::Profile)?;
        }
        Ok(almanac)
    }

    // --- zone state -------------------------------------------------------

    /// # Errors
    /// If the state cannot be encoded or written.
    pub async fn save_state(&self, zone: ZoneId, state: &ZoneState) -> Result<(), StoreError> {
        let json = serde_json::to_string(state).map_err(|source| StoreError::Corrupt {
            what: "zone state",
            source,
        })?;
        sqlx::query(
            "INSERT INTO zone_state (id, state) VALUES (?, ?)
             ON CONFLICT (id) DO UPDATE SET state = excluded.state",
        )
        .bind(i64::from(zone.0))
        .bind(json)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// # Errors
    /// If the stored state cannot be read back.
    pub async fn state(&self, zone: ZoneId) -> Result<Option<ZoneState>, StoreError> {
        let row = sqlx::query("SELECT state FROM zone_state WHERE id = ?")
            .bind(i64::from(zone.0))
            .fetch_optional(&self.pool)
            .await?;
        match row {
            None => Ok(None),
            Some(r) => {
                let json: String = r.try_get("state")?;
                serde_json::from_str(&json)
                    .map(Some)
                    .map_err(|source| StoreError::Corrupt {
                        what: "zone state",
                        source,
                    })
            }
        }
    }

    // --- approvals (HUB-026) ----------------------------------------------

    /// Records a person's approval for one zone.
    ///
    /// # Errors
    /// If the write fails.
    pub async fn approve(&self, zone: ZoneId, now: Ts) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO approval (zone, granted_at) VALUES (?, ?)
             ON CONFLICT (zone) DO UPDATE SET granted_at = excluded.granted_at",
        )
        .bind(i64::from(zone.0))
        .bind(as_i64(now))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Whether this zone has an approval that is still inside its 12 hours.
    ///
    /// # Errors
    /// If the query fails.
    pub async fn is_approved(&self, zone: ZoneId, now: Ts) -> Result<bool, StoreError> {
        let row = sqlx::query("SELECT granted_at FROM approval WHERE zone = ?")
            .bind(i64::from(zone.0))
            .fetch_optional(&self.pool)
            .await?;
        let Some(row) = row else { return Ok(false) };
        let granted = row.try_get::<i64, _>("granted_at")?;
        Ok(as_i64(now).saturating_sub(granted) < as_i64(Ts(APPROVAL_TTL_S)))
    }

    /// Spends an approval, so Ask mode asks again next time.
    ///
    /// # Errors
    /// If the delete fails.
    pub async fn consume_approval(&self, zone: ZoneId) -> Result<(), StoreError> {
        sqlx::query("DELETE FROM approval WHERE zone = ?")
            .bind(i64::from(zone.0))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Removes approvals that have expired, so the table does not grow forever.
    ///
    /// # Errors
    /// If the delete fails.
    pub async fn sweep_approvals(&self, now: Ts) -> Result<u64, StoreError> {
        let cutoff = as_i64(now).saturating_sub(as_i64(Ts(APPROVAL_TTL_S)));
        let r = sqlx::query("DELETE FROM approval WHERE granted_at <= ?")
            .bind(cutoff)
            .execute(&self.pool)
            .await?;
        Ok(r.rows_affected())
    }

    // --- site switches ----------------------------------------------------

    async fn switch(&self, name: &str) -> Result<Option<String>, StoreError> {
        let row = sqlx::query("SELECT value FROM site_switch WHERE name = ?")
            .bind(name)
            .fetch_optional(&self.pool)
            .await?;
        Ok(match row {
            Some(r) => r.try_get::<Option<String>, _>("value")?,
            None => None,
        })
    }

    async fn set_switch(&self, name: &str, value: Option<String>) -> Result<(), StoreError> {
        match value {
            Some(v) => {
                sqlx::query(
                    "INSERT INTO site_switch (name, value) VALUES (?, ?)
                     ON CONFLICT (name) DO UPDATE SET value = excluded.value",
                )
                .bind(name)
                .bind(v)
                .execute(&self.pool)
                .await?;
            }
            None => {
                sqlx::query("DELETE FROM site_switch WHERE name = ?")
                    .bind(name)
                    .execute(&self.pool)
                    .await?;
            }
        }
        Ok(())
    }

    /// When the hold ends, or `None` if the site is not on hold.
    ///
    /// A hold with no end time is stored as `0`: "until a person resumes".
    ///
    /// # Errors
    /// If the query fails.
    pub async fn hold(&self) -> Result<Option<Ts>, StoreError> {
        Ok(self
            .switch("hold")
            .await?
            .and_then(|v| v.parse::<u64>().ok())
            .map(Ts))
    }

    /// # Errors
    /// If the write fails.
    pub async fn set_hold(&self, until: Option<Ts>) -> Result<(), StoreError> {
        self.set_switch("hold", until.map(|t| t.0.to_string()))
            .await
    }

    /// # Errors
    /// If the query fails.
    pub async fn away(&self) -> Result<bool, StoreError> {
        Ok(self.switch("away").await?.as_deref() == Some("1"))
    }

    /// # Errors
    /// If the write fails.
    pub async fn set_away(&self, away: bool) -> Result<(), StoreError> {
        self.set_switch("away", away.then(|| "1".to_owned())).await
    }

    /// The connection pool, for callers that need their own statements.
    #[must_use]
    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }
}

fn as_i64(t: Ts) -> i64 {
    i64::try_from(t.0).unwrap_or(i64::MAX)
}
