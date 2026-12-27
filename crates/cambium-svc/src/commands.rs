//! What the app, the API and the bridges may ask Cambium to do
//! (HUB-023, spec 06 §6.2 `hub/cambium/cmd`).
//!
//! These arrive from outside the hub — the phone, Canopy, Home Assistant — so
//! the conversion from the wire is the validation boundary, the same way
//! `tendrix-genome` treats Heartwood's commands. An unknown mode or an id that
//! does not fit is refused rather than defaulted.
//!
//! Note what is *not* here: nothing in this enum opens a valve. "Water now"
//! becomes a `Command::OpenValve` addressed to **Heartwood**, which applies
//! every limit to a person exactly as it does to automation (SAF-033). That is
//! the whole reason the app talks to Cambium and not to a Stem.

use tendrix_genome::{v1, DecodeError};
use tendrix_seed::time::{Secs, Ts};
use tendrix_seed::zone::{Mode, ZoneConfig};
use tendrix_seed::{PlantProfile, ZoneId};

/// A request to Cambium.
#[derive(Debug, Clone, PartialEq)]
pub enum SiteCommand {
    SetZoneConfig(Box<ZoneConfig>),
    /// PRD-016: the site's own version of a plant profile.
    SetProfile(Box<PlantProfile>),
    SetMode {
        zone: ZoneId,
        mode: Mode,
    },
    /// Ask mode: the person said yes (F3).
    Approve {
        zone: ZoneId,
    },
    /// PRD-011. Becomes an `OpenValve` for Heartwood with `source: User`.
    WaterNow {
        zone: ZoneId,
        duration_s: Secs,
    },
    /// PRD-012. `None` means "until a person resumes".
    Hold {
        until: Option<Ts>,
    },
    Resume,
    /// PRD-018.
    SetAway {
        away: bool,
    },
}

/// PRD-011 bounds a manual run to 1–15 minutes. Heartwood would clamp a longer
/// one to `max_run_s` anyway, but refusing here means the person is told their
/// request was out of range instead of quietly getting something else.
pub const MANUAL_MIN_S: Secs = 60;
pub const MANUAL_MAX_S: Secs = 15 * 60;

impl TryFrom<v1::CambiumCommand> for SiteCommand {
    type Error = DecodeError;

    fn try_from(c: v1::CambiumCommand) -> Result<Self, Self::Error> {
        use v1::cambium_command::Kind;
        let kind = c.kind.ok_or(DecodeError::EmptyOneof {
            message: "CambiumCommand",
        })?;
        Ok(match kind {
            Kind::SetZoneConfig(z) => Self::SetZoneConfig(Box::new(ZoneConfig::try_from(z)?)),
            Kind::SetProfile(p) => Self::SetProfile(Box::new(p.into())),
            Kind::SetMode(m) => Self::SetMode {
                zone: need_zone(m.zone, "SetMode")?,
                mode: decode_mode(m.mode)?,
            },
            Kind::Approve(a) => Self::Approve {
                zone: need_zone(a.zone, "Approve")?,
            },
            Kind::WaterNow(w) => {
                if !(MANUAL_MIN_S..=MANUAL_MAX_S).contains(&w.duration_s) {
                    return Err(DecodeError::OutOfRange {
                        field: "WaterNow.duration_s",
                        value: w.duration_s,
                    });
                }
                Self::WaterNow {
                    zone: need_zone(w.zone, "WaterNow")?,
                    duration_s: w.duration_s,
                }
            }
            Kind::HoldSite(h) => Self::Hold {
                until: h.until.map(Ts),
            },
            Kind::Resume(_) => Self::Resume,
            Kind::SetAwayMode(a) => Self::SetAway { away: a.away },
        })
    }
}

fn need_zone(z: Option<v1::ZoneId>, message: &'static str) -> Result<ZoneId, DecodeError> {
    ZoneId::try_from(z.ok_or(DecodeError::MissingField {
        message,
        field: "zone",
    })?)
}

fn decode_mode(value: i32) -> Result<Mode, DecodeError> {
    let wire = v1::Mode::try_from(value).map_err(|_| DecodeError::UnknownEnum {
        enum_name: "Mode",
        value,
    })?;
    Mode::try_from(wire)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tendrix_seed::ValveId;

    fn zone_id(n: u32) -> Option<v1::ZoneId> {
        Some(v1::ZoneId { value: n })
    }

    fn wrap(kind: v1::cambium_command::Kind) -> v1::CambiumCommand {
        v1::CambiumCommand {
            at: 0,
            command_id: String::new(),
            kind: Some(kind),
        }
    }

    #[test]
    fn every_command_in_hub_023_decodes() {
        use v1::cambium_command::Kind;
        let cases = [
            Kind::SetMode(v1::cambium_command::SetMode {
                zone: zone_id(1),
                mode: v1::Mode::Auto as i32,
            }),
            Kind::Approve(v1::cambium_command::Approve { zone: zone_id(1) }),
            Kind::WaterNow(v1::cambium_command::WaterNow {
                zone: zone_id(1),
                duration_s: 300,
            }),
            Kind::HoldSite(v1::cambium_command::HoldSite { until: Some(500) }),
            Kind::Resume(v1::cambium_command::Resume {}),
            Kind::SetAwayMode(v1::cambium_command::SetAwayMode { away: true }),
        ];
        for kind in cases {
            SiteCommand::try_from(wrap(kind.clone()))
                .unwrap_or_else(|e| panic!("{kind:?} did not decode: {e}"));
        }
        // And a zone config, which carries the most fields.
        let cfg = ZoneConfig::new(ZoneId(1), "Basil", "basil", ValveId(1)).outdoor();
        let decoded = SiteCommand::try_from(wrap(v1::cambium_command::Kind::SetZoneConfig(
            v1::ZoneConfig::from(cfg.clone()),
        )))
        .expect("zone config");
        assert_eq!(decoded, SiteCommand::SetZoneConfig(Box::new(cfg)));
    }

    #[test]
    fn a_hold_without_an_end_time_is_until_resumed() {
        let c = SiteCommand::try_from(wrap(v1::cambium_command::Kind::HoldSite(
            v1::cambium_command::HoldSite { until: None },
        )))
        .expect("hold");
        assert_eq!(c, SiteCommand::Hold { until: None });
    }

    /// PRD-011: 1–15 minutes. A person asking for an hour is told no, rather
    /// than silently getting fifteen minutes.
    #[test]
    fn a_manual_run_outside_one_to_fifteen_minutes_is_refused() {
        for duration in [0, 30, 59, MANUAL_MAX_S + 1, 3_600] {
            let r = SiteCommand::try_from(wrap(v1::cambium_command::Kind::WaterNow(
                v1::cambium_command::WaterNow {
                    zone: zone_id(1),
                    duration_s: duration,
                },
            )));
            assert!(r.is_err(), "{duration} s was accepted");
        }
        for duration in [MANUAL_MIN_S, 300, MANUAL_MAX_S] {
            let r = SiteCommand::try_from(wrap(v1::cambium_command::Kind::WaterNow(
                v1::cambium_command::WaterNow {
                    zone: zone_id(1),
                    duration_s: duration,
                },
            )));
            assert!(r.is_ok(), "{duration} s was refused");
        }
    }

    #[test]
    fn a_malformed_command_is_refused_not_guessed() {
        // No variant set.
        assert!(SiteCommand::try_from(v1::CambiumCommand {
            at: 0,
            command_id: String::new(),
            kind: None
        })
        .is_err());
        // Missing zone.
        assert!(
            SiteCommand::try_from(wrap(v1::cambium_command::Kind::Approve(
                v1::cambium_command::Approve { zone: None }
            )))
            .is_err()
        );
        // UNSPECIFIED and unknown modes.
        for mode in [0, 99] {
            assert!(
                SiteCommand::try_from(wrap(v1::cambium_command::Kind::SetMode(
                    v1::cambium_command::SetMode {
                        zone: zone_id(1),
                        mode,
                    }
                )))
                .is_err(),
                "mode {mode} was accepted"
            );
        }
        // A zone id that does not fit the domain type.
        assert!(
            SiteCommand::try_from(wrap(v1::cambium_command::Kind::Approve(
                v1::cambium_command::Approve {
                    zone: Some(v1::ZoneId { value: 70_000 })
                }
            )))
            .is_err()
        );
    }
}
