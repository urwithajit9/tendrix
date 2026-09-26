//! The virtual garden: weather, soil water balance, plumbing, and faults.
//!
//! The soil model is a simple daily water balance, good enough to test
//! control logic, not to predict a real garden:
//! * evapotranspiration follows temperature and a daylight curve, and slows
//!   as the soil dries (plants close their stomata),
//! * irrigation and rain raise volumetric water content by depth,
//! * water above field capacity drains away (counted as waste).

use std::f32::consts::PI;

use tendrix_seed::time::{Secs, Ts, DAY, HOUR};
use tendrix_seed::{PlantProfile, SensorId};

// ---- weather -------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct DayWeather {
    pub t_min: f32,
    pub t_max: f32,
    /// (hour, mm of rain during that hour)
    pub rain: Vec<(u8, f32)>,
}

impl DayWeather {
    pub fn dry(t_min: f32, t_max: f32) -> Self {
        Self {
            t_min,
            t_max,
            rain: Vec::new(),
        }
    }
    pub fn rain(mut self, from_hour: u8, hours: u8, mm_per_hour: f32) -> Self {
        for h in from_hour..from_hour.saturating_add(hours).min(24) {
            self.rain.push((h, mm_per_hour));
        }
        self
    }
}

#[derive(Debug, Clone)]
pub struct Weather {
    pub days: Vec<DayWeather>,
    /// Rain that the *forecast* predicts but that never falls:
    /// (day, hour, mm). Used to test wrong forecasts.
    pub phantom_rain: Vec<(u64, u8, f32)>,
}

impl Weather {
    fn day(&self, t: Ts) -> &DayWeather {
        let i = usize::try_from(t.0 / DAY).unwrap_or(usize::MAX);
        self.days
            .get(i)
            .or(self.days.last())
            .expect("weather has at least one day")
    }

    /// Outdoor air temperature: maximum at 15:00, minimum at 03:00.
    pub fn temp_c(&self, t: Ts) -> f32 {
        let d = self.day(t);
        let hour = (t.0 % DAY) as f32 / HOUR as f32;
        // Cosine with peak at 15:00.
        let phase = (hour - 15.0) / 24.0 * 2.0 * PI;
        let mid = (d.t_min + d.t_max) / 2.0;
        let amp = (d.t_max - d.t_min) / 2.0;
        mid + amp * phase.cos()
    }

    pub fn rain_mm_h(&self, t: Ts) -> f32 {
        let hour = ((t.0 % DAY) / HOUR) as u8;
        self.day(t)
            .rain
            .iter()
            .filter(|(h, _)| *h == hour)
            .map(|(_, mm)| mm)
            .sum()
    }

    pub fn mean_temp(&self, t: Ts) -> f32 {
        let d = self.day(t);
        (d.t_min + d.t_max) / 2.0
    }

    /// A perfect forecast, straight from the scenario.
    pub fn new(days: Vec<DayWeather>) -> Self {
        Self {
            days,
            phantom_rain: Vec::new(),
        }
    }

    fn phantom_mm_h(&self, t: Ts) -> f32 {
        let (day, hour) = (t.0 / DAY, ((t.0 % DAY) / HOUR) as u8);
        self.phantom_rain
            .iter()
            .filter(|(d, h, _)| *d == day && *h == hour)
            .map(|(_, _, mm)| mm)
            .sum()
    }

    /// The forecast: real rain plus any phantom rain, straight from the scenario.
    pub fn outlook(&self, now: Ts) -> tendrix_seed::WeatherOutlook {
        let rain: f32 = (0..12)
            .map(|h| self.rain_mm_h(now + h * HOUR) + self.phantom_mm_h(now + h * HOUR))
            .sum();
        let max_t = (0..24)
            .map(|h| self.temp_c(now + h * HOUR))
            .fold(f32::MIN, f32::max);
        tendrix_seed::WeatherOutlook {
            rain_next_12h_mm: rain,
            max_temp_next_24h_c: Some(max_t),
        }
    }
}

/// Fraction of a day's evapotranspiration happening in each hour
/// (daylight sine from 06:00 to 19:00, a little at night).
fn et_hour_share(hour: f32) -> f32 {
    const NIGHT: f32 = 0.004;
    let day_total = 1.0 - NIGHT * 11.0;
    if (6.0..19.0).contains(&hour) {
        // Integral of sin over 13 h is 26/π; normalise to day_total.
        (PI * (hour - 6.0) / 13.0).sin() * day_total * PI / 26.0
    } else {
        NIGHT
    }
}

// ---- beds ----------------------------------------------------------------------

/// One zone's containers or bed.
#[derive(Debug, Clone)]
pub struct Bed {
    pub name: &'static str,
    pub profile: PlantProfile,
    pub outdoor: bool,
    /// Total soil surface of the zone's pots (m²).
    pub area_m2: f32,
    /// Root zone depth (mm).
    pub depth_mm: f32,
    /// Volumetric water content at field capacity and wilting point (%).
    pub field_capacity: f32,
    pub wilting_point: f32,
    /// Crop coefficient (plant water use relative to reference).
    pub crop_k: f32,
    /// Combined emitter flow for the zone (L/min).
    pub drip_lpm: f32,
    pub initial_moisture: f32,
    pub leak_sensor: SensorId,
    /// Fixed-timer baseline: minutes of watering per day at `baseline_hour`.
    pub baseline_min: u64,
}

#[derive(Debug, Clone, Default)]
pub struct BedStats {
    pub irrigated_l: f32,
    pub drained_l: f32,
    pub dry_stress_s: Secs,
    pub waterlogged_s: Secs,
    pub moisture_sum: f64,
    pub samples: u64,
}

// ---- faults --------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fault {
    /// A fitting in `bed`'s line bursts: spills water whenever that line runs.
    Leak { bed: usize, at: Ts },
    /// `bed`'s soil sensor stops reporting between `from` and `to`.
    SensorDropout { bed: usize, from: Ts, to: Ts },
    /// `bed`'s valve sticks open the next time it is told to close.
    StuckValve { bed: usize, at: Ts },
    /// The hub crashes at `at` and is down for `down_s`.
    HubRestart { at: Ts, down_s: Secs },
    /// The hub crashes at the first moment after `after` when a valve is open.
    HubRestartWhileWatering { after: Ts, down_s: Secs },
    /// The hub crashes `delay_s` after the first safety lockout.
    HubRestartDuringLockout { delay_s: Secs, down_s: Secs },
    /// The Stem stops answering at the first moment after `after` when a valve
    /// is open, for `duration_s`.
    StemOfflineWhileWatering { after: Ts, duration_s: Secs },
}

/// How long a Stem keeps a valve open without a lease renewal (PRO-023).
pub const LEASE_S: Secs = 90;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SupplyKind {
    MainsWithMaster,
    MainsNoMaster,
    Pump { tank_capacity_l: f32 },
}

pub const LEAK_LPM: f32 = 1.5;
/// Spilled water needed to wet a leak sensor under a tray.
const LEAK_SENSOR_WET_L: f32 = 0.2;

// ---- world ---------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct World {
    pub beds: Vec<Bed>,
    pub moisture: Vec<f32>,
    pub stats: Vec<BedStats>,
    pub weather: Weather,
    pub supply: SupplyKind,
    pub faults: Vec<Fault>,

    valve_cmd: Vec<bool>,
    valve_phys: Vec<bool>,
    supply_cmd: bool,
    pub tank_l: f32,

    leaking: Vec<bool>,
    spilled_since_dry: Vec<f32>,
    stuck: Vec<bool>,
    repaired_until: Ts,

    pub leaked_l: f32,
    pub pump_dry_run_s: Secs,
    last_flow_lpm: f32,

    /// Set while the Stem can't be reached (hub down or Stem offline): its
    /// outputs hold until the lease runs out, then switch off.
    link_lost_at: Option<Ts>,
    /// When each valve physically opened, and the longest continuous run seen.
    phys_open_since: Vec<Option<Ts>>,
    pub longest_open_s: Secs,
    /// Longest time any output stayed on after the link was lost.
    pub longest_open_after_link_loss_s: Secs,
}

impl World {
    pub fn new(beds: Vec<Bed>, weather: Weather, supply: SupplyKind, faults: Vec<Fault>) -> Self {
        let n = beds.len();
        let moisture = beds.iter().map(|b| b.initial_moisture).collect();
        let tank_l = match supply {
            SupplyKind::Pump { tank_capacity_l } => tank_capacity_l,
            _ => 0.0,
        };
        Self {
            beds,
            moisture,
            stats: vec![BedStats::default(); n],
            weather,
            supply,
            faults,
            valve_cmd: vec![false; n],
            valve_phys: vec![false; n],
            supply_cmd: false,
            tank_l,
            leaking: vec![false; n],
            spilled_since_dry: vec![0.0; n],
            stuck: vec![false; n],
            repaired_until: Ts(0),
            leaked_l: 0.0,
            pump_dry_run_s: 0,
            last_flow_lpm: 0.0,
            link_lost_at: None,
            phys_open_since: vec![None; n],
            longest_open_s: 0,
            longest_open_after_link_loss_s: 0,
        }
    }

    pub fn set_valve(&mut self, bed: usize, open: bool) {
        if self.link_lost_at.is_some() {
            return; // the command never reaches the Stem
        }
        self.valve_cmd[bed] = open;
        if open || !self.stuck[bed] {
            self.valve_phys[bed] = open;
        }
    }

    pub fn set_supply(&mut self, on: bool) {
        if self.link_lost_at.is_some() {
            return;
        }
        self.supply_cmd = on;
    }

    pub fn any_valve_open(&self) -> bool {
        self.valve_phys.iter().any(|o| *o)
    }

    /// The Stem stops hearing from Heartwood (hub crash or Stem offline).
    pub fn lose_link(&mut self, now: Ts) {
        self.link_lost_at.get_or_insert(now);
    }

    /// The Stem hears from Heartwood again. Its outputs are whatever the lease
    /// logic left them at (off, after a lease expiry).
    pub fn restore_link(&mut self) {
        self.link_lost_at = None;
    }

    pub fn link_lost(&self) -> bool {
        self.link_lost_at.is_some()
    }

    pub fn tank_pct(&self) -> f32 {
        match self.supply {
            SupplyKind::Pump { tank_capacity_l } => self.tank_l / tank_capacity_l * 100.0,
            _ => 100.0,
        }
    }

    pub fn refill_tank(&mut self) {
        if let SupplyKind::Pump { tank_capacity_l } = self.supply {
            self.tank_l = tank_capacity_l;
        }
    }

    /// The user fixes every leak and stuck valve. Faults that started before
    /// `now` do not come back.
    pub fn repair(&mut self, now: Ts) {
        self.repaired_until = now;
        for i in 0..self.beds.len() {
            self.leaking[i] = false;
            self.spilled_since_dry[i] = 0.0;
            self.stuck[i] = false;
            self.valve_phys[i] = self.valve_cmd[i];
        }
    }

    pub fn leak_sensor_wet(&self, bed: usize) -> bool {
        self.spilled_since_dry[bed] >= LEAK_SENSOR_WET_L
    }

    pub fn has_visible_fault(&self) -> bool {
        self.leaking
            .iter()
            .zip(&self.spilled_since_dry)
            .any(|(l, s)| *l && *s > 0.0)
            || self
                .stuck
                .iter()
                .zip(&self.valve_phys)
                .any(|(s, p)| *s && *p)
    }

    pub fn sensor_online(&self, bed: usize, now: Ts) -> bool {
        !self.faults.iter().any(|f| {
            matches!(*f, Fault::SensorDropout { bed: b, from, to } if b == bed && now >= from && now < to)
        })
    }

    pub fn flow_lpm(&self) -> f32 {
        self.last_flow_lpm
    }

    pub fn indoor_temp_c(&self, t: Ts) -> f32 {
        (23.0 + 0.25 * (self.weather.temp_c(t) - 25.0)).clamp(19.0, 28.0)
    }

    fn water_on(&self) -> bool {
        match self.supply {
            SupplyKind::MainsWithMaster => self.supply_cmd,
            SupplyKind::MainsNoMaster => true,
            SupplyKind::Pump { .. } => self.supply_cmd && self.tank_l > 0.0,
        }
    }

    /// Advances the world by `dt` seconds.
    pub fn step(&mut self, now: Ts, dt: Secs) {
        // Stem leases: with no renewal, outputs switch off after LEASE_S
        // (a stuck valve stays open; that is what the master valve is for).
        if let Some(lost) = self.link_lost_at {
            let on = self.any_valve_open() || self.supply_cmd;
            if on {
                self.longest_open_after_link_loss_s =
                    self.longest_open_after_link_loss_s.max(now.since(lost));
            }
            if now.since(lost) >= LEASE_S {
                for i in 0..self.beds.len() {
                    self.valve_cmd[i] = false;
                    if !self.stuck[i] {
                        self.valve_phys[i] = false;
                    }
                }
                self.supply_cmd = false;
            }
        }
        for i in 0..self.beds.len() {
            match (self.valve_phys[i], self.phys_open_since[i]) {
                (true, None) => self.phys_open_since[i] = Some(now),
                (true, Some(t)) => self.longest_open_s = self.longest_open_s.max(now.since(t)),
                (false, _) => self.phys_open_since[i] = None,
            }
        }
        // Faults becoming active.
        for f in self.faults.clone() {
            match f {
                Fault::Leak { bed, at } if now >= at && at > self.repaired_until => {
                    self.leaking[bed] = true;
                }
                Fault::StuckValve { bed, at } if now >= at && at > self.repaired_until => {
                    self.stuck[bed] = true;
                }
                _ => {}
            }
        }

        let dt_min = dt as f32 / 60.0;
        let hour = (now.0 % DAY) as f32 / HOUR as f32;
        let water_on = self.water_on();
        if let (SupplyKind::Pump { .. }, true, true) =
            (self.supply, self.supply_cmd, self.tank_l <= 0.0)
        {
            self.pump_dry_run_s += dt;
        }

        // Demand from open lines (+ leaks), limited by the tank for pumps.
        let mut demand_lpm = 0.0;
        for i in 0..self.beds.len() {
            if self.valve_phys[i] {
                demand_lpm += self.beds[i].drip_lpm;
                if self.leaking[i] {
                    demand_lpm += LEAK_LPM;
                }
            }
        }
        let mut scale = if water_on { 1.0 } else { 0.0 };
        if let SupplyKind::Pump { .. } = self.supply {
            let want = demand_lpm * dt_min * scale;
            if want > self.tank_l && want > 0.0 {
                scale *= self.tank_l / want;
            }
            self.tank_l = (self.tank_l - demand_lpm * dt_min * scale).max(0.0);
        }
        self.last_flow_lpm = demand_lpm * scale;

        for i in 0..self.beds.len() {
            let b = &self.beds[i];
            let mut theta = self.moisture[i];

            // Irrigation.
            if self.valve_phys[i] && scale > 0.0 {
                let litres = b.drip_lpm * dt_min * scale;
                self.stats[i].irrigated_l += litres;
                theta += litres / b.area_m2 / b.depth_mm * 100.0 * 0.95;
                if self.leaking[i] {
                    let spilled = LEAK_LPM * dt_min * scale;
                    self.leaked_l += spilled;
                    self.spilled_since_dry[i] += spilled;
                }
            }

            // Rain (outdoor containers catch part of it).
            if b.outdoor {
                let rain_mm = self.weather.rain_mm_h(now) * dt as f32 / HOUR as f32;
                theta += rain_mm * 0.7 / b.depth_mm * 100.0;
            }

            // Evapotranspiration.
            let (et0_day, share) = if b.outdoor {
                let t = self.weather.mean_temp(now);
                ((0.26 * t - 1.2).max(0.8), et_hour_share(hour))
            } else {
                let t = self.indoor_temp_c(now);
                (
                    (1.6 + 0.06 * (t - 22.0)).max(0.8),
                    et_hour_share(hour) * 0.6 + 0.4 / 24.0,
                )
            };
            let available =
                ((theta - b.wilting_point) / (b.field_capacity - b.wilting_point)).clamp(0.0, 1.0);
            let stress = (available / 0.5).min(1.0);
            let et_mm = et0_day * share * b.crop_k * stress * dt as f32 / HOUR as f32;
            theta -= et_mm / b.depth_mm * 100.0;

            // Drainage above field capacity.
            if theta > b.field_capacity {
                let excess = theta - b.field_capacity;
                let drained = excess * (1.0 - (-(dt as f32) / 1800.0).exp());
                theta -= drained;
                self.stats[i].drained_l += drained / 100.0 * b.depth_mm * b.area_m2;
            }
            theta = theta.clamp(b.wilting_point * 0.5, 60.0);
            self.moisture[i] = theta;

            // Plant condition.
            let s = &mut self.stats[i];
            if theta < b.profile.moisture_low - 5.0 {
                s.dry_stress_s += dt;
            }
            if theta > b.profile.moisture_high + 10.0 {
                s.waterlogged_s += dt;
            }
            s.moisture_sum += f64::from(theta);
            s.samples += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn et_shares_sum_to_one_day() {
        let total: f32 = (0..24 * 60)
            .map(|m| et_hour_share(m as f32 / 60.0) / 60.0)
            .sum();
        assert!((total - 1.0).abs() < 0.01, "total {total}");
    }

    #[test]
    fn temperature_peaks_mid_afternoon() {
        let w = Weather::new(vec![DayWeather::dry(20.0, 30.0)]);
        assert!((w.temp_c(Ts(15 * HOUR)) - 30.0).abs() < 0.01);
        assert!((w.temp_c(Ts(3 * HOUR)) - 20.0).abs() < 0.01);
    }
}
