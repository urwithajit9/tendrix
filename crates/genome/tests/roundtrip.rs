//! Genome ↔ Seed conversions (P1-T05, PRO-001…004).
//!
//! Two things are checked here, and the second matters more:
//!
//! 1. **Lossless round-trips.** Every `seed::msg` type survives
//!    `seed → Genome → bytes → Genome → seed` unchanged. If it did not, a
//!    command would mean something different by the time it reached Heartwood.
//! 2. **Malformed input is rejected, not guessed.** Anything arriving off the
//!    network may be truncated, from a newer build, or hostile. Decoding must
//!    produce an error — never a valid-looking `ValveId` that happens to be the
//!    wrong valve. SAF-001 puts Heartwood in charge of every valve; that is
//!    worth nothing if the valve number is wrong before Heartwood sees it.

use core::fmt::Debug;

use proptest::prelude::*;
use prost::Message;

use tendrix_genome::{v1, DecodeError};
use tendrix_seed::almanac::PlantProfile;
use tendrix_seed::decide::{Decision, HoldReason, WeatherOutlook, ZoneAlert};
use tendrix_seed::msg::{Action, Alarm, CloseReason, Command, CommandSource, RejectReason};
use tendrix_seed::time::{Ts, MINUTE};
use tendrix_seed::zone::{Mode, MoistureReading, WateringWindow, ZoneConfig, ZoneState};
use tendrix_seed::{SensorId, ValveId, ZoneId};

/// Converts to the wire type, encodes it, decodes it and converts back — the
/// whole path a message takes between two processes.
#[allow(clippy::expect_used)]
fn through_the_wire<S, W>(value: S) -> S
where
    S: Clone + Debug + PartialEq + TryFrom<W>,
    W: Message + Default + From<S>,
    <S as TryFrom<W>>::Error: Debug,
{
    let bytes = W::from(value).encode_to_vec();
    let decoded = W::decode(bytes.as_slice()).expect("a message we just encoded must decode");
    S::try_from(decoded).expect("a message we just encoded must convert back")
}

/// Asserts the value is unchanged by the trip.
#[track_caller]
fn survives<S, W>(value: S)
where
    S: Clone + Debug + PartialEq + TryFrom<W>,
    W: Message + Default + From<S>,
    <S as TryFrom<W>>::Error: Debug,
{
    let back = through_the_wire::<S, W>(value.clone());
    assert_eq!(value, back, "value changed on the wire");
}

// ---------------------------------------------------------------------------
// Strategies over the domain types
// ---------------------------------------------------------------------------

fn zone() -> impl Strategy<Value = ZoneId> {
    any::<u16>().prop_map(ZoneId)
}
fn valve() -> impl Strategy<Value = ValveId> {
    any::<u16>().prop_map(ValveId)
}
fn sensor() -> impl Strategy<Value = SensorId> {
    any::<u16>().prop_map(SensorId)
}
fn ts() -> impl Strategy<Value = Ts> {
    any::<u64>().prop_map(Ts)
}

/// Any f32 except NaN. Protobuf `float` is IEEE-754 binary32, so every other
/// value — including infinities and subnormals — must survive bit-exactly.
fn finite() -> impl Strategy<Value = f32> {
    any::<f32>().prop_filter("NaN is not equal to itself", |f| !f.is_nan())
}

fn command_source() -> impl Strategy<Value = CommandSource> {
    prop_oneof![
        Just(CommandSource::Automation),
        Just(CommandSource::User),
        Just(CommandSource::Schedule),
    ]
}

fn close_reason() -> impl Strategy<Value = CloseReason> {
    prop_oneof![
        Just(CloseReason::Completed),
        Just(CloseReason::Requested),
        Just(CloseReason::MaxRunTime),
        Just(CloseReason::DailyLimit),
        Just(CloseReason::Lockout),
        Just(CloseReason::NoFlow),
        Just(CloseReason::TankLow),
        Just(CloseReason::EngineSilent),
        Just(CloseReason::Frost),
        Just(CloseReason::Unreachable),
        Just(CloseReason::Restart),
    ]
}

fn reject_reason() -> impl Strategy<Value = RejectReason> {
    prop_oneof![
        Just(RejectReason::Lockout),
        Just(RejectReason::Busy),
        Just(RejectReason::DailyLimit),
        Just(RejectReason::Frost),
        Just(RejectReason::TankLow),
        Just(RejectReason::TankUnknown),
        Just(RejectReason::UnknownValve),
        Just(RejectReason::ZeroDuration),
        Just(RejectReason::AlreadyOpen),
        Just(RejectReason::ValveFault),
        Just(RejectReason::ValveUnreachable),
        Just(RejectReason::LeakSensingOffline),
    ]
}

fn alarm() -> impl Strategy<Value = Alarm> {
    prop_oneof![
        sensor().prop_map(|sensor| Alarm::Leak { sensor }),
        finite().prop_map(|lpm| Alarm::UnexpectedFlow { lpm }),
        valve().prop_map(|valve| Alarm::NoFlow { valve }),
        finite().prop_map(|pct| Alarm::TankLow { pct }),
        Just(Alarm::EngineSilent),
        finite().prop_map(|temp_c| Alarm::Frost { temp_c }),
        valve().prop_map(|valve| Alarm::StemUnreachable { valve }),
        sensor().prop_map(|sensor| Alarm::GuardOffline { sensor }),
        Just(Alarm::StateLost),
    ]
}

fn command() -> impl Strategy<Value = Command> {
    prop_oneof![
        (valve(), any::<u64>(), command_source()).prop_map(|(valve, duration_s, source)| {
            Command::OpenValve {
                valve,
                duration_s,
                source,
            }
        }),
        valve().prop_map(|valve| Command::CloseValve { valve }),
        Just(Command::CloseAll),
        Just(Command::ResetLockout),
    ]
}

fn action() -> impl Strategy<Value = Action> {
    prop_oneof![
        Just(Action::SupplyOn),
        Just(Action::SupplyOff),
        (valve(), ts()).prop_map(|(valve, until)| Action::OpenValve { valve, until }),
        (valve(), close_reason(), any::<u64>()).prop_map(|(valve, reason, ran_s)| {
            Action::CloseValve {
                valve,
                reason,
                ran_s,
            }
        }),
        (proptest::option::of(valve()), reject_reason())
            .prop_map(|(valve, reason)| Action::Rejected { valve, reason }),
        alarm().prop_map(Action::Alarm),
        Just(Action::LockoutCleared),
    ]
}

// ---------------------------------------------------------------------------
// Done when: every seed::msg type round-trips losslessly (property test)
// ---------------------------------------------------------------------------

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    #[test]
    fn command_source_survives(v in command_source()) {
        // CommandSource travels inside OpenValve; check it there.
        survives::<Command, v1::Command>(Command::OpenValve {
            valve: ValveId(1),
            duration_s: 60,
            source: v,
        });
    }

    #[test]
    fn command_survives(v in command()) {
        survives::<Command, v1::Command>(v);
    }

    #[test]
    fn action_survives(v in action()) {
        survives::<Action, v1::Action>(v);
    }

    #[test]
    fn alarm_survives(v in alarm()) {
        survives::<Alarm, v1::Alarm>(v);
    }

    #[test]
    fn close_reason_survives(v in close_reason()) {
        survives::<Action, v1::Action>(Action::CloseValve {
            valve: ValveId(2),
            reason: v,
            ran_s: 4 * MINUTE,
        });
    }

    #[test]
    fn reject_reason_survives(v in reject_reason()) {
        survives::<Action, v1::Action>(Action::Rejected {
            valve: Some(ValveId(2)),
            reason: v,
        });
    }

    /// `locks_out` is derived data on the wire (the sender fills it in for
    /// consumers that do not know every alarm). Whatever it says, the decoded
    /// alarm must agree with what this build computes.
    #[test]
    fn alarm_locks_out_is_never_taken_from_the_wire(v in alarm(), claim in any::<bool>()) {
        let mut wire = v1::Alarm::from(v);
        wire.locks_out = claim;
        let back = Alarm::try_from(wire).expect("convert back");
        prop_assert_eq!(back, v);
        prop_assert_eq!(back.locks_out(), v.locks_out());
    }
}

// ---------------------------------------------------------------------------
// The other converted domain types
// ---------------------------------------------------------------------------

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    /// Not `survives`, which needs a `From<domain> for wire` — and there
    /// deliberately is none for the outlook, because the wire message has
    /// an `at` the domain type does not and a conversion could only
    /// invent it. The one that existed filled in `at: 0`, and HUB-027
    /// then aged every forecast from 1970 before the receiver quietly
    /// replaced it with its own clock.
    ///
    /// So the trip is tested where it is real: the wire message keeps
    /// every field, and the projection onto the domain type keeps the two
    /// it is supposed to.
    #[test]
    fn weather_outlook_survives(
        rain in finite(),
        max_temp in proptest::option::of(finite()),
        at in ts(),
    ) {
        let sent = v1::WeatherOutlook {
            at: at.0,
            rain_next_12h_mm: rain,
            max_temp_next_24h_c: max_temp,
        };
        let back = v1::WeatherOutlook::decode(sent.encode_to_vec().as_slice())
            .expect("a message we just encoded");

        prop_assert_eq!(back.at, at.0, "the timestamp HUB-027 ages it by");
        prop_assert_eq!(back.rain_next_12h_mm, rain);
        prop_assert_eq!(back.max_temp_next_24h_c, max_temp);

        let domain = WeatherOutlook::from(back);
        prop_assert_eq!(domain.rain_next_12h_mm, rain);
        prop_assert_eq!(domain.max_temp_next_24h_c, max_temp);
    }

    #[test]
    fn moisture_reading_survives(pct in finite(), at in ts()) {
        survives::<MoistureReading, v1::MoistureReading>(MoistureReading { pct, at });
    }

    #[test]
    fn watering_window_survives(start_hour in 0u8..24, end_hour in 0u8..24) {
        survives::<WateringWindow, v1::WateringWindow>(
            WateringWindow::new(start_hour, end_hour),
        );
    }

    #[test]
    fn zone_state_survives(
        id in zone(),
        moisture in proptest::option::of((finite(), ts())),
        watering_now in any::<bool>(),
        last_watering_end in proptest::option::of(ts()),
        in_cycle in any::<bool>(),
        approved in any::<bool>(),
        day in any::<i64>(),
        watered_today_s in any::<u64>(),
        last_fallback in proptest::option::of(ts()),
    ) {
        survives::<(ZoneId, ZoneState), v1::ZoneState>((
            id,
            ZoneState {
                moisture: moisture.map(|(pct, at)| MoistureReading { pct, at }),
                watering_now,
                last_watering_end,
                in_cycle,
                approved,
                day,
                watered_today_s,
                last_fallback,
            },
        ));
    }
}

#[test]
fn zone_config_survives() {
    survives::<ZoneConfig, v1::ZoneConfig>(ZoneConfig::new(
        ZoneId(1),
        "Basil pot",
        "basil",
        ValveId(1),
    ));
    survives::<ZoneConfig, v1::ZoneConfig>(
        ZoneConfig::new(ZoneId(2), "Balcony bed", "tomato", ValveId(2))
            .outdoor()
            .with_mode(Mode::Ask),
    );
    // Every mode, and an empty window list ("any time").
    for mode in [Mode::Watch, Mode::Ask, Mode::Auto] {
        let mut cfg = ZoneConfig::new(ZoneId(3), "Zone", "pothos", ValveId(3)).with_mode(mode);
        cfg.windows.clear();
        survives::<ZoneConfig, v1::ZoneConfig>(cfg);
    }
    // A window that wraps past midnight.
    let mut cfg = ZoneConfig::new(ZoneId(4), "Night zone", "monstera", ValveId(4));
    cfg.windows = vec![WateringWindow::new(22, 4)];
    survives::<ZoneConfig, v1::ZoneConfig>(cfg);
}

#[test]
fn plant_profiles_survive() {
    for profile in tendrix_seed::Almanac::builtin().iter() {
        survives::<PlantProfile, v1::PlantProfile>(profile.clone());
    }
}

#[test]
fn decisions_survive() {
    survives::<Decision, v1::Decision>(Decision::Hold {
        reason: HoldReason::Soaking,
        alert: None,
    });
    for reason in [
        HoldReason::MoistEnough,
        HoldReason::WateringNow,
        HoldReason::Soaking,
        HoldReason::NoReading,
        HoldReason::DailyLimit,
        HoldReason::RainExpected,
        HoldReason::OutsideWindow,
    ] {
        survives::<Decision, v1::Decision>(Decision::Hold {
            reason,
            alert: None,
        });
    }
    for alert in [
        ZoneAlert::NoReading,
        ZoneAlert::SensorStale { last_seen: Ts(900) },
        ZoneAlert::Waterlogged { pct: 62.5 },
        ZoneAlert::DailyLimitReached { pct: 24.5 },
    ] {
        survives::<Decision, v1::Decision>(Decision::Hold {
            reason: HoldReason::MoistEnough,
            alert: Some(alert),
        });
    }
    survives::<Decision, v1::Decision>(Decision::Water {
        duration_s: 4 * MINUTE,
        pct: 27.5,
        emergency: true,
        fallback: false,
    });
    survives::<Decision, v1::Decision>(Decision::Water {
        duration_s: 4 * MINUTE,
        pct: 27.5,
        emergency: false,
        fallback: true,
    });
    survives::<Decision, v1::Decision>(Decision::Suggest {
        duration_s: 4 * MINUTE,
        pct: 29.5,
    });
    survives::<Decision, v1::Decision>(Decision::Notify { pct: 22.0 });
}

// ---------------------------------------------------------------------------
// Malformed input is rejected, not guessed
// ---------------------------------------------------------------------------

/// Ids are `u16` in the domain and `uint32` on the wire. A value that does not
/// fit must be refused: silently truncating 65_537 to valve 1 would open the
/// wrong valve.
#[test]
fn an_id_that_does_not_fit_is_refused() {
    let wire = v1::Command {
        at: 0,
        command_id: String::new(),
        kind: Some(v1::command::Kind::CloseValve(v1::CloseValve {
            valve: Some(v1::ValveId { value: 65_536 }),
        })),
    };
    assert_eq!(
        Command::try_from(wire),
        Err(DecodeError::IdOutOfRange {
            field: "ValveId",
            value: 65_536
        })
    );

    // The boundary itself is valid.
    let wire = v1::Command {
        at: 0,
        command_id: String::new(),
        kind: Some(v1::command::Kind::CloseValve(v1::CloseValve {
            valve: Some(v1::ValveId { value: 65_535 }),
        })),
    };
    assert_eq!(
        Command::try_from(wire),
        Ok(Command::CloseValve {
            valve: ValveId(65_535)
        })
    );
}

/// A truncated or newer-build message can arrive with no oneof variant set.
#[test]
fn an_empty_oneof_is_refused() {
    assert!(Command::try_from(v1::Command {
        at: 0,
        command_id: String::new(),
        kind: None
    })
    .is_err());
    assert!(Action::try_from(v1::Action { at: 0, kind: None }).is_err());
    assert!(Alarm::try_from(v1::Alarm {
        locks_out: false,
        kind: None
    })
    .is_err());
    assert!(Decision::try_from(v1::Decision { kind: None }).is_err());
}

/// A required submessage can be absent: proto3 makes every message field
/// optional on the wire regardless of intent.
#[test]
fn a_missing_submessage_is_refused() {
    let wire = v1::Command {
        at: 0,
        command_id: String::new(),
        kind: Some(v1::command::Kind::OpenValve(v1::OpenValve {
            valve: None,
            duration_s: 60,
            source: v1::CommandSource::Automation as i32,
        })),
    };
    assert_eq!(
        Command::try_from(wire),
        Err(DecodeError::MissingField {
            message: "OpenValve",
            field: "valve"
        })
    );
}

/// The zero value of every Genome enum is `UNSPECIFIED`, which is what a field
/// that was never set decodes to. It is not a valid domain value, and neither
/// is a number from a newer build.
#[test]
fn an_unspecified_or_unknown_enum_is_refused() {
    for value in [0, 99, -1] {
        let wire = v1::Action {
            at: 0,
            kind: Some(v1::action::Kind::ValveClosed(v1::ValveClosed {
                valve: Some(v1::ValveId { value: 1 }),
                reason: value,
                ran_s: 60,
            })),
        };
        assert!(
            Action::try_from(wire).is_err(),
            "CloseReason {value} was accepted"
        );
    }

    for value in [0, 99] {
        let wire = v1::Action {
            at: 0,
            kind: Some(v1::action::Kind::Rejected(v1::Rejected {
                valve: None,
                reason: value,
            })),
        };
        assert!(
            Action::try_from(wire).is_err(),
            "RejectReason {value} was accepted"
        );
    }

    let wire = v1::ZoneConfig {
        zone: Some(v1::ZoneId { value: 1 }),
        valve: Some(v1::ValveId { value: 1 }),
        mode: 0,
        ..Default::default()
    };
    assert!(
        ZoneConfig::try_from(wire).is_err(),
        "Mode UNSPECIFIED was accepted"
    );
}

/// A watering window carries hours as `uint32` but the domain uses 0–23.
#[test]
fn an_hour_outside_the_day_is_refused() {
    assert!(WateringWindow::try_from(v1::WateringWindow {
        start_hour: 24,
        end_hour: 4
    })
    .is_err());
    assert!(WateringWindow::try_from(v1::WateringWindow {
        start_hour: 5,
        end_hour: 99
    })
    .is_err());
    assert_eq!(
        WateringWindow::try_from(v1::WateringWindow {
            start_hour: 5,
            end_hour: 9
        }),
        Ok(WateringWindow::new(5, 9))
    );
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2048, ..ProptestConfig::default() })]

    /// Arbitrary bytes off the network: decoding may fail and conversion may
    /// fail, but neither may panic. A panic in a hub service is a restart, and
    /// a restart loop is a denial of service against the safety supervisor
    /// (SEC-010 fuzzes this properly in P6-T03; this is the cheap version).
    #[test]
    fn arbitrary_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..64)) {
        if let Ok(wire) = v1::Action::decode(bytes.as_slice()) {
            let _ = Action::try_from(wire);
        }
        if let Ok(wire) = v1::Command::decode(bytes.as_slice()) {
            let _ = Command::try_from(wire);
        }
        if let Ok(wire) = v1::ZoneConfig::decode(bytes.as_slice()) {
            let _ = ZoneConfig::try_from(wire);
        }
        if let Ok(wire) = v1::Decision::decode(bytes.as_slice()) {
            let _ = Decision::try_from(wire);
        }
    }
}
