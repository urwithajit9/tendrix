//! The JSON resource model (HUB-062, spec 07 §7.4).
//!
//! These types exist **instead of** serializing the domain types, and that is
//! the whole design. `tendrix_seed::Mode` serializes as `"Auto"`; this API
//! promises `"auto"`, and `tendrix_seed::msg::Alarm` serializes as
//! `{"Leak":{"sensor":1}}` where the app wants `{"kind":"leak","sensor":1}`.
//! Binding the wire to the domain types would mean a refactor in `seed` — a
//! crate with no idea this API exists — silently breaking the phone in
//! someone's pocket and the Home Assistant integration in their house.
//!
//! **Canopy serves the same shapes** (spec 07 §7.4) so the app and the HA
//! integration cannot tell which they are talking to (HUB-063). Canopy
//! depends on this crate rather than redefining them, and
//! `tendrix-hub-api`'s contract tests are what keep the promise honest.
//!
//! A crate of its own rather than a module inside `tendrix-hub-api`, which
//! is where DEC-025 put it and where it lived until P3-T06. The decision
//! said "defined once", and that still holds — only the file moved. What
//! forced the move is that `canopy-api` would otherwise have had to depend
//! on the whole hub API to reach four hundred lines of structs, dragging
//! mDNS, a TLS listener and the hub's MQTT client into a cloud container
//! that has no use for any of them. `hub-api` re-exports this as `dto`, so
//! nothing on the hub side changed.
//!
//! Conventions, applied throughout: times are Unix seconds, durations end in
//! `_s`, percentages end in `_pct`, and anything the hub does not know is
//! `null` rather than a plausible zero.

use serde::{Deserialize, Serialize};
use tendrix_seed::msg::Alarm;
use tendrix_seed::zone::{Mode, WateringWindow, ZoneConfig, ZoneState};
use tendrix_seed::{ValveId, ZoneId};
use utoipa::ToSchema;

/// A site, with everything a client needs to draw its main screen in one
/// request — the app opens on this, and a round trip per zone over a home
/// network is what makes an app feel slow.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Site {
    pub id: String,
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    pub utc_offset_s: i32,
    /// `null` when the site is not on hold; otherwise when the hold ends, or
    /// `0` for "until a person resumes" (PRD-012).
    pub hold_until: Option<u64>,
    pub away: bool,
    pub zones: Vec<Zone>,
    pub devices: Vec<Device>,
    pub safety: Safety,
}

/// Watch / Ask / Auto, lowercase on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ZoneMode {
    Watch,
    Ask,
    Auto,
}

impl From<Mode> for ZoneMode {
    fn from(m: Mode) -> Self {
        match m {
            Mode::Watch => Self::Watch,
            Mode::Ask => Self::Ask,
            Mode::Auto => Self::Auto,
        }
    }
}

impl From<ZoneMode> for Mode {
    fn from(m: ZoneMode) -> Self {
        match m {
            ZoneMode::Watch => Self::Watch,
            ZoneMode::Ask => Self::Ask,
            ZoneMode::Auto => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
pub struct Window {
    pub start_hour: u8,
    pub end_hour: u8,
}

impl From<WateringWindow> for Window {
    fn from(w: WateringWindow) -> Self {
        Self {
            start_hour: w.start_hour,
            end_hour: w.end_hour,
        }
    }
}

/// One zone: its configuration and what it is doing now.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Zone {
    pub id: u16,
    pub name: String,
    pub profile_key: String,
    pub valve: u16,
    pub mode: ZoneMode,
    pub outdoor: bool,
    pub windows: Vec<Window>,
    pub pulse_s: u64,
    pub soak_s: u64,
    pub max_daily_s: u64,
    pub stale_after_s: u64,
    pub rain_skip_mm: f32,
    pub heat_boost_at_c: f32,
    pub heat_boost_pct: f32,
    pub fallback: bool,
    /// The sensors whose readings this zone waters by, for the app's chart
    /// (APP-007). Read-only: the hub takes sensor N for zone N until the
    /// zone wizard (APP-005) can assign them.
    #[serde(default)]
    pub sensor_ids: Vec<u32>,
    pub state: ZoneStateView,
}

impl Zone {
    #[must_use]
    pub fn new(config: &ZoneConfig, state: &ZoneState, now: u64) -> Self {
        Self {
            id: config.id.0,
            name: config.name.clone(),
            profile_key: config.profile_key.clone(),
            valve: config.valve.0,
            mode: config.mode.into(),
            outdoor: config.outdoor,
            windows: config.windows.iter().copied().map(Window::from).collect(),
            pulse_s: config.pulse_s,
            soak_s: config.soak_s,
            max_daily_s: config.max_daily_s,
            stale_after_s: config.stale_after_s,
            rain_skip_mm: config.rain_skip_mm,
            heat_boost_at_c: config.heat_boost_at_c,
            heat_boost_pct: config.heat_boost_pct,
            fallback: config.fallback,
            sensor_ids: vec![u32::from(config.id.0)],
            state: ZoneStateView::new(state, config.stale_after_s, now),
        }
    }
}

/// The configuration in a zone, without checking it: Cambium does that.
impl From<&Zone> for ZoneConfig {
    fn from(z: &Zone) -> Self {
        let mut c = Self::new(ZoneId(z.id), &z.name, &z.profile_key, ValveId(z.valve));
        c.mode = z.mode.into();
        c.outdoor = z.outdoor;
        c.windows = z
            .windows
            .iter()
            .map(|w| WateringWindow::new(w.start_hour, w.end_hour))
            .collect();
        c.pulse_s = z.pulse_s;
        c.soak_s = z.soak_s;
        c.max_daily_s = z.max_daily_s;
        c.stale_after_s = z.stale_after_s;
        c.rain_skip_mm = z.rain_skip_mm;
        c.heat_boost_at_c = z.heat_boost_at_c;
        c.heat_boost_pct = z.heat_boost_pct;
        c.fallback = z.fallback;
        c
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
pub struct ZoneStateView {
    /// Volumetric water content, or `null` if this zone has never reported.
    pub moisture_pct: Option<f32>,
    pub moisture_at: Option<u64>,
    /// The last reading is older than the zone's `stale_after_s`, so the app
    /// greys it out rather than showing a day-old number as current (DEC-011).
    pub moisture_stale: bool,
    pub watering_now: bool,
    pub in_cycle: bool,
    /// Ask mode: a person has approved the current proposal (HUB-026).
    pub approved: bool,
    pub watered_today_s: u64,
    pub last_watering_end: Option<u64>,
}

/// Nothing known yet.
///
/// `moisture_stale` is **true**, not false. A zone Canopy has never had a
/// reading for is exactly as unsafe to water on as one whose sensor went
/// quiet two hours ago, and `#[derive(Default)]` would have said the
/// opposite — which is the sort of wrong a client acts on.
impl Default for ZoneStateView {
    fn default() -> Self {
        Self {
            moisture_pct: None,
            moisture_at: None,
            moisture_stale: true,
            watering_now: false,
            in_cycle: false,
            approved: false,
            watered_today_s: 0,
            last_watering_end: None,
        }
    }
}

impl ZoneStateView {
    #[must_use]
    pub fn new(state: &ZoneState, stale_after_s: u64, now: u64) -> Self {
        Self {
            moisture_pct: state.moisture.map(|m| m.pct),
            moisture_at: state.moisture.map(|m| m.at.0),
            moisture_stale: state
                .moisture
                .is_none_or(|m| now.saturating_sub(m.at.0) > stale_after_s),
            watering_now: state.watering_now,
            in_cycle: state.in_cycle,
            approved: state.approved,
            watered_today_s: state.watered_today_s,
            last_watering_end: state.last_watering_end.map(|t| t.0),
        }
    }
}

/// The hub's safety posture, from Heartwood's retained `hub/safety/state`.
///
/// This is what the app's lockout screen reads (APP-009), so `locked_out` being
/// wrong is the difference between a person being told to go and look at their
/// garden and not being told.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct Safety {
    /// The alarm holding the lockout, or `null` if watering is permitted.
    pub locked_out: Option<AlarmView>,
    pub supply_on: bool,
    pub open_valves: Vec<u16>,
    pub wet_sensors: Vec<u16>,
    pub faulted_valves: Vec<u16>,
    /// When Heartwood last published. `null` means hub-api has not heard from
    /// it at all — shown as "unknown", never as "safe".
    pub at: Option<u64>,
}

#[cfg(feature = "genome")]
impl From<&tendrix_genome::v1::SafetyState> for Safety {
    fn from(s: &tendrix_genome::v1::SafetyState) -> Self {
        Self {
            locked_out: s
                .lockout
                .and_then(|a| Alarm::try_from(a).ok())
                .map(AlarmView::from),
            supply_on: s.supply_on,
            open_valves: s.open_valves.iter().map(|v| truncate(v.value)).collect(),
            wet_sensors: s.wet_sensors.iter().map(|v| truncate(v.value)).collect(),
            faulted_valves: s.faulted_valves.iter().map(|v| truncate(v.value)).collect(),
            at: Some(s.at),
        }
    }
}

/// Wire ids are `uint32`; the domain ids are `u16`. A value that does not fit
/// cannot name any valve this hub has, so it is clamped rather than dropped —
/// the list is for display, and silently shortening it would hide an open valve.
#[cfg(feature = "genome")]
fn truncate(v: u32) -> u16 {
    u16::try_from(v).unwrap_or(u16::MAX)
}

/// An alarm, tagged by kind so a client can switch on it without parsing a
/// string it made up.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AlarmView {
    Leak { sensor: u16 },
    UnexpectedFlow { lpm: f32 },
    NoFlow { valve: u16 },
    TankLow { pct: f32 },
    EngineSilent,
    Frost { temp_c: f32 },
    StemUnreachable { valve: u16 },
    GuardOffline { sensor: u16 },
    StateLost,
}

impl From<Alarm> for AlarmView {
    fn from(a: Alarm) -> Self {
        match a {
            Alarm::Leak { sensor } => Self::Leak { sensor: sensor.0 },
            Alarm::UnexpectedFlow { lpm } => Self::UnexpectedFlow { lpm },
            Alarm::NoFlow { valve } => Self::NoFlow { valve: valve.0 },
            Alarm::TankLow { pct } => Self::TankLow { pct },
            Alarm::EngineSilent => Self::EngineSilent,
            Alarm::Frost { temp_c } => Self::Frost { temp_c },
            Alarm::StemUnreachable { valve } => Self::StemUnreachable { valve: valve.0 },
            Alarm::GuardOffline { sensor } => Self::GuardOffline { sensor: sensor.0 },
            Alarm::StateLost => Self::StateLost,
        }
    }
}

/// A Stem or a battery node, from its retained `dev/{id}/info`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub fw_version: String,
    pub last_seen: Option<u64>,
    pub battery_mv: Option<u32>,
    pub rssi_dbm: Option<i32>,
    /// Derived, not reported: a device is online if it was seen inside
    /// [`DEVICE_OFFLINE_S`].
    pub online: bool,
}

/// How long since `last_seen` before a device is shown as offline. Three
/// report intervals (FW-030's 60 s), so one dropped report is not an outage.
pub const DEVICE_OFFLINE_S: u64 = 180;

/// One point of history (HUB-042).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
pub struct Point {
    pub at: u64,
    /// The reading, or the hourly mean.
    pub value: f32,
    /// Present at hourly resolution only.
    pub min: Option<f32>,
    pub max: Option<f32>,
    pub count: u32,
}

/// Behind a feature so that Canopy, which reads its history out of
/// PostgreSQL, does not acquire the hub's SQLite store to get at four
/// struct fields. The conversion belongs next to the type rather than in
/// `rings`, which has no business knowing what the API looks like.
#[cfg(feature = "rings")]
impl From<tendrix_rings::Point> for Point {
    fn from(p: tendrix_rings::Point) -> Self {
        Self {
            at: p.at.0,
            value: p.value,
            min: p.min,
            max: p.max,
            count: p.count,
        }
    }
}

/// A stored event. `body` is the encoded Genome message, base64url'd — the
/// app decodes the kinds it understands and ignores the rest, which is what
/// lets an old app keep working against a newer hub.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Event {
    pub id: i64,
    pub at: u64,
    pub source: String,
    pub kind: String,
    pub body_b64: String,
}

/// A plant profile from the Almanac (PRD-016).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Profile {
    pub key: String,
    pub name: String,
    pub moisture_low: f32,
    pub moisture_high: f32,
    pub temp_min_c: f32,
    pub temp_max_c: f32,
    pub humidity_min: f32,
    pub humidity_max: f32,
}

impl From<&tendrix_seed::almanac::PlantProfile> for Profile {
    fn from(p: &tendrix_seed::almanac::PlantProfile) -> Self {
        Self {
            key: p.key.to_string(),
            name: p.name.to_string(),
            moisture_low: p.moisture_low,
            moisture_high: p.moisture_high,
            temp_min_c: p.temp_min_c,
            temp_max_c: p.temp_max_c,
            humidity_min: p.humidity_min,
            humidity_max: p.humidity_max,
        }
    }
}

impl From<&Profile> for tendrix_seed::PlantProfile {
    fn from(p: &Profile) -> Self {
        Self {
            key: p.key.clone().into(),
            name: p.name.clone().into(),
            moisture_low: p.moisture_low,
            moisture_high: p.moisture_high,
            temp_min_c: p.temp_min_c,
            temp_max_c: p.temp_max_c,
            humidity_min: p.humidity_min,
            humidity_max: p.humidity_max,
        }
    }
}

impl Profile {
    /// Every built-in profile, from the same table the hub decides with.
    #[must_use]
    pub fn builtin() -> Vec<Self> {
        tendrix_seed::Almanac::builtin()
            .iter()
            .map(Self::from)
            .collect()
    }
}

/// CLD-031: a command is a request, not a result. Heartwood decides, and what
/// it decided arrives as an `Action` — so the response carries an id to look
/// the outcome up with rather than pretending the valve is open.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CommandAccepted {
    pub command_id: String,
    pub at: u64,
}

/// What a command turned into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CommandStatus {
    /// Published; Heartwood has not acted yet.
    Pending,
    Done,
    Rejected,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CommandResult {
    pub command_id: String,
    pub at: u64,
    pub kind: String,
    pub status: CommandStatus,
    /// Why it was refused, when it was.
    pub detail: Option<String>,
}

/// The one public resource. It says the service is alive and nothing about the
/// garden, because anything on the network can ask (SEC-002).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Health {
    pub status: String,
    pub api: String,
    pub uptime_s: u64,
}

// --- request bodies --------------------------------------------------------

#[derive(Debug, Clone, Copy, Deserialize, ToSchema)]
pub struct WaterRequest {
    pub duration_s: u64,
}

#[derive(Debug, Clone, Copy, Deserialize, ToSchema)]
pub struct ModeRequest {
    pub mode: ZoneMode,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, ToSchema)]
pub struct HoldRequest {
    /// When the hold lifts. Absent means "until a person resumes".
    #[serde(default)]
    pub until: Option<u64>,
}

/// Which service delivers to a phone (CLD-005).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum PushPlatform {
    /// Firebase Cloud Messaging: Android.
    Fcm,
    /// Apple Push Notification service: iOS.
    Apns,
}

/// One installation of the app, as its push service names it.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct PushTokenRequest {
    pub platform: PushPlatform,
    pub token: String,
}

/// SAF-021: a lockout clears only when a person has been to look.
#[derive(Debug, Clone, Copy, Default, Deserialize, ToSchema)]
pub struct ResetRequest {
    #[serde(default)]
    pub checklist_confirmed: bool,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, ToSchema)]
pub struct AwayRequest {
    #[serde(default)]
    pub away: bool,
}
