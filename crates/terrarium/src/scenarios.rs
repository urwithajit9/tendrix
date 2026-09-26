//! Built-in scenarios. Each pairs a garden with weather and (optionally) faults.

use tendrix_seed::time::{Secs, Ts, DAY, HOUR, MINUTE};
use tendrix_seed::{Almanac, SensorId, ValveId, ZoneConfig, ZoneId};

use crate::model::{Bed, DayWeather, Fault, SupplyKind, Weather};

#[derive(Debug, Clone)]
pub struct Scenario {
    pub key: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub days: u64,
    pub beds: Vec<Bed>,
    pub zones: Vec<ZoneConfig>,
    pub weather: Weather,
    pub supply: SupplyKind,
    pub frost_guard_c: Option<f32>,
    pub faults: Vec<Fault>,
    /// Local hour at which the fixed-timer baseline waters.
    pub baseline_hour: u64,
}

pub fn all() -> Vec<Scenario> {
    vec![
        balcony_summer(),
        indoor_20_plants(),
        faults(),
        sensor_outage_heatwave(true),
        hub_restart(),
        stem_unreachable(),
        forecast_wrong(),
    ]
}

pub fn by_key(key: &str) -> Option<Scenario> {
    all().into_iter().find(|s| s.key == key)
}

#[allow(clippy::too_many_arguments)]
fn bed(
    name: &'static str,
    profile: &str,
    outdoor: bool,
    pots: f32,
    pot_area_m2: f32,
    depth_mm: f32,
    emitter_lph_per_pot: f32,
    initial: f32,
    baseline_min: u64,
    idx: u16,
) -> Bed {
    let profile = Almanac::builtin()
        .get(profile)
        .expect("scenario uses a built-in profile")
        .clone();
    let fc = if profile.moisture_high > 48.0 {
        56.0
    } else {
        48.0
    };
    Bed {
        name,
        profile,
        outdoor,
        area_m2: pots * pot_area_m2,
        depth_mm,
        field_capacity: fc,
        wilting_point: 8.0,
        crop_k: if outdoor { 1.1 } else { 1.0 },
        drip_lpm: pots * emitter_lph_per_pot / 60.0,
        initial_moisture: initial,
        leak_sensor: SensorId(100 + idx),
        baseline_min,
    }
}

fn zones_for(beds: &[Bed], pulse: Secs) -> Vec<ZoneConfig> {
    beds.iter()
        .enumerate()
        .map(|(i, b)| {
            let n = u16::try_from(i + 1).unwrap_or(u16::MAX);
            let mut z = ZoneConfig::new(ZoneId(n), b.name, b.profile.key.as_ref(), ValveId(n));
            if b.outdoor {
                z = z.outdoor();
            }
            z.pulse_s = pulse;
            z
        })
        .collect()
}

/// Two weeks of hot, humid summer on a south-facing balcony.
fn summer_weather() -> Weather {
    Weather::new(vec![
        DayWeather::dry(22.0, 30.0),
        DayWeather::dry(22.0, 30.0),
        DayWeather::dry(23.0, 31.0),
        DayWeather::dry(22.0, 28.0).rain(14, 3, 5.0),
        DayWeather::dry(23.0, 31.0),
        DayWeather::dry(26.0, 35.0),
        DayWeather::dry(27.0, 36.0),
        DayWeather::dry(26.0, 35.0),
        DayWeather::dry(24.0, 31.0),
        DayWeather::dry(23.0, 30.0),
        DayWeather::dry(21.0, 26.0).rain(2, 4, 6.0),
        DayWeather::dry(22.0, 28.0),
        DayWeather::dry(22.0, 29.0).rain(18, 1, 3.0),
        DayWeather::dry(23.0, 31.0),
    ])
}

fn balcony_summer() -> Scenario {
    let beds = vec![
        bed(
            "Basil (4 pots)",
            "basil",
            true,
            4.0,
            0.05,
            200.0,
            4.0,
            38.0,
            10,
            1,
        ),
        bed(
            "Tomato (2 large pots)",
            "tomato",
            true,
            2.0,
            0.12,
            300.0,
            8.0,
            40.0,
            15,
            2,
        ),
        bed(
            "Lavender (2 pots)",
            "lavender",
            true,
            2.0,
            0.06,
            200.0,
            2.0,
            22.0,
            5,
            3,
        ),
        bed(
            "Strawberry (4 pots)",
            "strawberry",
            true,
            4.0,
            0.05,
            180.0,
            4.0,
            38.0,
            10,
            4,
        ),
    ];
    Scenario {
        key: "balcony-summer",
        title: "Balcony garden, summer (Tendrix Garden)",
        description: "12 outdoor pots in 4 zones, mains water with master valve, 14 days with a \
                      3-day heatwave (to 36 °C) and three rain events.",
        days: 14,
        zones: zones_for(&beds, 5 * MINUTE),
        beds,
        weather: summer_weather(),
        supply: SupplyKind::MainsWithMaster,
        frost_guard_c: None,
        faults: vec![],
        baseline_hour: 6,
    }
}

fn indoor_20_plants() -> Scenario {
    let beds = vec![
        bed(
            "Monstera (4 pots)",
            "monstera",
            false,
            4.0,
            0.05,
            250.0,
            2.0,
            32.0,
            4,
            1,
        ),
        bed(
            "Pothos (4 pots)",
            "pothos",
            false,
            4.0,
            0.03,
            150.0,
            2.0,
            28.0,
            3,
            2,
        ),
        bed(
            "Boston fern (4 pots)",
            "boston_fern",
            false,
            4.0,
            0.04,
            180.0,
            2.0,
            47.0,
            5,
            3,
        ),
        bed(
            "Succulents (4 pots)",
            "succulent",
            false,
            4.0,
            0.02,
            100.0,
            1.0,
            14.0,
            2,
            4,
        ),
        bed(
            "Citrus (4 pots)",
            "citrus",
            false,
            4.0,
            0.07,
            300.0,
            2.0,
            32.0,
            5,
            5,
        ),
    ];
    let mut zones = zones_for(&beds, 4 * MINUTE);
    // Indoors, water in the daytime so trays can be checked; no rain skip.
    for z in &mut zones {
        z.windows = vec![tendrix_seed::WateringWindow::new(8, 20)];
    }
    Scenario {
        key: "indoor-20-plants",
        title: "20 houseplants on one floor (Tendrix Garden)",
        description: "20 indoor pots in 5 zones fed by a pump from a 15 L tank, 14 days. \
                      The user refills the tank when told to.",
        days: 14,
        zones,
        beds,
        weather: summer_weather(),
        supply: SupplyKind::Pump {
            tank_capacity_l: 15.0,
        },
        frost_guard_c: None,
        faults: vec![],
        baseline_hour: 7,
    }
}

fn faults() -> Scenario {
    let beds = vec![
        bed(
            "Basil (4 pots)",
            "basil",
            true,
            4.0,
            0.05,
            200.0,
            4.0,
            36.0,
            10,
            1,
        ),
        bed(
            "Tomato (2 large pots)",
            "tomato",
            true,
            2.0,
            0.12,
            300.0,
            8.0,
            38.0,
            15,
            2,
        ),
        bed(
            "Strawberry (4 pots)",
            "strawberry",
            true,
            4.0,
            0.05,
            180.0,
            4.0,
            36.0,
            10,
            3,
        ),
    ];
    let at = |day: u64, hour: u64| Ts(day * DAY + hour * HOUR);
    Scenario {
        key: "faults",
        title: "Fault injection (balcony)",
        description: "A fitting on the tomato line bursts on day 2, the basil sensor drops out \
                      for 36 hours on day 4, and the strawberry valve sticks open on day 7.",
        days: 10,
        zones: zones_for(&beds, 5 * MINUTE),
        beds,
        weather: Weather::new(summer_weather().days.into_iter().take(10).collect()),
        supply: SupplyKind::MainsWithMaster,
        frost_guard_c: None,
        faults: vec![
            Fault::Leak {
                bed: 1,
                at: at(2, 5),
            },
            Fault::SensorDropout {
                bed: 0,
                from: at(4, 0),
                to: at(5, 12),
            },
            Fault::StuckValve {
                bed: 2,
                at: at(7, 0),
            },
        ],
        baseline_hour: 6,
    }
}

/// The basil sensor goes offline for 96 hours across the heatwave (a long
/// weekend away), from day 4 06:00.
/// With `fallback` off, the zone waits for its sensor (the pre-DEC-011 behaviour).
pub fn sensor_outage_heatwave(fallback: bool) -> Scenario {
    let beds = vec![
        bed(
            "Basil (4 pots)",
            "basil",
            true,
            4.0,
            0.05,
            200.0,
            4.0,
            38.0,
            10,
            1,
        ),
        bed(
            "Tomato (2 large pots)",
            "tomato",
            true,
            2.0,
            0.12,
            300.0,
            8.0,
            40.0,
            15,
            2,
        ),
    ];
    let mut zones = zones_for(&beds, 5 * MINUTE);
    for z in &mut zones {
        z.fallback = fallback;
    }
    let at = |day: u64, hour: u64| Ts(day * DAY + hour * HOUR);
    Scenario {
        key: if fallback {
            "sensor-outage-heatwave"
        } else {
            "sensor-outage-no-fallback"
        },
        title: "Sensor outage during a heatwave (balcony)",
        description: "The basil soil sensor stops reporting for 96 hours from day 4 06:00, \
                      across the 3-day heatwave. Tendrix falls back to a capped safe schedule \
                      (DEC-011); without it, basil spends about 17 hours too dry.",
        days: 10,
        zones,
        beds,
        weather: Weather::new(summer_weather().days.into_iter().take(10).collect()),
        supply: SupplyKind::MainsWithMaster,
        frost_guard_c: None,
        faults: vec![Fault::SensorDropout {
            bed: 0,
            from: at(4, 6),
            to: at(8, 6),
        }],
        baseline_hour: 6,
    }
}

fn balcony_three(days: u64) -> (Vec<Bed>, Vec<ZoneConfig>, Weather) {
    let beds = vec![
        bed(
            "Basil (4 pots)",
            "basil",
            true,
            4.0,
            0.05,
            200.0,
            4.0,
            36.0,
            10,
            1,
        ),
        bed(
            "Tomato (2 large pots)",
            "tomato",
            true,
            2.0,
            0.12,
            300.0,
            8.0,
            38.0,
            15,
            2,
        ),
        bed(
            "Strawberry (4 pots)",
            "strawberry",
            true,
            4.0,
            0.05,
            180.0,
            4.0,
            36.0,
            10,
            3,
        ),
    ];
    let zones = zones_for(&beds, 5 * MINUTE);
    let days_take = usize::try_from(days).unwrap_or(usize::MAX);
    let weather = Weather::new(summer_weather().days.into_iter().take(days_take).collect());
    (beds, zones, weather)
}

/// The hub crashes twice: once in the middle of a watering run, and once while
/// a leak lockout is active. Safety state must survive both.
fn hub_restart() -> Scenario {
    let (beds, zones, weather) = balcony_three(7);
    let at = |day: u64, hour: u64| Ts(day * DAY + hour * HOUR);
    Scenario {
        key: "hub-restart",
        title: "Hub restarts (balcony)",
        description: "The hub crashes for 10 minutes in the middle of a watering run on day 1, \
                      and again for 20 minutes an hour into a leak lockout (burst fitting on the \
                      tomato line from day 2).",
        days: 7,
        zones,
        beds,
        weather,
        supply: SupplyKind::MainsWithMaster,
        frost_guard_c: None,
        faults: vec![
            Fault::HubRestartWhileWatering {
                after: at(1, 0),
                down_s: 10 * MINUTE,
            },
            Fault::Leak {
                bed: 1,
                at: at(2, 0),
            },
            Fault::HubRestartDuringLockout {
                delay_s: HOUR,
                down_s: 20 * MINUTE,
            },
        ],
        baseline_hour: 6,
    }
}

/// The Stem drops off Wi-Fi for 2 hours in the middle of a watering run.
fn stem_unreachable() -> Scenario {
    let (beds, zones, weather) = balcony_three(5);
    Scenario {
        key: "stem-unreachable",
        title: "Stem unreachable (balcony)",
        description: "The valve controller drops off the network for 2 hours in the middle of a \
                      watering run on day 1. Its lease closes the valve on its own.",
        days: 5,
        zones,
        beds,
        weather,
        supply: SupplyKind::MainsWithMaster,
        frost_guard_c: None,
        faults: vec![Fault::StemOfflineWhileWatering {
            after: Ts(DAY),
            duration_s: 2 * HOUR,
        }],
        baseline_hour: 6,
    }
}

/// Every forecast from day 3 to day 8 promises rain that never falls, right
/// through the heatwave.
fn forecast_wrong() -> Scenario {
    let (beds, zones, mut weather) = balcony_three(10);
    for day in 3..=8 {
        // Rain "expected" at 14:00 and 02:00: every watering window sees
        // at least 4 mm in its next 12 hours.
        weather.phantom_rain.push((day, 14, 8.0));
        weather.phantom_rain.push((day + 1, 2, 8.0));
    }
    Scenario {
        key: "forecast-wrong",
        title: "Wrong rain forecasts during a heatwave (balcony)",
        description: "From day 3 to day 8 every forecast promises 8 mm of rain within 12 hours, \
                      but none falls, across the 3-day heatwave.",
        days: 10,
        zones,
        beds,
        weather,
        supply: SupplyKind::MainsWithMaster,
        frost_guard_c: None,
        faults: vec![],
        baseline_hour: 6,
    }
}
