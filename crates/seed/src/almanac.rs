//! # Almanac — the plant profile library
//!
//! Each profile gives a starting target range for soil moisture and climate.
//!
//! **Soil moisture values are volumetric water content (VWC, %)** as reported by
//! a calibrated capacitive probe in a typical peat/bark potting mix. Real values
//! depend on the probe and the growing medium, so these are defaults that users
//! (or automatic calibration, later) adjust per zone.

use alloc::borrow::Cow;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// Target conditions for one kind of plant.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PlantProfile {
    /// Stable machine key, e.g. `"basil"`.
    ///
    /// A [`Cow`] so the built-in table stays borrowed (no allocation on the
    /// firmware) while a user-edited profile read back from the database or the
    /// REST API can own its strings (PRD-016, spec 07 §7.3).
    pub key: Cow<'static, str>,
    /// Display name, e.g. `"Basil"`.
    pub name: Cow<'static, str>,
    /// Start watering when soil moisture falls below this (VWC %).
    pub moisture_low: f32,
    /// Upper end of the healthy range (VWC %). Above `moisture_high + 15`
    /// the zone is flagged as waterlogged.
    pub moisture_high: f32,
    /// Minimum tolerated air temperature (°C).
    pub temp_min_c: f32,
    /// Maximum comfortable air temperature (°C).
    pub temp_max_c: f32,
    /// Comfortable relative humidity range (%).
    pub humidity_min: f32,
    pub humidity_max: f32,
}

impl PlantProfile {
    /// Mid-point of the moisture range: what a watering cycle aims for.
    #[must_use]
    pub fn moisture_target(&self) -> f32 {
        (self.moisture_low + self.moisture_high) / 2.0
    }

    /// Checks that the profile is internally consistent.
    ///
    /// # Errors
    /// Returns a human-readable description of the first problem found.
    pub fn validate(&self) -> Result<(), String> {
        if !(0.0..=100.0).contains(&self.moisture_low)
            || !(0.0..=100.0).contains(&self.moisture_high)
        {
            return Err(format!(
                "{}: moisture range must be within 0–100 %",
                self.key
            ));
        }
        if self.moisture_low >= self.moisture_high {
            return Err(format!(
                "{}: moisture_low must be below moisture_high",
                self.key
            ));
        }
        if self.temp_min_c >= self.temp_max_c {
            return Err(format!("{}: temp_min_c must be below temp_max_c", self.key));
        }
        if self.humidity_min >= self.humidity_max {
            return Err(format!(
                "{}: humidity_min must be below humidity_max",
                self.key
            ));
        }
        Ok(())
    }
}

/// The collection of plant profiles available to a site.
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Almanac {
    profiles: Vec<PlantProfile>,
}

impl Almanac {
    /// The built-in starter library.
    #[must_use]
    pub fn builtin() -> Self {
        Self {
            profiles: BUILTIN.to_vec(),
        }
    }

    #[must_use]
    pub fn get(&self, key: &str) -> Option<&PlantProfile> {
        self.profiles.iter().find(|p| p.key == key)
    }

    /// Adds or replaces a profile (user-customized profiles override built-ins).
    ///
    /// # Errors
    /// Rejects profiles that fail [`PlantProfile::validate`].
    pub fn upsert(&mut self, profile: PlantProfile) -> Result<(), String> {
        profile.validate()?;
        if let Some(existing) = self.profiles.iter_mut().find(|p| p.key == profile.key) {
            *existing = profile;
        } else {
            self.profiles.push(profile);
        }
        Ok(())
    }

    pub fn iter(&self) -> impl Iterator<Item = &PlantProfile> {
        self.profiles.iter()
    }
}

macro_rules! profile {
    ($key:literal, $name:literal, moisture $lo:literal..$hi:literal,
     temp $tmin:literal..$tmax:literal, rh $hmin:literal..$hmax:literal) => {
        PlantProfile {
            key: Cow::Borrowed($key),
            name: Cow::Borrowed($name),
            moisture_low: $lo,
            moisture_high: $hi,
            temp_min_c: $tmin,
            temp_max_c: $tmax,
            humidity_min: $hmin,
            humidity_max: $hmax,
        }
    };
}

/// Starting defaults. Horticulture lead to review before release.
const BUILTIN: &[PlantProfile] = &[
    // Herbs & vegetables
    profile!("basil", "Basil", moisture 30.0..45.0, temp 10.0..32.0, rh 40.0..70.0),
    profile!("tomato", "Tomato", moisture 30.0..50.0, temp 10.0..32.0, rh 50.0..75.0),
    profile!("lettuce", "Lettuce", moisture 35.0..50.0, temp 4.0..24.0, rh 50.0..80.0),
    profile!("lavender", "Lavender", moisture 15.0..30.0, temp -10.0..35.0, rh 30.0..60.0),
    profile!("rosemary", "Rosemary", moisture 15.0..30.0, temp -5.0..35.0, rh 30.0..60.0),
    // Fruit
    profile!("citrus", "Citrus (potted)", moisture 25.0..40.0, temp 5.0..35.0, rh 40.0..70.0),
    profile!("strawberry", "Strawberry", moisture 30.0..45.0, temp 0.0..30.0, rh 50.0..75.0),
    // Houseplants
    profile!("monstera", "Monstera", moisture 25.0..40.0, temp 13.0..30.0, rh 50.0..80.0),
    profile!("boston_fern", "Boston fern", moisture 40.0..55.0, temp 13.0..29.0, rh 60.0..90.0),
    profile!("pothos", "Pothos", moisture 20.0..35.0, temp 12.0..32.0, rh 40.0..70.0),
    profile!("succulent", "Succulents & cacti", moisture 8.0..20.0, temp 5.0..38.0, rh 20.0..50.0),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_profiles_are_valid_and_unique() {
        let a = Almanac::builtin();
        let mut keys: Vec<&str> = a.iter().map(|p| p.key.as_ref()).collect();
        for p in a.iter() {
            p.validate().unwrap();
        }
        keys.sort_unstable();
        let n = keys.len();
        keys.dedup();
        assert_eq!(n, keys.len(), "duplicate profile keys");
    }

    #[test]
    fn upsert_rejects_invalid_and_overrides_existing() {
        let mut a = Almanac::builtin();
        let mut basil = a.get("basil").unwrap().clone();
        basil.moisture_low = 50.0; // above high → invalid
        assert!(a.upsert(basil.clone()).is_err());

        basil.moisture_low = 32.0;
        a.upsert(basil).unwrap();
        assert!((a.get("basil").unwrap().moisture_low - 32.0).abs() < f32::EPSILON);
    }
}
