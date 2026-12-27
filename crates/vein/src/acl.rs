//! Who may publish and subscribe where (PRO-030…033).
//!
//! This module is the runtime half of **SAF-001**. The architecture says nothing
//! opens a valve except through Heartwood; what makes that true rather than
//! merely intended is that the broker refuses a publish to `dev/<stem>/cmd` from
//! anyone else. Every rule below traces to spec 06 §6.2's topic table.
//!
//! Two listeners, two rule sets (HUB-030):
//!
//! * **Services**, on `127.0.0.1:1883`, authenticated by a token and identified
//!   by username. Rules are per-user.
//! * **Devices**, on `:8883` with mutual TLS, identified by the certificate's
//!   common name, which Mosquitto uses as the username. Rules are `pattern`
//!   rules substituting `%u`, so each device is confined to its own id without
//!   the broker needing a rule per device.
//!
//! Keeping them in separate files matters. A `pattern` rule applies to every
//! client on its listener, so if the two shared a file, a service could pick a
//! client identity matching a device and inherit that device's rules.
//!
//! [`Acl::allows`] reimplements Mosquitto's matching so the rules can be tested
//! directly and quickly. That is a model, not the enforcement — the enforcement
//! is Mosquitto's, and `tests/enforcement.rs` cross-checks the two so the model
//! cannot drift.

use core::fmt::Write as _;

use tendrix_hub_common::config::ConfigError;
use tendrix_hub_common::Topics;

/// A hub service. Each connects on the localhost listener with its own username
/// and token, so the rules below are its whole authority.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Service {
    /// The safety supervisor. The only writer of device commands.
    Heartwood,
    /// The rules engine.
    Cambium,
    /// History storage. Read-only, always.
    Rings,
    /// Cloud sync. May ask, may never actuate (HUB-055).
    Pollen,
    /// The local REST API.
    HubApi,
    /// Home Assistant and Matter bridges. Reaches Cambium only (HUB-081).
    Graft,
    /// The Grove radio bridge: republishes ESP-NOW node messages (FW-071).
    Radio,
    /// The installer's CLI (HUB-070…074). Diagnoses and asks; never actuates.
    Trowel,
}

impl Service {
    /// The username this service authenticates as. Also the name in the ACL file.
    #[must_use]
    pub const fn username(self) -> &'static str {
        match self {
            Self::Heartwood => "heartwood",
            Self::Cambium => "cambium",
            Self::Rings => "rings",
            Self::Pollen => "pollen",
            Self::HubApi => "hub-api",
            Self::Graft => "graft",
            Self::Radio => "radio",
            Self::Trowel => "trowel",
        }
    }

    /// Every service, so callers cannot forget one when generating credentials.
    #[must_use]
    /// Every service.
    ///
    /// The SAF-001 tests enumerate from this rather than listing principals by
    /// hand: a service added to the enum but forgotten in a test's list would
    /// go unchecked against "only Heartwood may command a Stem", and nothing
    /// would say so.
    pub const fn all() -> [Self; 8] {
        [
            Self::Heartwood,
            Self::Cambium,
            Self::Rings,
            Self::Pollen,
            Self::HubApi,
            Self::Graft,
            Self::Radio,
            Self::Trowel,
        ]
    }
}

/// Who is asking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Principal {
    Service(Service),
    /// A device, identified by its client certificate's common name.
    Device(String),
}

/// What is being attempted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Subscribe to, or receive from, a topic.
    Read,
    /// Publish to a topic.
    Write,
}

/// One ACL entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    /// An MQTT topic filter, fully qualified with the site prefix.
    pub topic: String,
    pub access: Access,
}

impl Rule {
    fn read(topic: String) -> Self {
        Self {
            topic,
            access: Access::Read,
        }
    }
    fn write(topic: String) -> Self {
        Self {
            topic,
            access: Access::Write,
        }
    }

    fn render(&self, keyword: &str) -> String {
        let verb = match self.access {
            Access::Read => "read",
            Access::Write => "write",
        };
        format!("{keyword} {verb} {}\n", self.topic)
    }
}

/// The access rules for one site.
#[derive(Debug, Clone)]
pub struct Acl {
    topics: Topics,
}

impl Acl {
    /// # Errors
    /// If `site_id` is not safe to put in a topic.
    pub fn for_site(site_id: &str) -> Result<Self, ConfigError> {
        Ok(Self {
            topics: Topics::new(site_id)?,
        })
    }

    #[must_use]
    pub fn topics(&self) -> &Topics {
        &self.topics
    }

    /// Rules for one service, derived from spec 06 §6.2's topic table.
    ///
    /// Read them as "the least this service needs to do its job". Anything not
    /// listed is refused, which is why adding a topic to the spec means adding it
    /// here too.
    #[must_use]
    pub fn service_rules(&self, service: Service) -> Vec<Rule> {
        let t = &self.topics;
        let any_dev = |leaf: &str| format!("{}/dev/+/{leaf}", t.prefix());
        match service {
            // The only writer of device commands (PRO-030). Also the only writer
            // of actions and safety state, so no other service can fake a
            // lockout being cleared.
            Service::Heartwood => vec![
                Rule::write(any_dev("cmd")),
                Rule::write(t.hub_action()),
                Rule::write(t.safety_state()),
                Rule::write(t.outcome()),
                Rule::read(t.hub_cmd()),
                Rule::read(any_dev("telemetry")),
                Rule::read(any_dev("ack")),
                Rule::read(t.cambium_heartbeat()),
            ],
            Service::Cambium => vec![
                Rule::write(t.hub_cmd()),
                Rule::write(t.notify()),
                Rule::write(t.any_zone_state()),
                Rule::write(t.outcome()),
                Rule::write(t.cambium_heartbeat()),
                Rule::read(any_dev("telemetry")),
                Rule::read(t.hub_action()),
                Rule::read(t.cambium_cmd()),
                Rule::read(t.weather()),
            ],
            // Listens and stores; never writes (HUB-040).
            Service::Rings => vec![
                Rule::read(any_dev("telemetry")),
                Rule::read(any_dev("info")),
                Rule::read(t.hub_action()),
                Rule::read(t.notify()),
            ],
            // May ask, may never actuate (PRO-032, HUB-055). A compromised Canopy
            // gets no further than a request Heartwood still judges (SAF-033).
            Service::Pollen => vec![
                Rule::write(t.hub_cmd()),
                Rule::write(t.cambium_cmd()),
                Rule::write(t.weather()),
                Rule::read(t.outcome()),
                Rule::read(any_dev("telemetry")),
                Rule::read(t.hub_action()),
                Rule::read(t.notify()),
                Rule::read(t.any_zone_state()),
                Rule::read(t.safety_state()),
            ],
            Service::HubApi => vec![
                Rule::write(t.hub_cmd()),
                Rule::write(t.cambium_cmd()),
                Rule::read(any_dev("info")),
                Rule::read(any_dev("telemetry")),
                Rule::read(t.outcome()),
                Rule::read(t.hub_action()),
                Rule::read(t.any_zone_state()),
                Rule::read(t.notify()),
                Rule::read(t.safety_state()),
            ],
            // The installer's CLI. It asks Cambium for a watering run during
            // `flow-test` (HUB-071) and reads everything `status` reports —
            // and that is all. No `hub/cmd`: clearing a lockout needs a
            // person who has confirmed the checklist (SAF-021), which is the
            // app's job, not a command-line flag's.
            Service::Trowel => vec![
                Rule::write(t.cambium_cmd()),
                Rule::read(any_dev("telemetry")),
                Rule::read(any_dev("info")),
                Rule::read(t.hub_action()),
                Rule::read(t.any_zone_state()),
                Rule::read(t.notify()),
                Rule::read(t.safety_state()),
            ],
            // Reaches Cambium only (HUB-081): a bridge must not be a shortcut
            // past the rules engine.
            Service::Graft => vec![
                Rule::write(t.cambium_cmd()),
                Rule::read(t.any_zone_state()),
                Rule::read(t.hub_action()),
            ],
            // Republishes what battery nodes send over ESP-NOW (FW-071). It
            // speaks for devices, so it gets their telemetry topics — and
            // nothing else.
            Service::Radio => vec![
                Rule::write(any_dev("telemetry")),
                Rule::write(any_dev("info")),
                Rule::write(any_dev("ack")),
            ],
        }
    }

    /// Rules for one device (PRO-031). Only its own topics, in one direction each.
    ///
    /// # Errors
    /// If the id is not safe to substitute into a topic. The id comes from a
    /// certificate, so it is attacker-influenced: a `+` or `#` in it would widen
    /// the device's own permissions.
    pub fn device_rules(&self, device_id: &str) -> Result<Vec<Rule>, ConfigError> {
        let telemetry = self.topics.try_device_telemetry(device_id)?;
        let t = &self.topics;
        Ok(vec![
            Rule::write(telemetry),
            Rule::write(t.device_info(device_id)),
            Rule::write(t.device_ack(device_id)),
            // Receives commands; must not be able to send them (PRO-030).
            Rule::read(t.device_cmd(device_id)),
        ])
    }

    /// Whether `who` may `access` `topic`.
    ///
    /// Mirrors Mosquitto: a request is allowed when at least one rule for that
    /// principal matches, and refused otherwise.
    #[must_use]
    pub fn allows(&self, who: &Principal, topic: &str, access: Access) -> bool {
        let rules = match who {
            Principal::Service(s) => self.service_rules(*s),
            // An id that could not be turned into rules has no permissions.
            Principal::Device(id) => match self.device_rules(id) {
                Ok(r) => r,
                Err(_) => return false,
            },
        };
        rules
            .iter()
            .any(|r| r.access == access && topic_permitted_by(&r.topic, topic))
    }

    /// The Mosquitto ACL file for the service listener.
    #[must_use]
    pub fn services_acl_file(&self) -> String {
        let mut out = String::new();
        out.push_str(
            "# Vein service ACL — generated by tendrix-vein, do not edit.\n\
             # Rules trace to spec 06 §6.2 and PRO-030…033.\n\
             #\n\
             # Every rule sits under a `user` block on purpose: a bare `topic`\n\
             # line applies to every client, anonymous included.\n",
        );
        for s in Service::all() {
            let _ = write!(out, "\nuser {}\n", s.username());
            for rule in self.service_rules(s) {
                out.push_str(&rule.render("topic"));
            }
        }
        out
    }

    /// The Mosquitto ACL file for the device (TLS) listener.
    ///
    /// `pattern` with `%u` expands to the authenticated identity, which for a
    /// mutual-TLS client is its certificate common name. One rule set covers
    /// every device and confines each to its own id, with no per-device entry to
    /// add or forget.
    #[must_use]
    pub fn devices_acl_file(&self) -> String {
        let t = &self.topics;
        let mut out = String::new();
        out.push_str(
            "# Vein device ACL — generated by tendrix-vein, do not edit.\n\
             # PRO-031: a device may use only its own dev/<own_id>/… topics.\n\
             # %u is the client certificate's common name.\n\
             #\n\
             # Pattern-only, and in its own file: a `user` block here would apply\n\
             # to whichever client presented that name, and a pattern shared with\n\
             # the service listener would hand services these rules too.\n\n",
        );
        for rule in [
            Rule::write(format!("{}/dev/%u/telemetry", t.prefix())),
            Rule::write(format!("{}/dev/%u/info", t.prefix())),
            Rule::write(format!("{}/dev/%u/ack", t.prefix())),
            Rule::read(format!("{}/dev/%u/cmd", t.prefix())),
        ] {
            out.push_str(&rule.render("pattern"));
        }
        out
    }
}

/// Whether an ACL topic filter permits an operation on `topic`.
///
/// This is *not* MQTT subscription matching. A client asking to publish or
/// subscribe to `dev/+/cmd` must be refused unless its rule is at least that
/// wide, so a `+` in the request only matches a `+` in the rule. Treating the
/// request's `+` as an ordinary character would be worse still: it would let
/// `dev/+/cmd` through against a rule for `dev/%u/cmd`.
fn topic_permitted_by(rule: &str, topic: &str) -> bool {
    let mut r = rule.split('/');
    let mut t = topic.split('/');
    loop {
        match (r.next(), t.next()) {
            // A `#` in the rule covers the remainder.
            (Some("#"), _) => return true,
            // A `+` in the rule covers exactly one level, whatever it contains —
            // including a `+` or `#` in the request, which is intended: the rule
            // is already as wide as that level can be.
            (Some("+"), Some(_)) => {}
            // Otherwise the levels must be equal. A request level of `+` or `#`
            // therefore fails against a literal rule level, which is the point.
            (Some(a), Some(b)) if a == b => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_literal_rule_matches_only_that_topic() {
        assert!(topic_permitted_by("a/b/c", "a/b/c"));
        assert!(!topic_permitted_by("a/b/c", "a/b/d"));
        assert!(!topic_permitted_by("a/b/c", "a/b"));
        assert!(!topic_permitted_by("a/b/c", "a/b/c/d"));
    }

    #[test]
    fn a_plus_in_the_rule_covers_one_level() {
        assert!(topic_permitted_by("a/+/c", "a/b/c"));
        assert!(topic_permitted_by("a/+/c", "a/zzz/c"));
        assert!(!topic_permitted_by("a/+/c", "a/b/x/c"));
    }

    /// The direction that matters: a client must not widen its own rule by
    /// putting a wildcard in the request.
    #[test]
    fn a_wildcard_in_the_request_does_not_match_a_literal_rule() {
        assert!(!topic_permitted_by("a/b/c", "a/+/c"));
        assert!(!topic_permitted_by("a/b/c", "a/#"));
        assert!(!topic_permitted_by("a/b/c", "#"));
        assert!(!topic_permitted_by(
            "tendrix/s/dev/%u/cmd",
            "tendrix/s/dev/+/cmd"
        ));
    }

    #[test]
    fn a_hash_in_the_rule_covers_the_rest() {
        assert!(topic_permitted_by("a/#", "a/b/c"));
        assert!(!topic_permitted_by("a/#", "b/c"));
    }
}
