//! Loading the hub's on-disk configuration (spec 05).
//!
//! `/etc/tendrix/heartwood.toml` holds the safety limits and the valve map. It
//! is written by Trowel and hub-api, so a person or an API call decides its
//! contents, and spec 05 §5.1 requires it to be **validated on load**. Parsing
//! is not validation: `max_daily_s` below `max_run_s` is valid TOML and silently
//! truncates every run.
//!
//! Every rejection names the field, because a hub that refuses to start is only
//! useful if the person editing the file can tell what to change.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Deserialize;
use tendrix_heartwood::{Config, Supply};
use tendrix_seed::time::Secs;
use tendrix_seed::{SensorId, ValveId};

/// The largest real UTC offset is +14:00; anything beyond is a typo.
const MAX_UTC_OFFSET_S: i32 = 14 * 3600;

/// Why a configuration file could not be used.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("{path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("{path}: {source}")]
    Syntax {
        path: String,
        #[source]
        source: toml::de::Error,
    },
    /// The file parsed but says something that cannot be honoured.
    #[error("{field}: {reason}")]
    Invalid { field: String, reason: String },
}

impl ConfigError {
    pub(crate) fn invalid(field: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::Invalid {
            field: field.into(),
            reason: reason.into(),
        }
    }
}

fn read(path: &Path) -> Result<String, ConfigError> {
    std::fs::read_to_string(path).map_err(|source| ConfigError::Io {
        path: path.display().to_string(),
        source,
    })
}

fn parse<T: serde::de::DeserializeOwned>(text: &str, path: &str) -> Result<T, ConfigError> {
    toml::from_str(text).map_err(|source| ConfigError::Syntax {
        path: path.to_owned(),
        source,
    })
}

// ---------------------------------------------------------------------------
// site.toml
// ---------------------------------------------------------------------------

/// `/etc/tendrix/site.toml`: who this hub is and where.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SiteConfig {
    /// Appears in every MQTT topic, so it must be topic-safe.
    pub site_id: String,
    pub name: String,
    /// Used for the weather outlook, at ~1 km precision (SEC-020).
    pub lat: f64,
    pub lon: f64,
    pub utc_offset_s: i32,
    /// Absent on a site that never talks to Canopy. Watering does not need it
    /// (PRD-021, NFR-004).
    #[serde(default)]
    pub cloud_endpoint: Option<String>,
}

impl SiteConfig {
    fn validate(&self) -> Result<(), ConfigError> {
        // Reuses the topic-safety check, since that is what site_id is for.
        crate::topics::Topics::new(&self.site_id)?;
        if self.name.trim().is_empty() {
            return Err(ConfigError::invalid("name", "must not be empty"));
        }
        if !(-90.0..=90.0).contains(&self.lat) {
            return Err(ConfigError::invalid(
                "lat",
                format!("{} is not a latitude (-90 to 90)", self.lat),
            ));
        }
        if !(-180.0..=180.0).contains(&self.lon) {
            return Err(ConfigError::invalid(
                "lon",
                format!("{} is not a longitude (-180 to 180)", self.lon),
            ));
        }
        check_utc_offset(self.utc_offset_s)?;
        Ok(())
    }
}

/// # Errors
/// If the text is not valid TOML, or says something that cannot be honoured.
pub fn parse_site(text: &str) -> Result<SiteConfig, ConfigError> {
    let site: SiteConfig = parse(text, "site.toml")?;
    site.validate()?;
    Ok(site)
}

/// # Errors
/// If the file cannot be read, parsed, or honoured.
pub fn load_site(path: &Path) -> Result<SiteConfig, ConfigError> {
    let text = read(path)?;
    let site: SiteConfig = parse(&text, &path.display().to_string())?;
    site.validate()?;
    Ok(site)
}

// ---------------------------------------------------------------------------
// canopy.toml
// ---------------------------------------------------------------------------

/// `/etc/tendrix/canopy.toml`: how this hub reaches Canopy.
///
/// Written by enrolment, not by hand — every field comes from the
/// answer to `POST /v1/devices/enroll` (CLD-002, CLD-003). A hub that
/// has never enrolled has no such file, which is not an error: watering
/// does not need Canopy (PRD-021, NFR-004).
///
/// The site id here is **Canopy's**, which is not `site.toml`'s. One is
/// the prefix of `canopy/<site>/…` on Canopy's broker and the other is
/// the prefix of `tendrix/<site>/…` on the hub's own. Giving them one
/// field would make them look interchangeable, and the first symptom
/// would be a hub publishing into a stranger's site.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CanopyConfig {
    /// `host:port` of Canopy's MQTT listener.
    pub endpoint: String,
    /// Canopy's id for this site: the MQTT topic prefix.
    pub site_id: String,
    /// Canopy's id for this device: the MQTT client id.
    pub device_id: String,
    /// CLD-003. Ed25519, hex. The hub acts on no command signed by
    /// anything else.
    pub command_key: String,
}

impl CanopyConfig {
    /// The host part of [`CanopyConfig::endpoint`].
    #[must_use]
    pub fn host(&self) -> &str {
        self.endpoint.rsplit_once(':').map_or("", |(h, _)| h)
    }

    /// The port part of [`CanopyConfig::endpoint`].
    #[must_use]
    pub fn port(&self) -> u16 {
        self.endpoint
            .rsplit_once(':')
            .and_then(|(_, p)| p.parse().ok())
            .unwrap_or(0)
    }

    fn validate(&self) -> Result<(), ConfigError> {
        let Some((host, port)) = self.endpoint.rsplit_once(':') else {
            return Err(ConfigError::invalid(
                "endpoint",
                format!(
                    "{:?} has no port; Canopy's listener is :8883",
                    self.endpoint
                ),
            ));
        };
        if host.is_empty() {
            return Err(ConfigError::invalid("endpoint", "has no host"));
        }
        if port.parse::<u16>().unwrap_or(0) == 0 {
            return Err(ConfigError::invalid(
                "endpoint",
                format!("{port:?} is not a port"),
            ));
        }
        // Both go into a topic or a CONNECT unchanged.
        check_cloud_id("site_id", &self.site_id)?;
        check_cloud_id("device_id", &self.device_id)?;

        // 32 bytes of Ed25519, hex. Checked here rather than at the
        // first command, because the first command is the one somebody
        // is waiting on.
        if self.command_key.len() != 64 || !self.command_key.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Err(ConfigError::invalid(
                "command_key",
                "must be 64 hex characters: an Ed25519 public key (CLD-003)",
            ));
        }
        Ok(())
    }
}

/// An id Canopy issued, used verbatim in a topic or a CONNECT.
fn check_cloud_id(field: &str, id: &str) -> Result<(), ConfigError> {
    if id.is_empty() {
        return Err(ConfigError::invalid(field, "must not be empty"));
    }
    if id.len() > 64 {
        return Err(ConfigError::invalid(field, "is longer than 64 characters"));
    }
    if !id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(ConfigError::invalid(
            field,
            format!("{id:?} has a character that would change the topic it appears in"),
        ));
    }
    Ok(())
}

/// Validates the text of a `canopy.toml` without reading a file.
///
/// For whoever writes one — `trowel enrol` checks what it is about to
/// write *before* writing it, so a value that would stop Pollen
/// starting is found at enrolment rather than on the next boot.
///
/// # Errors
/// If the text is not parsable TOML, or says something that cannot be
/// honoured.
pub fn parse_canopy(text: &str) -> Result<CanopyConfig, ConfigError> {
    let config: CanopyConfig = parse(text, "canopy.toml")?;
    config.validate()?;
    Ok(config)
}

/// Loads and validates `canopy.toml`.
///
/// # Errors
/// If the file cannot be read or parsed, or says something that cannot
/// be honoured.
pub fn load_canopy(path: &Path) -> Result<CanopyConfig, ConfigError> {
    let text = read(path)?;
    let config: CanopyConfig = parse(&text, &path.display().to_string())?;
    config.validate()?;
    Ok(config)
}

fn check_utc_offset(offset: i32) -> Result<(), ConfigError> {
    if offset.abs() > MAX_UTC_OFFSET_S {
        return Err(ConfigError::invalid(
            "utc_offset_s",
            format!("{offset} is more than 14 hours from UTC"),
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// heartwood.toml
// ---------------------------------------------------------------------------

/// Which Stem output drives something.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct OutputRef {
    pub stem: String,
    pub output: u32,
}

/// How one zone valve is wired. Not part of [`Config`], which deals in
/// [`ValveId`] only; the valve driver needs this to address a Stem (HUB-005).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValveWiring {
    pub valve: ValveId,
    pub stem: String,
    pub output: u32,
}

/// Everything `heartwood-svc` needs from `heartwood.toml`.
#[derive(Debug, Clone, PartialEq)]
pub struct HeartwoodSetup {
    /// The safety limits, ready to hand to [`tendrix_heartwood::Heartwood`].
    pub config: Config,
    pub valves: Vec<ValveWiring>,
    /// The master valve or pump output (HUB-006). Always present for
    /// `mains_master` and `pump`.
    pub master: Option<OutputRef>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ValveFile {
    id: u16,
    stem: String,
    output: u32,
    expected_lpm: Option<f32>,
}

/// The on-disk shape, which is not the shape of [`Config`]: valves are an array
/// of tables here and a map plus a list there, and every limit is optional so an
/// omitted one keeps the library default.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct HeartwoodFile {
    supply: String,
    #[serde(default)]
    utc_offset_s: Option<i32>,
    #[serde(default)]
    has_flow_meter: Option<bool>,
    #[serde(default)]
    meter_min_lpm: Option<f32>,
    #[serde(default)]
    max_run_s: Option<Secs>,
    #[serde(default)]
    max_daily_s: Option<Secs>,
    #[serde(default)]
    max_concurrent: Option<usize>,
    #[serde(default)]
    engine_timeout_s: Option<Secs>,
    #[serde(default)]
    unexpected_flow_lpm: Option<f32>,
    #[serde(default)]
    no_flow_lpm: Option<f32>,
    #[serde(default)]
    flow_grace_s: Option<Secs>,
    #[serde(default)]
    close_verify_s: Option<Secs>,
    #[serde(default)]
    tank_min_pct: Option<f32>,
    #[serde(default)]
    tank_stale_s: Option<Secs>,
    #[serde(default)]
    frost_guard_c: Option<f32>,
    #[serde(default)]
    guards: Vec<u16>,
    #[serde(default, rename = "valve")]
    valves: Vec<ValveFile>,
    #[serde(default)]
    master: Option<OutputRef>,
}

fn supply_from(text: &str) -> Result<Supply, ConfigError> {
    match text {
        "mains_master" => Ok(Supply::Mains {
            has_master_valve: true,
        }),
        "mains" => Ok(Supply::Mains {
            has_master_valve: false,
        }),
        "pump" => Ok(Supply::Pump),
        other => Err(ConfigError::invalid(
            "supply",
            format!("{other:?} is not one of mains_master, mains, pump"),
        )),
    }
}

fn positive(field: &str, value: Secs) -> Result<Secs, ConfigError> {
    if value == 0 {
        return Err(ConfigError::invalid(field, "must be greater than zero"));
    }
    Ok(value)
}

fn percent(field: &str, value: f32) -> Result<f32, ConfigError> {
    if !value.is_finite() || !(0.0..=100.0).contains(&value) {
        return Err(ConfigError::invalid(
            field,
            format!("{value} is not a percentage (0 to 100)"),
        ));
    }
    Ok(value)
}

impl HeartwoodFile {
    fn into_setup(self) -> Result<HeartwoodSetup, ConfigError> {
        let supply = supply_from(&self.supply)?;

        if self.valves.is_empty() {
            return Err(ConfigError::invalid(
                "valve",
                "a site needs at least one [[valve]]",
            ));
        }

        // Valve ids must be unique, and no two outputs may collide: two valves
        // on one output means closing one appears to close the other.
        let mut seen_ids = BTreeSet::new();
        let mut seen_outputs = BTreeSet::new();
        let mut wiring = Vec::with_capacity(self.valves.len());
        let mut expected_lpm = BTreeMap::new();

        for v in self.valves {
            if !seen_ids.insert(v.id) {
                return Err(ConfigError::invalid(
                    "valve.id",
                    format!("{} appears more than once", v.id),
                ));
            }
            if !seen_outputs.insert((v.stem.clone(), v.output)) {
                return Err(ConfigError::invalid(
                    "valve.output",
                    format!("{} output {} is used by two valves", v.stem, v.output),
                ));
            }
            if let Some(lpm) = v.expected_lpm {
                if !lpm.is_finite() || lpm <= 0.0 {
                    return Err(ConfigError::invalid(
                        "valve.expected_lpm",
                        format!("{lpm} is not a flow rate; leave it out if unknown"),
                    ));
                }
                expected_lpm.insert(ValveId(v.id), lpm);
            }
            wiring.push(ValveWiring {
                valve: ValveId(v.id),
                stem: v.stem,
                output: v.output,
            });
        }

        // A master valve that shares an output with a zone valve cannot gate the
        // supply, so close verification (DEC-017) could never work.
        let needs_master = matches!(
            supply,
            Supply::Mains {
                has_master_valve: true
            } | Supply::Pump
        );
        if needs_master && self.master.is_none() {
            return Err(ConfigError::invalid(
                "master",
                format!("supply = {:?} needs a [master] output", self.supply),
            ));
        }
        if let Some(m) = &self.master {
            if seen_outputs.contains(&(m.stem.clone(), m.output)) {
                return Err(ConfigError::invalid(
                    "master.output",
                    format!("{} output {} is already a zone valve", m.stem, m.output),
                ));
            }
        }

        let valves: Vec<ValveId> = wiring.iter().map(|w| w.valve).collect();
        let mut config = Config::new(valves, supply);
        config.expected_lpm = expected_lpm;

        if let Some(v) = self.utc_offset_s {
            check_utc_offset(v)?;
            config.utc_offset_s = v;
        }
        if let Some(v) = self.has_flow_meter {
            config.has_flow_meter = v;
        }
        if let Some(v) = self.max_run_s {
            config.max_run_s = positive("max_run_s", v)?;
        }
        if let Some(v) = self.max_daily_s {
            config.max_daily_s = positive("max_daily_s", v)?;
        }
        if let Some(v) = self.max_concurrent {
            if v == 0 {
                return Err(ConfigError::invalid(
                    "max_concurrent",
                    "must be at least 1, or nothing can ever water",
                ));
            }
            config.max_concurrent = v;
        }
        if let Some(v) = self.engine_timeout_s {
            config.engine_timeout_s = positive("engine_timeout_s", v)?;
        }
        if let Some(v) = self.meter_min_lpm {
            if !v.is_finite() || v < 0.0 {
                return Err(ConfigError::invalid(
                    "meter_min_lpm",
                    format!("{v} is not a flow rate"),
                ));
            }
            config.meter_min_lpm = v;
        }
        if let Some(v) = self.unexpected_flow_lpm {
            if !v.is_finite() || v <= 0.0 {
                return Err(ConfigError::invalid(
                    "unexpected_flow_lpm",
                    format!("{v} is not a flow rate"),
                ));
            }
            config.unexpected_flow_lpm = v;
        }
        if let Some(v) = self.no_flow_lpm {
            if !v.is_finite() || v < 0.0 {
                return Err(ConfigError::invalid(
                    "no_flow_lpm",
                    format!("{v} is not a flow rate"),
                ));
            }
            config.no_flow_lpm = v;
        }
        if let Some(v) = self.flow_grace_s {
            config.flow_grace_s = v;
        }
        if let Some(v) = self.close_verify_s {
            config.close_verify_s = v;
        }
        if let Some(v) = self.tank_min_pct {
            config.tank_min_pct = percent("tank_min_pct", v)?;
        }
        if let Some(v) = self.tank_stale_s {
            config.tank_stale_s = positive("tank_stale_s", v)?;
        }
        if let Some(v) = self.frost_guard_c {
            if !v.is_finite() || !(-40.0..=40.0).contains(&v) {
                return Err(ConfigError::invalid(
                    "frost_guard_c",
                    format!("{v} is not a plausible air temperature"),
                ));
            }
            config.frost_guard_c = Some(v);
        }
        if !self.guards.is_empty() {
            config.guards = self.guards.into_iter().map(SensorId).collect();
        }

        // A valve that can never finish one run inside its daily budget would be
        // cut short every time, which reads as a hardware fault rather than a
        // configuration mistake.
        if config.max_daily_s < config.max_run_s {
            return Err(ConfigError::invalid(
                "max_daily_s",
                format!(
                    "{} is below max_run_s ({}), so no run could ever complete",
                    config.max_daily_s, config.max_run_s
                ),
            ));
        }

        Ok(HeartwoodSetup {
            config,
            valves: wiring,
            master: self.master,
        })
    }
}

/// # Errors
/// If the text is not valid TOML, or says something that cannot be honoured.
pub fn parse_heartwood(text: &str) -> Result<HeartwoodSetup, ConfigError> {
    parse::<HeartwoodFile>(text, "heartwood.toml")?.into_setup()
}

/// # Errors
/// If the file cannot be read, parsed, or honoured.
pub fn load_heartwood(path: &Path) -> Result<HeartwoodSetup, ConfigError> {
    let text = read(path)?;
    parse::<HeartwoodFile>(&text, &path.display().to_string())?.into_setup()
}
