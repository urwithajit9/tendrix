//! What hub-api learns by listening, rather than by reading a database.
//!
//! Safety posture, device presence and live zone state all come from retained
//! MQTT topics (spec 06 §6.2). The important consequence is that hub-api can be
//! restarted at any moment and is current again as soon as it reconnects,
//! without asking anyone anything — which is why Heartwood retains
//! `hub/safety/state` in the first place.
//!
//! The one rule worth stating: **not knowing is not the same as safe.** Until a
//! `SafetyState` arrives, [`Live::safety`] reports `at: None`, and the app shows
//! "unknown". A default of `locked_out: null` presented as fact would tell
//! someone their garden was fine when hub-api had simply not heard yet.

use std::collections::BTreeMap;

use prost::Message as _;
use tendrix_genome::v1;
use tendrix_seed::zone::ZoneState;
use tendrix_seed::ZoneId;

use crate::dto::{AlarmView, Device, Safety, DEVICE_OFFLINE_S};

/// Everything the bus tells us.
#[derive(Debug, Default)]
pub struct Live {
    safety: Option<Safety>,
    devices: BTreeMap<String, DeviceRecord>,
    zone_states: BTreeMap<ZoneId, ZoneState>,
}

#[derive(Debug, Clone)]
struct DeviceRecord {
    name: String,
    kind: String,
    fw_version: String,
    last_seen: u64,
    battery_mv: Option<u32>,
    rssi_dbm: Option<i32>,
}

impl Live {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The posture as last published, or an all-unknown one.
    #[must_use]
    pub fn safety(&self) -> Safety {
        self.safety.clone().unwrap_or_default()
    }

    /// The lockout alarm, if hub-api knows of one.
    #[must_use]
    pub fn lockout(&self) -> Option<AlarmView> {
        self.safety.as_ref().and_then(|s| s.locked_out)
    }

    #[must_use]
    pub fn devices(&self, now: u64) -> Vec<Device> {
        self.devices
            .iter()
            .map(|(id, d)| Device {
                id: id.clone(),
                name: d.name.clone(),
                kind: d.kind.clone(),
                fw_version: d.fw_version.clone(),
                last_seen: Some(d.last_seen),
                battery_mv: d.battery_mv,
                rssi_dbm: d.rssi_dbm,
                online: now.saturating_sub(d.last_seen) <= DEVICE_OFFLINE_S,
            })
            .collect()
    }

    /// The live state for a zone, if Cambium has published one. Falls back to
    /// what is in `cambium.db`, which is where the caller gets its default.
    #[must_use]
    pub fn zone_state(&self, zone: ZoneId) -> Option<&ZoneState> {
        self.zone_states.get(&zone)
    }

    /// Folds one retained or live message in. Anything undecodable is dropped
    /// with a log line: a malformed frame must not become a plausible posture.
    pub fn apply(&mut self, topics: &tendrix_hub_common::Topics, topic: &str, payload: &[u8]) {
        if topic == topics.safety_state() {
            match v1::SafetyState::decode(payload) {
                Ok(s) => self.safety = Some(safety_from(&s)),
                Err(e) => tracing::warn!(error = %e, "undecodable safety state"),
            }
            return;
        }
        if let Some(zone) = topics.zone_in(topic) {
            match v1::ZoneState::decode(payload) {
                Ok(s) => match <(ZoneId, ZoneState)>::try_from(s) {
                    Ok((id, state)) => {
                        self.zone_states.insert(id, state);
                    }
                    Err(e) => tracing::warn!(error = %e, %zone, "unusable zone state"),
                },
                Err(e) => tracing::warn!(error = %e, %zone, "undecodable zone state"),
            }
            return;
        }
        if topic.ends_with("/info") {
            if let Some(device) = topics.device_in(topic) {
                match v1::DeviceInfo::decode(payload) {
                    Ok(i) => {
                        self.devices.insert(device.to_owned(), record_from(&i));
                    }
                    Err(e) => tracing::warn!(error = %e, device, "undecodable device info"),
                }
            }
        }
    }
}

fn safety_from(s: &v1::SafetyState) -> Safety {
    Safety {
        locked_out: s
            .lockout
            .and_then(|a| tendrix_seed::msg::Alarm::try_from(a).ok())
            .map(AlarmView::from),
        supply_on: s.supply_on,
        open_valves: s.open_valves.iter().map(|v| truncate(v.value)).collect(),
        wet_sensors: s.wet_sensors.iter().map(|v| truncate(v.value)).collect(),
        faulted_valves: s.faulted_valves.iter().map(|v| truncate(v.value)).collect(),
        at: Some(s.at),
    }
}

/// Wire ids are `uint32`; the domain ids are `u16`. A value that does not fit
/// cannot name any valve this hub has, so it is clamped rather than dropped —
/// the list is for display, and silently shortening it would hide an open valve.
fn truncate(v: u32) -> u16 {
    u16::try_from(v).unwrap_or(u16::MAX)
}

fn record_from(i: &v1::DeviceInfo) -> DeviceRecord {
    DeviceRecord {
        name: i.name.clone(),
        kind: v1::DeviceKind::try_from(i.kind)
            .map_or_else(|_| "unknown".to_owned(), |k| kind_name(k).to_owned()),
        fw_version: i.fw_version.clone(),
        last_seen: i.last_seen.max(i.at),
        battery_mv: i.battery_mv,
        rssi_dbm: i.rssi_dbm,
    }
}

fn kind_name(k: v1::DeviceKind) -> &'static str {
    match k {
        v1::DeviceKind::Unspecified => "unknown",
        v1::DeviceKind::Hub => "hub",
        v1::DeviceKind::Stem => "stem",
        v1::DeviceKind::Root => "root",
        v1::DeviceKind::Leaf => "leaf",
        v1::DeviceKind::Guard => "guard",
        v1::DeviceKind::Radio => "radio",
    }
}
