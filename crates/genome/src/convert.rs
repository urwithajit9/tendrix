//! Conversions between the Genome wire types and the Seed domain types.
//!
//! Direction matters:
//!
//! * **Outbound** (`From<seed::T> for v1::T`) cannot fail. A domain value is
//!   always representable on the wire: the wire types are deliberately wider.
//! * **Inbound** (`TryFrom<v1::T> for seed::T`) can and must fail. A decoded
//!   message may be truncated, come from a newer build, or be hostile. Ids are
//!   `uint32` on the wire and `u16` in the domain; every enum has an
//!   `UNSPECIFIED` zero value that an unset field decodes to; proto3 makes every
//!   submessage optional whether or not the schema means it.
//!
//! The rule is that a malformed message produces a [`DecodeError`] and never a
//! plausible-looking wrong value. Truncating valve 65_537 to valve 1 would open
//! the wrong valve, and SAF-001 putting Heartwood in charge of every valve is
//! worth nothing if the valve number is already wrong when it arrives.

use tendrix_seed::almanac::PlantProfile;
use tendrix_seed::decide::{Decision, HoldReason, WeatherOutlook, ZoneAlert};
use tendrix_seed::msg::{Action, Alarm, CloseReason, Command, CommandSource, RejectReason};
use tendrix_seed::time::Ts;
use tendrix_seed::zone::{Mode, MoistureReading, WateringWindow, ZoneConfig, ZoneState};
use tendrix_seed::{SensorId, ValveId, ZoneId};

use crate::v1;

/// Why a Genome message could not become a domain value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DecodeError {
    /// A submessage the schema requires was absent. Proto3 cannot express
    /// "required", so this is checked here.
    #[error("{message}.{field} is missing")]
    MissingField {
        message: &'static str,
        field: &'static str,
    },
    /// An enum field held `UNSPECIFIED` (which is what an unset field decodes
    /// to) or a value this build does not know, probably from a newer sender.
    #[error("{enum_name} has no value {value}")]
    UnknownEnum { enum_name: &'static str, value: i32 },
    /// A `oneof` arrived with nothing set, so the message has no meaning.
    #[error("{message} has no variant set")]
    EmptyOneof { message: &'static str },
    /// An identifier did not fit its domain type. Domain ids are `u16`.
    #[error("{field} value {value} is out of range")]
    IdOutOfRange { field: &'static str, value: u32 },
    /// A number was in range for its wire type but not for what it means.
    #[error("{field} value {value} is not valid here")]
    OutOfRange { field: &'static str, value: u64 },
}

impl DecodeError {
    const fn missing(message: &'static str, field: &'static str) -> Self {
        Self::MissingField { message, field }
    }
}

// ---------------------------------------------------------------------------
// Identifiers: uint32 on the wire, u16 in the domain
// ---------------------------------------------------------------------------

macro_rules! id_convert {
    ($seed:ty, $wire:ty, $name:literal) => {
        impl From<$seed> for $wire {
            fn from(v: $seed) -> Self {
                Self {
                    value: u32::from(v.0),
                }
            }
        }

        impl TryFrom<$wire> for $seed {
            type Error = DecodeError;

            fn try_from(v: $wire) -> Result<Self, Self::Error> {
                u16::try_from(v.value)
                    .map(Self)
                    .map_err(|_| DecodeError::IdOutOfRange {
                        field: $name,
                        value: v.value,
                    })
            }
        }
    };
}

id_convert!(ZoneId, v1::ZoneId, "ZoneId");
id_convert!(ValveId, v1::ValveId, "ValveId");
id_convert!(SensorId, v1::SensorId, "SensorId");

/// Unwraps an `Option<wire id>` into a domain id, naming the field if absent.
fn need<W, S>(field: Option<W>, message: &'static str, name: &'static str) -> Result<S, DecodeError>
where
    S: TryFrom<W, Error = DecodeError>,
{
    S::try_from(field.ok_or(DecodeError::missing(message, name))?)
}

// ---------------------------------------------------------------------------
// Enumerations
//
// Each maps the domain value to the wire value and back. `UNSPECIFIED` and
// anything unknown is an error: guessing would hide a version mismatch behind
// an arbitrary behaviour.
// ---------------------------------------------------------------------------

macro_rules! enum_convert {
    ($seed:ty, $wire:ty, $name:literal, $( $s:path => $w:ident ),+ $(,)?) => {
        impl From<$seed> for $wire {
            fn from(v: $seed) -> Self {
                match v {
                    $( $s => Self::$w, )+
                }
            }
        }

        impl TryFrom<$wire> for $seed {
            type Error = DecodeError;

            fn try_from(v: $wire) -> Result<Self, Self::Error> {
                match v {
                    $( <$wire>::$w => Ok($s), )+
                    other => Err(DecodeError::UnknownEnum {
                        enum_name: $name,
                        value: other as i32,
                    }),
                }
            }
        }
    };
}

/// Reads an `i32` enumeration field from the wire into its domain value.
fn decode_enum<W, S>(value: i32, name: &'static str) -> Result<S, DecodeError>
where
    W: TryFrom<i32>,
    S: TryFrom<W, Error = DecodeError>,
{
    let wire = W::try_from(value).map_err(|_| DecodeError::UnknownEnum {
        enum_name: name,
        value,
    })?;
    S::try_from(wire)
}

enum_convert!(
    CommandSource,
    v1::CommandSource,
    "CommandSource",
    CommandSource::Automation => Automation,
    CommandSource::User => User,
    CommandSource::Schedule => Schedule,
);

enum_convert!(
    CloseReason,
    v1::CloseReason,
    "CloseReason",
    CloseReason::Completed => Completed,
    CloseReason::Requested => Requested,
    CloseReason::MaxRunTime => MaxRunTime,
    CloseReason::DailyLimit => DailyLimit,
    CloseReason::Lockout => Lockout,
    CloseReason::NoFlow => NoFlow,
    CloseReason::TankLow => TankLow,
    CloseReason::EngineSilent => EngineSilent,
    CloseReason::Frost => Frost,
    CloseReason::Unreachable => Unreachable,
    CloseReason::Restart => Restart,
);

enum_convert!(
    RejectReason,
    v1::RejectReason,
    "RejectReason",
    RejectReason::Lockout => Lockout,
    RejectReason::Busy => Busy,
    RejectReason::DailyLimit => DailyLimit,
    RejectReason::Frost => Frost,
    RejectReason::TankLow => TankLow,
    RejectReason::TankUnknown => TankUnknown,
    RejectReason::UnknownValve => UnknownValve,
    RejectReason::ZeroDuration => ZeroDuration,
    RejectReason::AlreadyOpen => AlreadyOpen,
    RejectReason::ValveFault => ValveFault,
    RejectReason::ValveUnreachable => ValveUnreachable,
    RejectReason::LeakSensingOffline => LeakSensingOffline,
);

enum_convert!(
    Mode,
    v1::Mode,
    "Mode",
    Mode::Watch => Watch,
    Mode::Ask => Ask,
    Mode::Auto => Auto,
);

enum_convert!(
    HoldReason,
    v1::HoldReason,
    "HoldReason",
    HoldReason::MoistEnough => MoistEnough,
    HoldReason::WateringNow => WateringNow,
    HoldReason::Soaking => Soaking,
    HoldReason::NoReading => NoReading,
    HoldReason::DailyLimit => DailyLimit,
    HoldReason::RainExpected => RainExpected,
    HoldReason::OutsideWindow => OutsideWindow,
);

// ---------------------------------------------------------------------------
// Commands (Cambium, the app and schedules -> Heartwood)
// ---------------------------------------------------------------------------

impl From<Command> for v1::Command {
    fn from(c: Command) -> Self {
        let kind = match c {
            Command::OpenValve {
                valve,
                duration_s,
                source,
            } => v1::command::Kind::OpenValve(v1::OpenValve {
                valve: Some(valve.into()),
                duration_s,
                source: v1::CommandSource::from(source) as i32,
            }),
            Command::CloseValve { valve } => v1::command::Kind::CloseValve(v1::CloseValve {
                valve: Some(valve.into()),
            }),
            Command::CloseAll => v1::command::Kind::CloseAll(v1::CloseAll {}),
            Command::ResetLockout => v1::command::Kind::ResetLockout(v1::ResetLockout {}),
        };
        Self {
            at: 0,
            command_id: String::new(),
            kind: Some(kind),
        }
    }
}

impl TryFrom<v1::Command> for Command {
    type Error = DecodeError;

    fn try_from(c: v1::Command) -> Result<Self, Self::Error> {
        match c
            .kind
            .ok_or(DecodeError::EmptyOneof { message: "Command" })?
        {
            v1::command::Kind::OpenValve(o) => Ok(Self::OpenValve {
                valve: need(o.valve, "OpenValve", "valve")?,
                duration_s: o.duration_s,
                source: decode_enum::<v1::CommandSource, _>(o.source, "CommandSource")?,
            }),
            v1::command::Kind::CloseValve(c) => Ok(Self::CloseValve {
                valve: need(c.valve, "CloseValve", "valve")?,
            }),
            v1::command::Kind::CloseAll(_) => Ok(Self::CloseAll),
            v1::command::Kind::ResetLockout(_) => Ok(Self::ResetLockout),
        }
    }
}

// ---------------------------------------------------------------------------
// Alarms and actions (Heartwood -> everyone)
// ---------------------------------------------------------------------------

impl From<Alarm> for v1::Alarm {
    fn from(a: Alarm) -> Self {
        use v1::alarm::Kind;
        let kind = match a {
            Alarm::Leak { sensor } => Kind::Leak(sensor.into()),
            Alarm::UnexpectedFlow { lpm } => Kind::UnexpectedFlowLpm(lpm),
            Alarm::NoFlow { valve } => Kind::NoFlow(valve.into()),
            Alarm::TankLow { pct } => Kind::TankLowPct(pct),
            Alarm::EngineSilent => Kind::EngineSilent(true),
            Alarm::Frost { temp_c } => Kind::FrostTempC(temp_c),
            Alarm::StemUnreachable { valve } => Kind::StemUnreachable(valve.into()),
            Alarm::GuardOffline { sensor } => Kind::GuardOffline(sensor.into()),
            Alarm::StateLost => Kind::StateLost(true),
        };
        Self {
            // Derived, for consumers that do not know every alarm variant. The
            // receiver recomputes it rather than trusting it.
            locks_out: a.locks_out(),
            kind: Some(kind),
        }
    }
}

impl TryFrom<v1::Alarm> for Alarm {
    type Error = DecodeError;

    fn try_from(a: v1::Alarm) -> Result<Self, Self::Error> {
        use v1::alarm::Kind;
        // `a.locks_out` is deliberately ignored: whether an alarm locks out is a
        // property of this build's safety rules, not something a sender decides.
        match a.kind.ok_or(DecodeError::EmptyOneof { message: "Alarm" })? {
            Kind::Leak(s) => Ok(Self::Leak {
                sensor: s.try_into()?,
            }),
            Kind::UnexpectedFlowLpm(lpm) => Ok(Self::UnexpectedFlow { lpm }),
            Kind::NoFlow(v) => Ok(Self::NoFlow {
                valve: v.try_into()?,
            }),
            Kind::TankLowPct(pct) => Ok(Self::TankLow { pct }),
            Kind::EngineSilent(_) => Ok(Self::EngineSilent),
            Kind::FrostTempC(temp_c) => Ok(Self::Frost { temp_c }),
            Kind::StemUnreachable(v) => Ok(Self::StemUnreachable {
                valve: v.try_into()?,
            }),
            Kind::GuardOffline(s) => Ok(Self::GuardOffline {
                sensor: s.try_into()?,
            }),
            Kind::StateLost(_) => Ok(Self::StateLost),
        }
    }
}

impl From<Action> for v1::Action {
    fn from(a: Action) -> Self {
        use v1::action::Kind;
        let kind = match a {
            Action::SupplyOn => Kind::SupplyOn(true),
            Action::SupplyOff => Kind::SupplyOff(true),
            Action::OpenValve { valve, until } => Kind::ValveOpened(v1::ValveOpened {
                valve: Some(valve.into()),
                until: until.0,
            }),
            Action::CloseValve {
                valve,
                reason,
                ran_s,
            } => Kind::ValveClosed(v1::ValveClosed {
                valve: Some(valve.into()),
                reason: v1::CloseReason::from(reason) as i32,
                ran_s,
            }),
            Action::Rejected { valve, reason } => Kind::Rejected(v1::Rejected {
                valve: valve.map(Into::into),
                reason: v1::RejectReason::from(reason) as i32,
            }),
            Action::Alarm(al) => Kind::Alarm(al.into()),
            Action::LockoutCleared => Kind::LockoutCleared(true),
        };
        Self {
            at: 0,
            kind: Some(kind),
        }
    }
}

impl TryFrom<v1::Action> for Action {
    type Error = DecodeError;

    fn try_from(a: v1::Action) -> Result<Self, Self::Error> {
        use v1::action::Kind;
        match a
            .kind
            .ok_or(DecodeError::EmptyOneof { message: "Action" })?
        {
            Kind::SupplyOn(_) => Ok(Self::SupplyOn),
            Kind::SupplyOff(_) => Ok(Self::SupplyOff),
            Kind::ValveOpened(o) => Ok(Self::OpenValve {
                valve: need(o.valve, "ValveOpened", "valve")?,
                until: Ts(o.until),
            }),
            Kind::ValveClosed(c) => Ok(Self::CloseValve {
                valve: need(c.valve, "ValveClosed", "valve")?,
                reason: decode_enum::<v1::CloseReason, _>(c.reason, "CloseReason")?,
                ran_s: c.ran_s,
            }),
            Kind::Rejected(r) => Ok(Self::Rejected {
                valve: r.valve.map(ValveId::try_from).transpose()?,
                reason: decode_enum::<v1::RejectReason, _>(r.reason, "RejectReason")?,
            }),
            Kind::Alarm(al) => Ok(Self::Alarm(al.try_into()?)),
            Kind::LockoutCleared(_) => Ok(Self::LockoutCleared),
        }
    }
}

// ---------------------------------------------------------------------------
// Zones
// ---------------------------------------------------------------------------

impl From<WateringWindow> for v1::WateringWindow {
    fn from(w: WateringWindow) -> Self {
        Self {
            start_hour: u32::from(w.start_hour),
            end_hour: u32::from(w.end_hour),
        }
    }
}

impl TryFrom<v1::WateringWindow> for WateringWindow {
    type Error = DecodeError;

    fn try_from(w: v1::WateringWindow) -> Result<Self, Self::Error> {
        let hour = |value: u32, field: &'static str| {
            if value < 24 {
                // Always fits: checked above.
                Ok(value as u8)
            } else {
                Err(DecodeError::OutOfRange {
                    field,
                    value: u64::from(value),
                })
            }
        };
        Ok(Self::new(
            hour(w.start_hour, "WateringWindow.start_hour")?,
            hour(w.end_hour, "WateringWindow.end_hour")?,
        ))
    }
}

impl From<MoistureReading> for v1::MoistureReading {
    fn from(m: MoistureReading) -> Self {
        Self {
            pct: m.pct,
            at: m.at.0,
        }
    }
}

impl From<v1::MoistureReading> for MoistureReading {
    fn from(m: v1::MoistureReading) -> Self {
        Self {
            pct: m.pct,
            at: Ts(m.at),
        }
    }
}

impl From<ZoneConfig> for v1::ZoneConfig {
    fn from(z: ZoneConfig) -> Self {
        Self {
            zone: Some(z.id.into()),
            name: z.name,
            profile_key: z.profile_key,
            valve: Some(z.valve.into()),
            mode: v1::Mode::from(z.mode) as i32,
            outdoor: z.outdoor,
            windows: z.windows.into_iter().map(Into::into).collect(),
            pulse_s: z.pulse_s,
            soak_s: z.soak_s,
            max_daily_s: z.max_daily_s,
            stale_after_s: z.stale_after_s,
            rain_skip_mm: z.rain_skip_mm,
            heat_boost_at_c: z.heat_boost_at_c,
            heat_boost_pct: z.heat_boost_pct,
            fallback: z.fallback,
        }
    }
}

impl TryFrom<v1::ZoneConfig> for ZoneConfig {
    type Error = DecodeError;

    fn try_from(z: v1::ZoneConfig) -> Result<Self, Self::Error> {
        Ok(Self {
            id: need(z.zone, "ZoneConfig", "zone")?,
            name: z.name,
            profile_key: z.profile_key,
            valve: need(z.valve, "ZoneConfig", "valve")?,
            mode: decode_enum::<v1::Mode, _>(z.mode, "Mode")?,
            outdoor: z.outdoor,
            windows: z
                .windows
                .into_iter()
                .map(WateringWindow::try_from)
                .collect::<Result<_, _>>()?,
            pulse_s: z.pulse_s,
            soak_s: z.soak_s,
            max_daily_s: z.max_daily_s,
            stale_after_s: z.stale_after_s,
            rain_skip_mm: z.rain_skip_mm,
            heat_boost_at_c: z.heat_boost_at_c,
            heat_boost_pct: z.heat_boost_pct,
            fallback: z.fallback,
        })
    }
}

// `ZoneState` carries no id of its own; the wire message does, because it is
// published per zone on a retained topic (HUB-022). The pair is the unit that
// converts.
impl From<(ZoneId, ZoneState)> for v1::ZoneState {
    fn from((zone, s): (ZoneId, ZoneState)) -> Self {
        Self {
            zone: Some(zone.into()),
            moisture: s.moisture.map(Into::into),
            watering_now: s.watering_now,
            last_watering_end: s.last_watering_end.map(|t| t.0),
            in_cycle: s.in_cycle,
            approved: s.approved,
            day: s.day,
            watered_today_s: s.watered_today_s,
            last_fallback: s.last_fallback.map(|t| t.0),
        }
    }
}

impl TryFrom<v1::ZoneState> for (ZoneId, ZoneState) {
    type Error = DecodeError;

    fn try_from(s: v1::ZoneState) -> Result<Self, Self::Error> {
        let zone: ZoneId = need(s.zone, "ZoneState", "zone")?;
        Ok((
            zone,
            ZoneState {
                moisture: s.moisture.map(Into::into),
                watering_now: s.watering_now,
                last_watering_end: s.last_watering_end.map(Ts),
                in_cycle: s.in_cycle,
                approved: s.approved,
                day: s.day,
                watered_today_s: s.watered_today_s,
                last_fallback: s.last_fallback.map(Ts),
            },
        ))
    }
}

// ---------------------------------------------------------------------------
// Plant profiles (Almanac)
// ---------------------------------------------------------------------------

impl From<PlantProfile> for v1::PlantProfile {
    fn from(p: PlantProfile) -> Self {
        Self {
            key: p.key.into_owned(),
            name: p.name.into_owned(),
            moisture_low: p.moisture_low,
            moisture_high: p.moisture_high,
            temp_min_c: p.temp_min_c,
            temp_max_c: p.temp_max_c,
            humidity_min: p.humidity_min,
            humidity_max: p.humidity_max,
        }
    }
}

impl From<v1::PlantProfile> for PlantProfile {
    fn from(p: v1::PlantProfile) -> Self {
        Self {
            key: p.key.into(),
            name: p.name.into(),
            moisture_low: p.moisture_low,
            moisture_high: p.moisture_high,
            temp_min_c: p.temp_min_c,
            temp_max_c: p.temp_max_c,
            humidity_min: p.humidity_min,
            humidity_max: p.humidity_max,
        }
    }
}

// ---------------------------------------------------------------------------
// Weather and decisions
// ---------------------------------------------------------------------------

// There is deliberately no `From<WeatherOutlook> for v1::WeatherOutlook`.
//
// `seed::decide::WeatherOutlook` is the *decision input* and has no
// timestamp, correctly — `decide_watering` is given `now` separately.
// The wire message does have one, and HUB-027 ages the forecast by it.
// A `From` can only fill that field with a guess, and the one it used
// to fill in was `at: 0`: every outlook published through it claimed to
// have been forecast in 1970, which the receiver then ignored and
// replaced with its own receive time. Both halves of that were wrong
// and they cancelled out, which is why it survived.
//
// Callers state when the forecast was made. `Bus::publish_weather`
// takes it as an argument.

impl From<v1::WeatherOutlook> for WeatherOutlook {
    fn from(w: v1::WeatherOutlook) -> Self {
        Self {
            rain_next_12h_mm: w.rain_next_12h_mm,
            max_temp_next_24h_c: w.max_temp_next_24h_c,
        }
    }
}

impl From<ZoneAlert> for v1::ZoneAlert {
    fn from(a: ZoneAlert) -> Self {
        use v1::zone_alert::Kind;
        let kind = match a {
            ZoneAlert::NoReading => Kind::NoReading(true),
            ZoneAlert::SensorStale { last_seen } => Kind::SensorStaleLastSeen(last_seen.0),
            ZoneAlert::Waterlogged { pct } => Kind::WaterloggedPct(pct),
            ZoneAlert::DailyLimitReached { pct } => Kind::DailyLimitReachedPct(pct),
        };
        Self { kind: Some(kind) }
    }
}

impl TryFrom<v1::ZoneAlert> for ZoneAlert {
    type Error = DecodeError;

    fn try_from(a: v1::ZoneAlert) -> Result<Self, Self::Error> {
        use v1::zone_alert::Kind;
        match a.kind.ok_or(DecodeError::EmptyOneof {
            message: "ZoneAlert",
        })? {
            Kind::NoReading(_) => Ok(Self::NoReading),
            Kind::SensorStaleLastSeen(at) => Ok(Self::SensorStale { last_seen: Ts(at) }),
            Kind::WaterloggedPct(pct) => Ok(Self::Waterlogged { pct }),
            Kind::DailyLimitReachedPct(pct) => Ok(Self::DailyLimitReached { pct }),
        }
    }
}

impl From<Decision> for v1::Decision {
    fn from(d: Decision) -> Self {
        use v1::decision::{Hold, Kind, Notify, Suggest, Water};
        let kind = match d {
            Decision::Hold { reason, alert } => Kind::Hold(Hold {
                reason: v1::HoldReason::from(reason) as i32,
                alert: alert.map(Into::into),
            }),
            Decision::Water {
                duration_s,
                pct,
                emergency,
                fallback,
            } => Kind::Water(Water {
                duration_s,
                pct,
                emergency,
                fallback,
            }),
            Decision::Suggest { duration_s, pct } => Kind::Suggest(Suggest { duration_s, pct }),
            Decision::Notify { pct } => Kind::Notify(Notify { pct }),
        };
        Self { kind: Some(kind) }
    }
}

impl TryFrom<v1::Decision> for Decision {
    type Error = DecodeError;

    fn try_from(d: v1::Decision) -> Result<Self, Self::Error> {
        use v1::decision::Kind;
        match d.kind.ok_or(DecodeError::EmptyOneof {
            message: "Decision",
        })? {
            Kind::Hold(h) => Ok(Self::Hold {
                reason: decode_enum::<v1::HoldReason, _>(h.reason, "HoldReason")?,
                alert: h.alert.map(ZoneAlert::try_from).transpose()?,
            }),
            Kind::Water(w) => Ok(Self::Water {
                duration_s: w.duration_s,
                pct: w.pct,
                emergency: w.emergency,
                fallback: w.fallback,
            }),
            Kind::Suggest(s) => Ok(Self::Suggest {
                duration_s: s.duration_s,
                pct: s.pct,
            }),
            Kind::Notify(n) => Ok(Self::Notify { pct: n.pct }),
        }
    }
}
