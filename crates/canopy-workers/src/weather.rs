//! The weather outlook, per site (CLD-004, HUB-027).
//!
//! Open-Meteo, hourly, no API key. What comes back is arithmetic —
//! twelve hours of rain and twenty-four of temperature — and what goes
//! out is a `WeatherOutlook` on each site's retained `down/weather`.
//!
//! The decision worth attention is **when not to publish**. The topic is
//! retained, so the last message stays on it until replaced, and a hub
//! does not stamp what it receives: HUB-027 ages the forecast by the
//! `at` inside the message. Republishing a cached outlook with a fresh
//! timestamp would therefore make a week-old forecast permanently
//! young, and a "rain expected" that holds watering indefinitely.
//!
//! So an outage publishes nothing, and an unchanged forecast publishes
//! nothing: the retained message keeps its own time, which is the whole
//! of the Done-when.

use std::collections::BTreeMap;

use prost::Message as _;
use tendrix_genome::v1 as pb;

/// CLD-004's two windows.
const RAIN_HOURS: usize = 12;
const TEMP_HOURS: usize = 24;

/// What a hub is told about the weather.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outlook {
    /// When the forecast was fetched, in Unix seconds. HUB-027 ages it
    /// by this, so it is the time it was *true*, never the time it was
    /// last republished.
    pub at: u64,
    pub rain_next_12h_mm: f32,
    pub max_temp_next_24h_c: Option<f32>,
}

impl Outlook {
    /// The bytes for `down/weather`.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        pb::WeatherOutlook {
            at: self.at,
            rain_next_12h_mm: self.rain_next_12h_mm,
            max_temp_next_24h_c: self.max_temp_next_24h_c,
        }
        .encode_to_vec()
    }

    /// Whether two forecasts say the same thing, ignoring when they
    /// were made.
    fn says_the_same_as(&self, other: &Self) -> bool {
        let close = |a: f32, b: f32| (a - b).abs() < 0.05;
        close(self.rain_next_12h_mm, other.rain_next_12h_mm)
            && match (self.max_temp_next_24h_c, other.max_temp_next_24h_c) {
                (Some(a), Some(b)) => close(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}

/// Where a site's hub reads it (spec 06 §6.7).
#[must_use]
pub fn topic(site_id: &str) -> String {
    format!("canopy/{site_id}/down/weather")
}

/// Open-Meteo's URL for one place.
///
/// `forecast_days=2` because the temperature window is twenty-four
/// hours and the answer starts at the current hour, so one day is
/// sometimes short.
#[must_use]
pub fn url(lat: f64, lon: f64) -> String {
    format!(
        "https://api.open-meteo.com/v1/forecast\
         ?latitude={lat:.4}&longitude={lon:.4}\
         &hourly=precipitation,temperature_2m&forecast_days=2"
    )
}

/// Reads Open-Meteo's answer.
///
/// `None` for anything that is not a forecast — including an answer
/// with hours but no precipitation. That is not a forecast of no rain;
/// it is an answer we cannot read, and publishing "dry" from it would
/// cancel a rain skip that should have happened.
#[must_use]
pub fn parse(body: &str, at: u64) -> Option<Outlook> {
    let json: serde_json::Value = serde_json::from_str(body).ok()?;
    let hourly = json.get("hourly")?;
    let rain = hourly.get("precipitation")?.as_array()?;
    if rain.is_empty() {
        return None;
    }
    let temp = hourly.get("temperature_2m")?.as_array()?;

    let mm: f64 = rain
        .iter()
        .take(RAIN_HOURS)
        .filter_map(serde_json::Value::as_f64)
        .sum();
    let max = temp
        .iter()
        .take(TEMP_HOURS)
        .filter_map(serde_json::Value::as_f64)
        .fold(f64::NEG_INFINITY, f64::max);

    #[allow(clippy::cast_possible_truncation)]
    Some(Outlook {
        at,
        rain_next_12h_mm: mm as f32,
        max_temp_next_24h_c: max.is_finite().then_some(max as f32),
    })
}

/// What has been published per site, so that nothing is published twice.
#[derive(Debug, Default)]
pub struct Cache {
    latest: BTreeMap<String, Outlook>,
    /// When each site was last *asked about*, successfully or not.
    ///
    /// Separate from `latest` on purpose. An outage must not turn into
    /// a request a minute — Open-Meteo has a fair-use policy and no API
    /// key — so a failed attempt counts for the hour just as a
    /// successful one does.
    attempted: BTreeMap<String, u64>,
}

impl Cache {
    /// The outlook currently on a site's topic, if any.
    #[must_use]
    pub fn latest(&self, site_id: &str) -> Option<Outlook> {
        self.latest.get(site_id).copied()
    }

    /// Whether this site should be asked about now.
    ///
    /// A site nobody has asked about is due immediately, which is the
    /// point: the sweep runs often and fetches rarely, so a site
    /// created after the worker started gets an outlook on the next
    /// tick rather than at the next hour. An hourly sweep left one
    /// waiting up to fifty-nine minutes with no outlook at all, and a
    /// hub with no outlook waters as though the forecast were unknown.
    #[must_use]
    pub fn due(&self, site_id: &str, now: u64) -> bool {
        self.attempted
            .get(site_id)
            .is_none_or(|at| now.saturating_sub(*at) >= EVERY.as_secs())
    }

    /// Records that this site has been asked about.
    pub fn attempted(&mut self, site_id: &str, now: u64) {
        self.attempted.insert(site_id.to_owned(), now);
    }

    /// Forgets a site, so the next sweep publishes again.
    ///
    /// For a publish that failed: the outlook was recorded as sent
    /// before the broker took it, and leaving it there would mean the
    /// next sweep saw an unchanged forecast and published nothing —
    /// a hub with no outlook at all until the weather changed.
    pub fn forget(&mut self, site_id: &str) {
        self.latest.remove(site_id);
        self.attempted.remove(site_id);
    }

    /// Takes this hour's reading of a site's forecast and answers with
    /// what to publish, if anything.
    ///
    /// `None` for `fetched` means Open-Meteo could not be read: nothing
    /// is published, and the retained message keeps its own timestamp.
    /// `None` for an unchanged forecast, for the same reason — a write
    /// per site per hour that changes nothing would still reset the age
    /// every hub reads.
    pub fn absorb(&mut self, site_id: &str, fetched: Option<Outlook>) -> Option<Outlook> {
        let fresh = fetched?;
        if let Some(held) = self.latest.get(site_id) {
            if held.says_the_same_as(&fresh) {
                return None;
            }
        }
        self.latest.insert(site_id.to_owned(), fresh);
        Some(fresh)
    }
}

// ---------------------------------------------------------------------------
// The hourly sweep
// ---------------------------------------------------------------------------

/// How often CLD-004 says to look at any one site.
pub const EVERY: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// How often the sweep runs.
///
/// Often, because what it does per site is governed by [`Cache::due`]:
/// a site is asked about once an hour, and a site nobody has asked
/// about yet is asked on the next tick. Sweeping hourly instead left a
/// site created just after a sweep with no outlook for most of an hour.
pub const SWEEP_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// Open-Meteo is a courtesy, not a contract: no API key, and a fair-use
/// policy. One request per site per hour, and a short timeout, so a slow
/// answer delays one site rather than the sweep.
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// Fetches, decides and publishes for every site. Returns how many
/// outlooks reached a topic.
///
/// A site whose fetch or publish fails is logged and skipped; the sweep
/// continues. Its hub keeps the retained outlook it already has, with
/// the timestamp that outlook was made — which is what HUB-027 needs in
/// order to decide the thing is too old to use.
///
/// # Errors
/// Only if the site list cannot be read. Everything per-site is a log
/// line: one unreachable forecast must not stop the other sites.
pub async fn sweep(
    pool: &sqlx::PgPool,
    broker: &crate::downlink::Broker,
    cache: &mut Cache,
    client: &reqwest::Client,
    now: u64,
) -> Result<usize, tendrix_canopy_db::DbError> {
    let sites = tendrix_canopy_db::api::all_sites(pool).await?;
    let mut published = 0;

    for site in sites {
        let id = site.id.to_string();
        if !cache.due(&id, now) {
            continue;
        }
        cache.attempted(&id, now);
        let fetched = match fetch(client, site.lat, site.lon, now).await {
            Ok(o) => o,
            Err(e) => {
                // Not an error for the sweep. The hub keeps what it has.
                tracing::warn!(site = %id, error = %e, "no weather this hour");
                None
            }
        };
        let Some(outlook) = cache.absorb(&id, fetched) else {
            continue;
        };
        // Retained, so a hub that reconnects has an outlook before the
        // next hour's arrives.
        if let Err(e) = broker
            .publish_with(&topic(&id), &outlook.encode(), true)
            .await
        {
            // Dropped from the cache, so the next sweep tries again
            // rather than deciding it has already been published —
            // including the attempt time, or it would wait an hour.
            cache.forget(&id);
            tracing::error!(site = %id, error = %e, "cannot publish the outlook");
            continue;
        }
        published += 1;
    }
    Ok(published)
}

/// One site's forecast, or `None` if Open-Meteo could not be read.
async fn fetch(
    client: &reqwest::Client,
    lat: f64,
    lon: f64,
    now: u64,
) -> Result<Option<Outlook>, reqwest::Error> {
    let body = client
        .get(url(lat, lon))
        .timeout(TIMEOUT)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    Ok(parse(&body, now))
}
