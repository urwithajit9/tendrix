//! Strongly typed identifiers, so a zone can never be passed where a valve is expected.

use core::fmt;

macro_rules! id_type {
    ($(#[$doc:meta])* $name:ident, $prefix:literal) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
        #[cfg_attr(feature = "serde", serde(transparent))]
        pub struct $name(pub u16);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!($prefix, "{}"), self.0)
            }
        }
    };
}

id_type!(
    /// A planting zone: plants that share a sensor set, a valve, and a profile.
    ZoneId,
    "zone-"
);
id_type!(
    /// A water valve (zone valve or master valve).
    ValveId,
    "valve-"
);
id_type!(
    /// Any sensor (soil, leak, flow, tank level, weather).
    SensorId,
    "sensor-"
);
