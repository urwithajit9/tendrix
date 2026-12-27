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
        // NaN compares false with everything, so it would pass the checks below.
        if ![
            self.temp_min_c,
            self.temp_max_c,
            self.humidity_min,
            self.humidity_max,
        ]
        .iter()
        .all(|v| v.is_finite())
        {
            return Err(format!("{}: every limit must be a number", self.key));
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

/// Starting defaults, with their sources in `ALMANAC.md`. Horticulture lead to
/// review before release.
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
    // Herbs & vegetables
    profile!("mint", "Mint", moisture 35.0..50.0, temp -20.0..30.0, rh 40.0..70.0),
    profile!("parsley", "Parsley", moisture 30.0..45.0, temp -5.0..28.0, rh 40.0..70.0),
    profile!("coriander", "Coriander (cilantro)", moisture 30.0..45.0, temp 0.0..27.0, rh 40.0..70.0),
    profile!("chives", "Chives", moisture 25.0..40.0, temp -20.0..30.0, rh 40.0..70.0),
    profile!("thyme", "Thyme", moisture 15.0..30.0, temp -15.0..35.0, rh 30.0..60.0),
    profile!("oregano", "Oregano", moisture 15.0..30.0, temp -20.0..35.0, rh 30.0..60.0),
    profile!("sage", "Sage", moisture 15.0..30.0, temp -20.0..35.0, rh 30.0..60.0),
    profile!("chilli", "Chilli & sweet pepper", moisture 30.0..45.0, temp 10.0..35.0, rh 40.0..70.0),
    profile!("cucumber", "Cucumber", moisture 35.0..50.0, temp 12.0..32.0, rh 50.0..80.0),
    profile!("spinach", "Spinach", moisture 35.0..50.0, temp -6.0..24.0, rh 40.0..70.0),
    // Fruit, shrubs & flowers
    profile!("blueberry", "Blueberry", moisture 30.0..45.0, temp -25.0..30.0, rh 40.0..70.0),
    profile!("hydrangea", "Hydrangea", moisture 35.0..50.0, temp -10.0..30.0, rh 40.0..75.0),
    profile!("hibiscus", "Hibiscus (Chinese)", moisture 30.0..45.0, temp 5.0..35.0, rh 50.0..80.0),
    // Houseplants that dry out between waterings
    profile!("zz_plant", "ZZ plant", moisture 8.0..20.0, temp 15.0..32.0, rh 30.0..60.0),
    profile!("snake_plant", "Snake plant", moisture 10.0..25.0, temp 10.0..32.0, rh 20.0..60.0),
    profile!("aloe", "Aloe vera", moisture 8.0..20.0, temp 10.0..35.0, rh 20.0..50.0),
    profile!("jade_plant", "Jade plant", moisture 10.0..25.0, temp 10.0..30.0, rh 20.0..50.0),
    profile!("ponytail_palm", "Ponytail palm", moisture 10.0..25.0, temp 10.0..35.0, rh 20.0..50.0),
    profile!("rubber_plant", "Rubber plant", moisture 20.0..35.0, temp 13.0..30.0, rh 40.0..70.0),
    // Houseplants that stay moist
    profile!("peace_lily", "Peace lily", moisture 30.0..45.0, temp 15.0..29.0, rh 50.0..80.0),
    profile!("spider_plant", "Spider plant", moisture 25.0..40.0, temp 7.0..30.0, rh 40.0..70.0),
    profile!("philodendron", "Heartleaf philodendron", moisture 25.0..40.0, temp 15.0..30.0, rh 40.0..70.0),
    profile!("fiddle_leaf_fig", "Fiddle-leaf fig", moisture 25.0..40.0, temp 13.0..30.0, rh 40.0..70.0),
    profile!("calathea", "Calathea", moisture 35.0..50.0, temp 18.0..24.0, rh 60.0..90.0),
    profile!("corn_plant", "Corn plant (Dracaena)", moisture 25.0..40.0, temp 10.0..27.0, rh 40.0..70.0),
    profile!("african_violet", "African violet", moisture 25.0..40.0, temp 16.0..27.0, rh 50.0..80.0),
    profile!("english_ivy", "English ivy", moisture 25.0..40.0, temp -20.0..27.0, rh 40.0..70.0),
    profile!("anthurium", "Anthurium", moisture 25.0..40.0, temp 18.0..27.0, rh 60.0..80.0),
    profile!("areca_palm", "Areca palm", moisture 30.0..45.0, temp 13.0..30.0, rh 50.0..80.0),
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

    /// PRD-016: at least 30 at launch, and each one says where it comes from.
    #[test]
    fn there_are_thirty_profiles_and_each_has_a_source() {
        let sources = include_str!("../ALMANAC.md");
        let a = Almanac::builtin();
        assert!(a.iter().count() >= 30, "{} profiles", a.iter().count());
        for p in a.iter() {
            let row = format!("| `{}` | {} |", p.key, p.name);
            let line = sources.lines().find(|l| l.starts_with(&row));
            assert!(
                line.is_some_and(|l| l.contains("https://")),
                "{} has no source in ALMANAC.md",
                p.key
            );
        }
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

    #[test]
    fn a_limit_that_is_not_a_number_is_refused() {
        let mut p = Almanac::builtin().get("basil").unwrap().clone();
        p.humidity_max = f32::NAN;
        assert!(p.validate().is_err());
    }
}
