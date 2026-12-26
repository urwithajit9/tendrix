//! Every MQTT topic the hub uses (spec 06 §6.2).
//!
//! Topics are built here and nowhere else. Vein's ACLs (PRO-030…033) are written
//! against these exact strings, so a service that formats its own topic can
//! drift from the rule that is supposed to constrain it — and the rule that
//! matters most is "only Heartwood may publish to `dev/+/cmd`".

use core::fmt::Write as _;

use tendrix_seed::ZoneId;

use crate::config::ConfigError;

/// Topics for one site, all under `tendrix/<site_id>/`.
#[derive(Debug, Clone)]
pub struct Topics {
    prefix: String,
}

/// Rejects anything that would change the shape of a topic: the separator, both
/// wildcards, whitespace and control characters. An id carrying one of these
/// could publish into another site's topic space, or match an ACL it should not.
fn check_id(kind: &'static str, id: &str) -> Result<(), ConfigError> {
    if id.is_empty() {
        return Err(ConfigError::invalid(kind, "must not be empty"));
    }
    if let Some(c) = id
        .chars()
        .find(|c| matches!(c, '/' | '+' | '#') || c.is_whitespace() || c.is_control())
    {
        return Err(ConfigError::invalid(
            kind,
            format!("must not contain {c:?}: it would change the MQTT topic"),
        ));
    }
    Ok(())
}

impl Topics {
    /// # Errors
    /// If `site_id` contains anything that would alter a topic.
    pub fn new(site_id: &str) -> Result<Self, ConfigError> {
        check_id("site_id", site_id)?;
        Ok(Self {
            prefix: format!("tendrix/{site_id}"),
        })
    }

    #[must_use]
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    fn join(&self, rest: &str) -> String {
        let mut s = String::with_capacity(self.prefix.len() + 1 + rest.len());
        s.push_str(&self.prefix);
        s.push('/');
        s.push_str(rest);
        s
    }

    fn device(&self, device_id: &str, leaf: &str) -> String {
        let mut s = self.join("dev/");
        s.push_str(device_id);
        s.push('/');
        s.push_str(leaf);
        s
    }

    // --- device topics -----------------------------------------------------

    #[must_use]
    pub fn device_telemetry(&self, device_id: &str) -> String {
        self.device(device_id, "telemetry")
    }

    #[must_use]
    pub fn device_info(&self, device_id: &str) -> String {
        self.device(device_id, "info")
    }

    /// Only Heartwood may publish here (PRO-030).
    #[must_use]
    pub fn device_cmd(&self, stem_id: &str) -> String {
        self.device(stem_id, "cmd")
    }

    #[must_use]
    pub fn device_ack(&self, stem_id: &str) -> String {
        self.device(stem_id, "ack")
    }

    /// Like [`Self::device_telemetry`] but refuses a device id that would alter
    /// the topic. Use this for ids that came from the network or a config file.
    ///
    /// # Errors
    /// If `device_id` contains a separator, a wildcard or whitespace.
    pub fn try_device_telemetry(&self, device_id: &str) -> Result<String, ConfigError> {
        check_id("device_id", device_id)?;
        Ok(self.device_telemetry(device_id))
    }

    /// # Errors
    /// If `device_id` contains a separator, a wildcard or whitespace.
    pub fn try_device_cmd(&self, device_id: &str) -> Result<String, ConfigError> {
        check_id("device_id", device_id)?;
        Ok(self.device_cmd(device_id))
    }

    // --- hub topics --------------------------------------------------------

    #[must_use]
    pub fn hub_cmd(&self) -> String {
        self.join("hub/cmd")
    }

    /// Only Heartwood may publish here (PRO-030).
    #[must_use]
    pub fn hub_action(&self) -> String {
        self.join("hub/action")
    }

    /// What became of a command somebody is waiting on (`CommandOutcome`).
    #[must_use]
    pub fn outcome(&self) -> String {
        self.join("hub/outcome")
    }

    #[must_use]
    pub fn cambium_cmd(&self) -> String {
        self.join("hub/cambium/cmd")
    }

    #[must_use]
    pub fn cambium_heartbeat(&self) -> String {
        self.join("hub/cambium/heartbeat")
    }

    #[must_use]
    pub fn zone_state(&self, zone: ZoneId) -> String {
        let mut s = self.join("hub/zone/");
        // Writing to a String cannot fail.
        let _ = write!(s, "{}/state", zone.0);
        s
    }

    #[must_use]
    pub fn notify(&self) -> String {
        self.join("hub/notify")
    }

    #[must_use]
    pub fn weather(&self) -> String {
        self.join("hub/weather")
    }

    /// Only Heartwood may publish here (PRO-030).
    #[must_use]
    pub fn safety_state(&self) -> String {
        self.join("hub/safety/state")
    }

    // --- subscription filters ---------------------------------------------
    //
    // Single-level (`+`) only. `#` matches deeper levels than intended and would
    // pick up topics added later without anyone deciding to subscribe to them.

    #[must_use]
    pub fn any_device_telemetry(&self) -> String {
        self.join("dev/+/telemetry")
    }

    #[must_use]
    pub fn any_device_ack(&self) -> String {
        self.join("dev/+/ack")
    }

    #[must_use]
    pub fn any_device_info(&self) -> String {
        self.join("dev/+/info")
    }

    #[must_use]
    pub fn any_zone_state(&self) -> String {
        self.join("hub/zone/+/state")
    }

    // --- parsing ----------------------------------------------------------

    /// The device id in `<prefix>/dev/<id>/<leaf>`, or `None` if the topic is not
    /// one of this site's device topics.
    #[must_use]
    pub fn device_in<'t>(&self, topic: &'t str) -> Option<&'t str> {
        let rest = topic.strip_prefix(&self.prefix)?.strip_prefix("/dev/")?;
        let (id, leaf) = rest.split_once('/')?;
        if id.is_empty() || !matches!(leaf, "telemetry" | "info" | "cmd" | "ack") {
            return None;
        }
        Some(id)
    }

    /// The zone in `<prefix>/hub/zone/<id>/state`, or `None` if the topic is not
    /// one of this site's zone topics or the number does not fit a [`ZoneId`].
    #[must_use]
    pub fn zone_in(&self, topic: &str) -> Option<ZoneId> {
        let rest = topic
            .strip_prefix(&self.prefix)?
            .strip_prefix("/hub/zone/")?;
        let id = rest.strip_suffix("/state")?;
        // Refuses 70000 rather than wrapping it to zone 4464.
        id.parse::<u16>().ok().map(ZoneId)
    }
}
