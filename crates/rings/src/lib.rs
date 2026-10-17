//! # Rings — the hub's local history
//!
//! Every telemetry reading, every Heartwood action and every notification, kept
//! on the hub in SQLite (HUB-040). The app's charts, the Garden Report and
//! Pollen's offline replay all read from here.
//!
//! Rings is the only part of the hub allowed to *forget*, which is what makes
//! its rules worth stating carefully:
//!
//! * **Raw readings last 7 days, hourly summaries 400 days** (HUB-041). The
//!   summary is written before the raw rows go, and a raw reading that was never
//!   summarised is never deleted — otherwise a retention run that happened to
//!   overtake the aggregation job would destroy history outright.
//! * **Retention is not optional.** A hub that never prunes fills its disk, and
//!   a full disk stops Heartwood persisting its safety state (HUB-012), which
//!   turns the next restart into a `StateLost` lockout. The history service is
//!   nearer the safety path than it first appears.
//!
//! Rings never decides anything. It stores what it is told and answers
//! questions, so it holds no safety responsibility of its own.

pub mod subscriber;

use std::path::Path;

use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row as _, SqlitePool};
use tendrix_seed::time::{Secs, Ts, DAY, HOUR};
use tendrix_seed::SensorId;

/// HUB-041: raw readings are kept this long, then summarised away.
pub const RAW_RETENTION_S: Secs = 7 * DAY;
/// HUB-041: hourly aggregates and events are kept this long.
pub const SUMMARY_RETENTION_S: Secs = 400 * DAY;

#[derive(Debug, thiserror::Error)]
pub enum RingsError {
    #[error("rings database: {0}")]
    Db(#[from] sqlx::Error),
    #[error("{path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
}

/// What a reading measures.
///
/// The numbers are the on-disk encoding and are **never reused**: a stored
/// database outlives any one build, and renumbering would silently reinterpret
/// a year of history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(i64)]
pub enum ReadingKind {
    Moisture = 1,
    SoilTemp = 2,
    AirTemp = 3,
    Humidity = 4,
    Lux = 5,
    Co2 = 6,
    Flow = 7,
    TankLevel = 8,
    Battery = 9,
    Rssi = 10,
    Leak = 11,
}

impl ReadingKind {
    #[must_use]
    pub const fn code(self) -> i64 {
        self as i64
    }

    /// `None` for a code this build does not know — a database written by a
    /// newer version. Unknown rows are skipped rather than guessed at.
    #[must_use]
    pub const fn from_code(code: i64) -> Option<Self> {
        Some(match code {
            1 => Self::Moisture,
            2 => Self::SoilTemp,
            3 => Self::AirTemp,
            4 => Self::Humidity,
            5 => Self::Lux,
            6 => Self::Co2,
            7 => Self::Flow,
            8 => Self::TankLevel,
            9 => Self::Battery,
            10 => Self::Rssi,
            11 => Self::Leak,
            _ => return None,
        })
    }
}

/// One measurement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    pub sensor: SensorId,
    pub kind: ReadingKind,
    pub at: Ts,
    pub value: f32,
}

/// A point in a query result. At hourly resolution `value` is the mean and
/// `min`/`max` bound it; at raw resolution the bounds are absent and `count` is 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub at: Ts,
    pub value: f32,
    pub min: Option<f32>,
    pub max: Option<f32>,
    pub count: u32,
}

/// A position in the reading stream (HUB-052).
///
/// The triple `reading_ts` orders by, which is a permutation of the
/// table's primary key rather than a surrogate id. An id was the other
/// option and the bigger change: `reading` is `WITHOUT ROWID`, so adding
/// one means a second key on every row for the life of the database.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ReadingCursor {
    pub ts: Ts,
    pub sensor: SensorId,
    pub kind: ReadingKind,
}

impl ReadingCursor {
    /// The position *at* a reading — the one to store once it is sent.
    #[must_use]
    pub const fn of(r: &Reading) -> Self {
        Self {
            ts: r.at,
            sensor: r.sensor,
            kind: r.kind,
        }
    }
}

/// Which series to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    /// Every reading, for the last [`RAW_RETENTION_S`].
    Raw,
    /// Hourly min/mean/max.
    Hourly,
}

/// Something that happened: a Heartwood action, an alarm, a notification.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    /// Assigned on insert; the upload cursor is a position in this sequence.
    pub id: i64,
    pub at: Ts,
    pub source: String,
    pub kind: String,
    /// The encoded Genome message.
    pub body: Vec<u8>,
}

impl Event {
    /// A new event, not yet stored, so its id is not yet known.
    #[must_use]
    pub fn new(at: Ts, source: &str, kind: &str, body: Vec<u8>) -> Self {
        Self {
            id: 0,
            at,
            source: source.to_owned(),
            kind: kind.to_owned(),
            body,
        }
    }
}

/// What one retention run removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RetentionReport {
    pub raw_deleted: u64,
    pub hourly_deleted: u64,
    pub events_deleted: u64,
}

/// The history database.
#[derive(Debug, Clone)]
pub struct Rings {
    pool: SqlitePool,
}

impl Rings {
    /// Opens (or creates) the database at `path` and applies the schema.
    ///
    /// # Errors
    /// If the directory cannot be created or the schema cannot be applied.
    pub async fn open(path: &Path) -> Result<Self, RingsError> {
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir).map_err(|source| RingsError::Io {
                    path: dir.display().to_string(),
                    source,
                })?;
            }
        }
        let opts = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(true)
            // WAL so a long read (a chart query) does not block the writer
            // taking telemetry (spec 05 §5.4).
            .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
            .synchronous(sqlx::sqlite::SqliteSynchronous::Normal)
            // Two processes write this file: `tendrix-rings` records
            // readings and `tendrix-pollen` advances the upload cursor
            // once a batch has reached Canopy. WAL lets a reader and a
            // writer overlap but still serialises writers, so the loser
            // has to wait rather than fail — a cursor update that
            // returns `SQLITE_BUSY` marks a batch that *did* go out as
            // unsent, and Canopy receives it twice.
            //
            // The same as sqlx's own default, stated rather than
            // inherited: the behaviour only became load-bearing when
            // Pollen became the second writer, and a default nobody
            // chose is one nobody will think to check.
            .busy_timeout(std::time::Duration::from_secs(5));
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(opts)
            .await?;
        let me = Self { pool };
        me.migrate().await?;
        Ok(me)
    }

    async fn migrate(&self) -> Result<(), RingsError> {
        // `WITHOUT ROWID` on the two reading tables: the primary key *is* the
        // row, so this saves both the implicit rowid and a second index, which
        // is most of why HUB-044's 2 GB budget is reachable.
        for statement in [
            "CREATE TABLE IF NOT EXISTS reading (
                 sensor INTEGER NOT NULL,
                 kind   INTEGER NOT NULL,
                 ts     INTEGER NOT NULL,
                 value  REAL    NOT NULL,
                 PRIMARY KEY (sensor, kind, ts)
             ) WITHOUT ROWID",
            "CREATE TABLE IF NOT EXISTS reading_hourly (
                 sensor INTEGER NOT NULL,
                 kind   INTEGER NOT NULL,
                 hour   INTEGER NOT NULL,
                 vmin   REAL    NOT NULL,
                 vavg   REAL    NOT NULL,
                 vmax   REAL    NOT NULL,
                 n      INTEGER NOT NULL,
                 PRIMARY KEY (sensor, kind, hour)
             ) WITHOUT ROWID",
            "CREATE TABLE IF NOT EXISTS event (
                 id     INTEGER PRIMARY KEY AUTOINCREMENT,
                 ts     INTEGER NOT NULL,
                 source TEXT    NOT NULL,
                 kind   TEXT    NOT NULL,
                 body   BLOB    NOT NULL
             )",
            "CREATE INDEX IF NOT EXISTS event_ts ON event (ts)",
            "CREATE TABLE IF NOT EXISTS upload_cursor (
                 stream  TEXT PRIMARY KEY,
                 last_id INTEGER NOT NULL
             ) WITHOUT ROWID",
            // HUB-052 replays oldest first across every sensor, and the
            // primary key is `(sensor, kind, ts)` — the wrong way round
            // for that, so without this a replay is a full sort. The
            // index duplicates the key (it is a permutation of it) and
            // nothing else, which is the cost: roughly a second copy of
            // the key columns, and no copy of `value`.
            "CREATE INDEX IF NOT EXISTS reading_ts ON reading (ts, sensor, kind)",
            // The reading stream's position. Separate from `upload_cursor`
            // rather than bolted onto it: `event` resumes from one integer
            // and `reading` resumes from a triple, and a column named
            // `last_id` holding a timestamp would be a lie on disk.
            "CREATE TABLE IF NOT EXISTS reading_cursor (
                 stream      TEXT    PRIMARY KEY,
                 last_ts     INTEGER NOT NULL,
                 last_sensor INTEGER NOT NULL,
                 last_kind   INTEGER NOT NULL
             ) WITHOUT ROWID",
            // What a time-ordered cursor cannot see on its own.
            //
            // FW-003 lets a device hold twelve unsent readings and send
            // them in a later batch, so a reading can be written *after*
            // the cursor has already passed its timestamp. `last_ts`
            // alone would skip it silently and for ever. Writing a
            // reading behind a stream's cursor therefore queues it here,
            // and `pending_readings` drains this before the main walk.
            "CREATE TABLE IF NOT EXISTS reading_backfill (
                 stream TEXT    NOT NULL,
                 ts     INTEGER NOT NULL,
                 sensor INTEGER NOT NULL,
                 kind   INTEGER NOT NULL,
                 PRIMARY KEY (stream, ts, sensor, kind)
             ) WITHOUT ROWID",
        ] {
            sqlx::query(statement).execute(&self.pool).await?;
        }
        Ok(())
    }

    // --- writing ----------------------------------------------------------

    /// Stores a reading. Storing the same `(sensor, kind, at)` again replaces
    /// it rather than adding a row: a device retrying an unacknowledged report
    /// (FW-003) must not skew the hourly average.
    ///
    /// # Errors
    /// If the write fails.
    pub async fn record_reading(&self, r: Reading) -> Result<(), RingsError> {
        let (sensor, kind, ts) = (i64::from(r.sensor.0), r.kind.code(), as_i64(r.at));
        let mut tx = self.pool.begin().await?;

        // Insert and update as two statements rather than one upsert,
        // because the backfill below needs to know which happened and an
        // upsert reports the same `changes()` either way. The common path
        // — a reading nobody has seen — is still one statement.
        let inserted = sqlx::query(
            "INSERT INTO reading (sensor, kind, ts, value) VALUES (?, ?, ?, ?)
             ON CONFLICT (sensor, kind, ts) DO NOTHING",
        )
        .bind(sensor)
        .bind(kind)
        .bind(ts)
        .bind(f64::from(r.value))
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0;

        if !inserted {
            // A device retrying an unacknowledged report (FW-003). The
            // value is refreshed so the hourly average is not skewed, and
            // nothing else changes: this key is not new.
            sqlx::query("UPDATE reading SET value = ? WHERE sensor = ? AND kind = ? AND ts = ?")
                .bind(f64::from(r.value))
                .bind(sensor)
                .bind(kind)
                .bind(ts)
                .execute(&mut *tx)
                .await?;
        }

        // A reading written behind a stream's cursor would never be
        // walked again (FW-003 — a device sending what it held), so it is
        // queued explicitly. One statement and no round trip: it inserts
        // nothing when no cursor has gone past, which is every reading
        // arriving in order.
        //
        // `>=`, not `>`: a cursor sitting exactly on this key means the
        // key has already been uploaded, and a device re-sending it
        // (FW-003 again, retrying an unacknowledged report) must not make
        // it pending a second time.
        if inserted {
            sqlx::query(
                "INSERT INTO reading_backfill (stream, ts, sensor, kind)
                 SELECT stream, ?, ?, ? FROM reading_cursor
                 WHERE (last_ts, last_sensor, last_kind) >= (?, ?, ?)
                 ON CONFLICT DO NOTHING",
            )
            .bind(ts)
            .bind(sensor)
            .bind(kind)
            .bind(ts)
            .bind(sensor)
            .bind(kind)
            .execute(&mut *tx)
            .await?;
        }

        tx.commit().await?;
        Ok(())
    }

    /// Stores an event and returns its id.
    ///
    /// # Errors
    /// If the write fails.
    pub async fn record_event(&self, e: &Event) -> Result<i64, RingsError> {
        let row = sqlx::query(
            "INSERT INTO event (ts, source, kind, body) VALUES (?, ?, ?, ?) RETURNING id",
        )
        .bind(i64::try_from(e.at.0).unwrap_or(i64::MAX))
        .bind(&e.source)
        .bind(&e.kind)
        .bind(&e.body)
        .fetch_one(&self.pool)
        .await?;
        Ok(row.try_get::<i64, _>("id")?)
    }

    // --- reading ----------------------------------------------------------

    /// Readings for one series in `[from, to)`, oldest first.
    ///
    /// # Errors
    /// If the query fails.
    pub async fn readings(
        &self,
        sensor: SensorId,
        kind: ReadingKind,
        from: Ts,
        to: Ts,
        resolution: Resolution,
    ) -> Result<Vec<Point>, RingsError> {
        let (from, to) = (as_i64(from), as_i64(to));
        let rows = match resolution {
            Resolution::Raw => sqlx::query(
                "SELECT ts, value FROM reading
                     WHERE sensor = ? AND kind = ? AND ts >= ? AND ts < ?
                     ORDER BY ts",
            )
            .bind(i64::from(sensor.0))
            .bind(kind.code())
            .bind(from)
            .bind(to)
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .map(|r| {
                Ok(Point {
                    at: Ts(r.try_get::<i64, _>("ts")? as u64),
                    value: r.try_get::<f64, _>("value")? as f32,
                    min: None,
                    max: None,
                    count: 1,
                })
            })
            .collect::<Result<Vec<_>, sqlx::Error>>()?,
            Resolution::Hourly => sqlx::query(
                "SELECT hour, vmin, vavg, vmax, n FROM reading_hourly
                 WHERE sensor = ? AND kind = ? AND hour >= ? AND hour < ?
                 ORDER BY hour",
            )
            .bind(i64::from(sensor.0))
            .bind(kind.code())
            .bind(from)
            .bind(to)
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .map(|r| {
                Ok(Point {
                    at: Ts(r.try_get::<i64, _>("hour")? as u64),
                    value: r.try_get::<f64, _>("vavg")? as f32,
                    min: Some(r.try_get::<f64, _>("vmin")? as f32),
                    max: Some(r.try_get::<f64, _>("vmax")? as f32),
                    count: r.try_get::<i64, _>("n")? as u32,
                })
            })
            .collect::<Result<Vec<_>, sqlx::Error>>()?,
        };
        Ok(rows)
    }

    /// Events in `[from, to)`, oldest first, optionally filtered by kind.
    ///
    /// # Errors
    /// If the query fails.
    pub async fn events(
        &self,
        from: Ts,
        to: Ts,
        kind: Option<&str>,
    ) -> Result<Vec<Event>, RingsError> {
        let sql = if kind.is_some() {
            "SELECT id, ts, source, kind, body FROM event
             WHERE ts >= ? AND ts < ? AND kind = ? ORDER BY ts, id"
        } else {
            "SELECT id, ts, source, kind, body FROM event
             WHERE ts >= ? AND ts < ? ORDER BY ts, id"
        };
        let mut q = sqlx::query(sql).bind(as_i64(from)).bind(as_i64(to));
        if let Some(k) = kind {
            q = q.bind(k);
        }
        rows_to_events(q.fetch_all(&self.pool).await?)
    }

    // --- aggregation and retention ----------------------------------------

    /// Summarises every finished hour that has not been summarised yet, and
    /// returns how many hourly rows were written.
    ///
    /// The hour containing `now` is skipped: it is still filling, and an average
    /// over a partial hour would be stored and never revisited.
    ///
    /// # Errors
    /// If the query fails.
    pub async fn aggregate_hourly(&self, now: Ts) -> Result<u64, RingsError> {
        let boundary = as_i64(now) - (as_i64(now) % as_i64(Ts(HOUR)));
        // Recomputing an hour from its raw rows makes the job idempotent: a
        // second run over the same hour overwrites with the same numbers rather
        // than adding to them.
        let result = sqlx::query(
            "INSERT INTO reading_hourly (sensor, kind, hour, vmin, vavg, vmax, n)
             SELECT sensor, kind, (ts / ?) * ?, MIN(value), AVG(value), MAX(value), COUNT(*)
             FROM reading
             WHERE ts < ?
             GROUP BY sensor, kind, ts / ?
             ON CONFLICT (sensor, kind, hour) DO UPDATE SET
                 vmin = excluded.vmin, vavg = excluded.vavg,
                 vmax = excluded.vmax, n = excluded.n",
        )
        .bind(as_i64(Ts(HOUR)))
        .bind(as_i64(Ts(HOUR)))
        .bind(boundary)
        .bind(as_i64(Ts(HOUR)))
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected())
    }

    /// Applies HUB-041's retention.
    ///
    /// A raw reading is deleted only once its hour has an aggregate row. If the
    /// aggregation job has not run — because the hub was off, or it failed — the
    /// raw rows stay and the disk grows, which is the better failure: the
    /// alternative deletes history that was never summarised.
    ///
    /// # Errors
    /// If a delete fails.
    pub async fn apply_retention(&self, now: Ts) -> Result<RetentionReport, RingsError> {
        let raw_before = as_i64(now).saturating_sub(as_i64(Ts(RAW_RETENTION_S)));
        let summary_before = as_i64(now).saturating_sub(as_i64(Ts(SUMMARY_RETENTION_S)));

        let raw = sqlx::query(
            "DELETE FROM reading
             WHERE ts < ?
               AND EXISTS (
                 SELECT 1 FROM reading_hourly h
                 WHERE h.sensor = reading.sensor AND h.kind = reading.kind
                   AND h.hour = (reading.ts / ?) * ?
               )",
        )
        .bind(raw_before)
        .bind(as_i64(Ts(HOUR)))
        .bind(as_i64(Ts(HOUR)))
        .execute(&self.pool)
        .await?;

        let hourly = sqlx::query("DELETE FROM reading_hourly WHERE hour < ?")
            .bind(summary_before)
            .execute(&self.pool)
            .await?;
        let events = sqlx::query("DELETE FROM event WHERE ts < ?")
            .bind(summary_before)
            .execute(&self.pool)
            .await?;

        Ok(RetentionReport {
            raw_deleted: raw.rows_affected(),
            hourly_deleted: hourly.rows_affected(),
            events_deleted: events.rows_affected(),
        })
    }

    // --- upload cursors (HUB-043) -----------------------------------------

    /// The last event id this stream has uploaded. Zero before anything has.
    ///
    /// # Errors
    /// If the query fails.
    pub async fn upload_cursor(&self, stream: &str) -> Result<i64, RingsError> {
        let row = sqlx::query("SELECT last_id FROM upload_cursor WHERE stream = ?")
            .bind(stream)
            .fetch_optional(&self.pool)
            .await?;
        Ok(match row {
            Some(r) => r.try_get::<i64, _>("last_id")?,
            None => 0,
        })
    }

    /// Advances a stream's cursor.
    ///
    /// # Errors
    /// If the write fails.
    pub async fn set_upload_cursor(&self, stream: &str, last_id: i64) -> Result<(), RingsError> {
        sqlx::query(
            "INSERT INTO upload_cursor (stream, last_id) VALUES (?, ?)
             ON CONFLICT (stream) DO UPDATE SET last_id = excluded.last_id",
        )
        .bind(stream)
        .bind(last_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The next events this stream has not uploaded, oldest first, at most
    /// `limit` (HUB-052 replays oldest first and rate-limited).
    ///
    /// # Errors
    /// If the query fails.
    pub async fn pending_events(&self, stream: &str, limit: u32) -> Result<Vec<Event>, RingsError> {
        let cursor = self.upload_cursor(stream).await?;
        let rows = sqlx::query(
            "SELECT id, ts, source, kind, body FROM event
             WHERE id > ? ORDER BY id LIMIT ?",
        )
        .bind(cursor)
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;
        rows_to_events(rows)
    }

    // --- the reading stream (HUB-052) -------------------------------------

    /// Where `stream` has uploaded to, or `None` if it never has.
    ///
    /// # Errors
    /// If the query fails.
    pub async fn reading_cursor(&self, stream: &str) -> Result<Option<ReadingCursor>, RingsError> {
        let row = sqlx::query(
            "SELECT last_ts, last_sensor, last_kind FROM reading_cursor WHERE stream = ?",
        )
        .bind(stream)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else { return Ok(None) };
        let (Ok(ts), Ok(sensor), Ok(kind)) = (
            row.try_get::<i64, _>("last_ts"),
            row.try_get::<i64, _>("last_sensor"),
            row.try_get::<i64, _>("last_kind"),
        ) else {
            return Ok(None);
        };
        Ok(ReadingKind::from_code(kind).map(|kind| ReadingCursor {
            ts: Ts(u64::try_from(ts).unwrap_or(0)),
            sensor: SensorId(u16::try_from(sensor).unwrap_or(0)),
            kind,
        }))
    }

    /// Records that `stream` has uploaded everything up to and including
    /// `at`, and forgets any backfill entry that covers.
    ///
    /// **Monotonic.** A position earlier than the one already stored
    /// leaves the cursor alone and only clears the backfill. It has to
    /// be: a batch drained entirely from the backfill ends on an *old*
    /// reading, and writing that position back would rewind the stream
    /// and re-upload everything after it. A caller advancing the cursor
    /// to the last row of each batch — the obvious thing to write — would
    /// resend the whole history every time a device delivered what it had
    /// been holding.
    ///
    /// # Errors
    /// If the write fails.
    pub async fn set_reading_cursor(
        &self,
        stream: &str,
        at: ReadingCursor,
    ) -> Result<(), RingsError> {
        let (ts, sensor, kind) = (as_i64(at.ts), i64::from(at.sensor.0), at.kind.code());
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO reading_cursor (stream, last_ts, last_sensor, last_kind)
             VALUES (?, ?, ?, ?)
             ON CONFLICT (stream) DO UPDATE
               SET last_ts = excluded.last_ts,
                   last_sensor = excluded.last_sensor,
                   last_kind = excluded.last_kind
             WHERE (excluded.last_ts, excluded.last_sensor, excluded.last_kind)
                 > (reading_cursor.last_ts, reading_cursor.last_sensor,
                    reading_cursor.last_kind)",
        )
        .bind(stream)
        .bind(ts)
        .bind(sensor)
        .bind(kind)
        .execute(&mut *tx)
        .await?;
        // Everything queued at or before the new position has now been
        // sent. Dropped here rather than when the batch is read, so a
        // batch that never reaches Canopy is still pending next time.
        sqlx::query(
            "DELETE FROM reading_backfill
             WHERE stream = ? AND (ts, sensor, kind) <= (?, ?, ?)",
        )
        .bind(stream)
        .bind(ts)
        .bind(sensor)
        .bind(kind)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The next readings `stream` has not uploaded, oldest first, at most
    /// `limit` of them (HUB-052).
    ///
    /// Two sources in one ordered answer: readings that arrived behind
    /// the cursor (FW-003 — a device sending what it was holding) and the
    /// walk forward from the cursor. Merged by `(ts, sensor, kind)`, so
    /// the caller sees one oldest-first stream and never needs to know
    /// there were two.
    ///
    /// # Errors
    /// If the query fails.
    pub async fn pending_readings(
        &self,
        stream: &str,
        limit: u32,
    ) -> Result<Vec<Reading>, RingsError> {
        let (ts, sensor, kind) = match self.reading_cursor(stream).await? {
            Some(c) => (as_i64(c.ts), i64::from(c.sensor.0), c.kind.code()),
            // Nothing uploaded yet: start before every possible key.
            None => (i64::MIN, i64::MIN, i64::MIN),
        };
        let rows = sqlx::query(
            "SELECT ts, sensor, kind, value FROM reading
             WHERE (ts, sensor, kind) > (?, ?, ?)
                OR (ts, sensor, kind) IN
                   (SELECT ts, sensor, kind FROM reading_backfill WHERE stream = ?)
             ORDER BY ts, sensor, kind
             LIMIT ?",
        )
        .bind(ts)
        .bind(sensor)
        .bind(kind)
        .bind(stream)
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;

        Ok(rows
            .iter()
            .filter_map(|row| {
                let (Ok(ts), Ok(sensor), Ok(kind), Ok(value)) = (
                    row.try_get::<i64, _>("ts"),
                    row.try_get::<i64, _>("sensor"),
                    row.try_get::<i64, _>("kind"),
                    row.try_get::<f64, _>("value"),
                ) else {
                    return None;
                };
                Some(Reading {
                    sensor: SensorId(u16::try_from(sensor).unwrap_or(0)),
                    kind: ReadingKind::from_code(kind)?,
                    at: Ts(u64::try_from(ts).unwrap_or(0)),
                    #[allow(clippy::cast_possible_truncation)]
                    value: value as f32,
                })
            })
            .collect())
    }

    /// The database file's size on disk, for HUB-044.
    ///
    /// # Errors
    /// If the query fails.
    pub async fn size_bytes(&self) -> Result<u64, RingsError> {
        let row = sqlx::query(
            "SELECT page_count * page_size AS bytes FROM pragma_page_count(), pragma_page_size()",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(row.try_get::<i64, _>("bytes")? as u64)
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

fn rows_to_events(rows: Vec<sqlx::sqlite::SqliteRow>) -> Result<Vec<Event>, RingsError> {
    rows.into_iter()
        .map(|r| {
            Ok(Event {
                id: r.try_get::<i64, _>("id")?,
                at: Ts(r.try_get::<i64, _>("ts")? as u64),
                source: r.try_get::<String, _>("source")?,
                kind: r.try_get::<String, _>("kind")?,
                body: r.try_get::<Vec<u8>, _>("body")?,
            })
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()
        .map_err(RingsError::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On-disk codes are a compatibility surface: a stored database outlives
    /// any one build, so renumbering would reinterpret a year of history.
    #[test]
    fn reading_kind_codes_are_stable_and_round_trip() {
        for (kind, code) in [
            (ReadingKind::Moisture, 1),
            (ReadingKind::SoilTemp, 2),
            (ReadingKind::AirTemp, 3),
            (ReadingKind::Humidity, 4),
            (ReadingKind::Lux, 5),
            (ReadingKind::Co2, 6),
            (ReadingKind::Flow, 7),
            (ReadingKind::TankLevel, 8),
            (ReadingKind::Battery, 9),
            (ReadingKind::Rssi, 10),
            (ReadingKind::Leak, 11),
        ] {
            assert_eq!(kind.code(), code, "{kind:?} changed its on-disk code");
            assert_eq!(ReadingKind::from_code(code), Some(kind));
        }
    }

    /// A database written by a newer build may hold codes this one has never
    /// seen. Skipping them is right; guessing is not.
    #[test]
    fn an_unknown_code_is_not_guessed() {
        assert_eq!(ReadingKind::from_code(0), None);
        assert_eq!(ReadingKind::from_code(99), None);
        assert_eq!(ReadingKind::from_code(-1), None);
    }
}
