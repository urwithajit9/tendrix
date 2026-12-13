//! SEC-010: any bytes a device, a broker or Canopy can send, through every
//! Genome message that has a conversion to a Seed type. Nothing may panic,
//! and what converts must survive the trip back unchanged.
#![no_main]
// Some conversions cannot fail, and the macro serves those too.
#![allow(irrefutable_let_patterns)]

use libfuzzer_sys::fuzz_target;
use prost::Message;
use tendrix_genome::v1;
use tendrix_seed::{
    Action, Alarm, Command, Decision, PlantProfile, WateringWindow, ZoneAlert, ZoneConfig, ZoneId,
    ZoneState,
};

/// Wire bytes to the domain type and back, twice. The second trip has to
/// give the bytes of the first. Bytes and not values, because a NaN is not
/// equal to itself.
macro_rules! round_trip {
    ($bytes:expr, $wire:ty, $seed:ty) => {
        if let Ok(wire) = <$wire>::decode($bytes) {
            if let Ok(seed) = <$seed>::try_from(wire) {
                let once = <$wire>::from(seed);
                let bytes = once.encode_to_vec();
                let again = <$seed>::try_from(once).expect("its own output converts");
                assert_eq!(<$wire>::from(again).encode_to_vec(), bytes);
            }
        }
    };
}

fuzz_target!(|data: &[u8]| {
    let Some((&which, bytes)) = data.split_first() else {
        return;
    };
    match which % 12 {
        0 => round_trip!(bytes, v1::Command, Command),
        1 => round_trip!(bytes, v1::Alarm, Alarm),
        2 => round_trip!(bytes, v1::Action, Action),
        3 => round_trip!(bytes, v1::WateringWindow, WateringWindow),
        4 => round_trip!(bytes, v1::ZoneConfig, ZoneConfig),
        5 => round_trip!(bytes, v1::ZoneState, (ZoneId, ZoneState)),
        6 => round_trip!(bytes, v1::PlantProfile, PlantProfile),
        7 => round_trip!(bytes, v1::ZoneAlert, ZoneAlert),
        8 => round_trip!(bytes, v1::Decision, Decision),
        // No Seed type: decoding them is all the hub does here.
        9 => drop(v1::Telemetry::decode(bytes)),
        10 => drop(v1::CambiumCommand::decode(bytes)),
        _ => drop(v1::TelemetryBatch::decode(bytes)),
    }
});
