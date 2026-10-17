//! The weather outlook on its way from Canopy to Cambium (HUB-054).
//!
//! Canopy publishes a retained `WeatherOutlook` on
//! `canopy/<site>/down/weather`. The hub republishes it on
//! [`LOCAL_TOPIC`], retained, where Cambium reads it (HUB-022) and
//! applies HUB-027's six-hour rule.
//!
//! Mostly plumbing, with one decision that is not: **what not to pass
//! on.** The outlook is the only input to Tendrix that can stop watering
//! happening at all — `RainExpected` is a hold — so an outlook that says
//! rain and never expires is a garden that is never watered. DEC-020
//! came from six days of wrong forecasts; the cases refused below are
//! the same mistake made with a clock instead of a forecaster.

use prost::Message as _;
use tendrix_genome::v1 as pb;

/// Where Cambium reads it (HUB-022, HUB-027). Retained, so a Cambium
/// that restarts has an outlook before the next hour's arrives.
pub const LOCAL_TOPIC: &str = "hub/weather";

/// The oldest outlook worth republishing, in seconds.
///
/// The same six hours as `cambium_svc::WEATHER_STALE_S`, and the same
/// number for a sharper reason here. Cambium times staleness from when
/// *it* received the message, so a retained one is stamped fresh every
/// time Cambium restarts: a stale outlook that reaches `hub/weather`
/// does not expire, it becomes permanent. Refusing it here is what
/// keeps the retained message from outliving its usefulness.
pub const MAX_AGE_S: u64 = 6 * 60 * 60;

/// How far ahead of the hub's clock Canopy's may be, in seconds.
///
/// Two machines, two clocks, and no NTP guarantee on either. Five
/// minutes covers ordinary drift. Beyond it the timestamp is not skew
/// but a wrong clock, and an outlook from the future is the one that
/// never goes stale.
pub const MAX_SKEW_S: u64 = 5 * 60;

/// Why an outlook was not passed on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// Not a `WeatherOutlook`.
    Malformed,
    /// Older than [`MAX_AGE_S`]. Usually a Canopy that has stopped
    /// publishing, which is HUB-027's case — and the hub answers it by
    /// having no outlook rather than a bad one.
    Stale,
    /// Stamped more than [`MAX_SKEW_S`] ahead. A clock is wrong
    /// somewhere, and this is the shape that does lasting damage.
    FromTheFuture,
    /// Not newer than the one already held — the retained message
    /// redelivered on reconnect, or a late duplicate. Ordinary.
    NotNewer,
}

impl Refused {
    /// A stable name for a log line and a counter.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Refused::Malformed => "malformed",
            Refused::Stale => "stale",
            Refused::FromTheFuture => "from_the_future",
            Refused::NotNewer => "not_newer",
        }
    }
}

/// What the hub knows about the weather.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outlook {
    /// When Canopy made the forecast, in Unix seconds.
    pub at: u64,
    pub rain_next_12h_mm: f32,
    pub max_temp_next_24h_c: Option<f32>,
}

/// The hub's end of HUB-054.
#[derive(Debug, Default)]
pub struct Weather {
    latest: Option<Outlook>,
}

impl Weather {
    /// The outlook currently held, if any.
    #[must_use]
    pub const fn latest(&self) -> Option<Outlook> {
        self.latest
    }

    /// Takes an outlook from `down/weather`.
    ///
    /// On success, returns the bytes to publish on [`LOCAL_TOPIC`]
    /// retained — the ones that arrived, unchanged. Not re-encoded from
    /// the decoded struct: `at` is what Cambium's staleness rule reads,
    /// and a field this build does not know about is one a later
    /// Cambium might. Passing the payload through cannot drop either.
    ///
    /// # Errors
    /// [`Refused`], with the reason. Every one of them means "keep the
    /// outlook you have", which for a hub with none means HUB-027's
    /// unknown: no rain skip, no heat boost, water on the schedule.
    pub fn accept(&mut self, raw: &[u8], now: u64) -> Result<Vec<u8>, Refused> {
        let wire = pb::WeatherOutlook::decode(raw).map_err(|_| Refused::Malformed)?;

        if wire.at > now.saturating_add(MAX_SKEW_S) {
            return Err(Refused::FromTheFuture);
        }
        if now.saturating_sub(wire.at) > MAX_AGE_S {
            return Err(Refused::Stale);
        }
        if self.latest.is_some_and(|held| wire.at <= held.at) {
            return Err(Refused::NotNewer);
        }

        self.latest = Some(Outlook {
            at: wire.at,
            rain_next_12h_mm: wire.rain_next_12h_mm,
            max_temp_next_24h_c: wire.max_temp_next_24h_c,
        });
        Ok(raw.to_vec())
    }
}
