//! Every public Seed type survives a serde round-trip (P1-T01).
//!
//! These types cross process and language boundaries: Heartwood's persisted
//! safety state, `cambium.db`, the local and cloud REST APIs, and the app
//! bindings. A type that cannot be deserialized cannot be stored or sent, so
//! the round-trip is checked here rather than discovered later in a service.
//!
//! Run with `cargo test --all-features`.
#![cfg(feature = "serde")]

use core::fmt::Debug;

use serde::de::DeserializeOwned;
use serde::Serialize;

use tendrix_seed::almanac::{Almanac, PlantProfile};
use tendrix_seed::decide::{Decision, HoldReason, WeatherOutlook, ZoneAlert};
use tendrix_seed::msg::{Action, Alarm, CloseReason, Command, CommandSource, RejectReason};
use tendrix_seed::time::{Ts, MINUTE};
use tendrix_seed::zone::{Mode, MoistureReading, WateringWindow, ZoneConfig, ZoneState};
use tendrix_seed::{SensorId, ValveId, ZoneId};

/// Serializes to JSON, reads it back, and requires an identical value.
///
/// Float payloads in the fixtures below are exactly representable in binary so
/// that equality is meaningful.
// `allow-expect-in-tests` only covers `#[test]` functions, not helpers they call.
#[allow(clippy::expect_used)]
#[track_caller]
fn roundtrip<T>(value: T)
where
    T: Serialize + DeserializeOwned + PartialEq + Debug,
{
    let json = serde_json::to_string(&value).expect("serialize");
    let back: T = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(value, back, "round-trip changed the value (json: {json})");
}

#[test]
fn identifiers_and_time_roundtrip() {
    roundtrip(ZoneId(7));
    roundtrip(ValveId(3));
    roundtrip(SensorId(50));
    roundtrip(Ts(1_760_000_000));
    roundtrip(Ts::default());
}

#[test]
fn zone_types_roundtrip() {
    for mode in [Mode::Watch, Mode::Ask, Mode::Auto] {
        roundtrip(mode);
    }
    roundtrip(WateringWindow::new(5, 9));
    // A window that wraps past midnight must survive too.
    roundtrip(WateringWindow::new(22, 4));

    roundtrip(ZoneConfig::new(ZoneId(1), "Basil pot", "basil", ValveId(1)));
    roundtrip(
        ZoneConfig::new(ZoneId(2), "Balcony bed", "tomato", ValveId(2))
            .outdoor()
            .with_mode(Mode::Ask),
    );

    roundtrip(MoistureReading {
        pct: 31.5,
        at: Ts(1_000),
    });

    roundtrip(ZoneState::default());
    let mut state = ZoneState {
        moisture: Some(MoistureReading {
            pct: 28.25,
            at: Ts(2_000),
        }),
        watering_now: true,
        last_watering_end: Some(Ts(1_800)),
        in_cycle: true,
        approved: true,
        day: 20_000,
        watered_today_s: 8 * MINUTE,
        last_fallback: Some(Ts(1_500)),
    };
    roundtrip(state.clone());
    state.moisture = None;
    state.last_fallback = None;
    roundtrip(state);
}

#[test]
fn almanac_profiles_roundtrip() {
    // PRD-016 and spec 07 §7.3: profiles are stored per site and edited by the
    // user, so a profile must deserialize as well as serialize.
    let almanac = Almanac::builtin();
    roundtrip(almanac.clone());

    for profile in almanac.iter() {
        roundtrip(profile.clone());
    }

    // A user-edited copy, which never existed as a compile-time constant.
    let json = r#"{
        "key": "my_basil",
        "name": "Basil (my mix)",
        "moisture_low": 32.0,
        "moisture_high": 46.0,
        "temp_min_c": 10.0,
        "temp_max_c": 32.0,
        "humidity_min": 40.0,
        "humidity_max": 70.0
    }"#;
    let edited: PlantProfile = serde_json::from_str(json).expect("deserialize a user profile");
    assert_eq!(edited.key, "my_basil");
    assert_eq!(edited.name, "Basil (my mix)");
    edited.validate().expect("a user profile stays valid");
    roundtrip(edited);
}

#[test]
fn decision_types_roundtrip() {
    roundtrip(WeatherOutlook::default());
    roundtrip(WeatherOutlook {
        rain_next_12h_mm: 6.5,
        max_temp_next_24h_c: Some(31.5),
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
        roundtrip(reason);
    }

    for alert in [
        ZoneAlert::NoReading,
        ZoneAlert::SensorStale { last_seen: Ts(900) },
        ZoneAlert::Waterlogged { pct: 62.5 },
        ZoneAlert::DailyLimitReached { pct: 24.5 },
    ] {
        roundtrip(alert);
    }

    roundtrip(Decision::Hold {
        reason: HoldReason::Soaking,
        alert: None,
    });
    roundtrip(Decision::Hold {
        reason: HoldReason::NoReading,
        alert: Some(ZoneAlert::NoReading),
    });
    roundtrip(Decision::Water {
        duration_s: 4 * MINUTE,
        pct: 27.5,
        emergency: false,
        fallback: true,
    });
    roundtrip(Decision::Suggest {
        duration_s: 4 * MINUTE,
        pct: 29.5,
    });
}

#[test]
fn messages_roundtrip() {
    for source in [
        CommandSource::Automation,
        CommandSource::User,
        CommandSource::Schedule,
    ] {
        roundtrip(source);
    }

    roundtrip(Command::OpenValve {
        valve: ValveId(1),
        duration_s: 4 * MINUTE,
        source: CommandSource::User,
    });
    roundtrip(Command::CloseValve { valve: ValveId(1) });
    roundtrip(Command::CloseAll);
    roundtrip(Command::ResetLockout);

    for reason in [
        CloseReason::Completed,
        CloseReason::Requested,
        CloseReason::MaxRunTime,
        CloseReason::DailyLimit,
        CloseReason::Lockout,
        CloseReason::NoFlow,
        CloseReason::TankLow,
        CloseReason::EngineSilent,
        CloseReason::Frost,
        CloseReason::Unreachable,
        CloseReason::Restart,
    ] {
        roundtrip(reason);
    }

    for reason in [
        RejectReason::Lockout,
        RejectReason::Busy,
        RejectReason::DailyLimit,
        RejectReason::Frost,
        RejectReason::TankLow,
        RejectReason::TankUnknown,
        RejectReason::UnknownValve,
        RejectReason::ZeroDuration,
        RejectReason::AlreadyOpen,
        RejectReason::ValveFault,
        RejectReason::ValveUnreachable,
        RejectReason::LeakSensingOffline,
    ] {
        roundtrip(reason);
    }

    for alarm in [
        Alarm::Leak {
            sensor: SensorId(1),
        },
        Alarm::UnexpectedFlow { lpm: 3.5 },
        Alarm::NoFlow { valve: ValveId(2) },
        Alarm::TankLow { pct: 12.5 },
        Alarm::EngineSilent,
        Alarm::Frost { temp_c: -1.5 },
        Alarm::StemUnreachable { valve: ValveId(3) },
        Alarm::GuardOffline {
            sensor: SensorId(50),
        },
        Alarm::StateLost,
    ] {
        roundtrip(alarm);
    }

    for action in [
        Action::SupplyOn,
        Action::SupplyOff,
        Action::OpenValve {
            valve: ValveId(1),
            until: Ts(3_600),
        },
        Action::CloseValve {
            valve: ValveId(1),
            reason: CloseReason::Completed,
            ran_s: 4 * MINUTE,
        },
        Action::Rejected {
            valve: Some(ValveId(1)),
            reason: RejectReason::Lockout,
        },
        Action::Rejected {
            valve: None,
            reason: RejectReason::UnknownValve,
        },
        Action::Alarm(Alarm::StateLost),
        Action::LockoutCleared,
    ] {
        roundtrip(action);
    }
}
