//! Compares a sensor outage with and without the DEC-011 fallback, for
//! several outage lengths starting on the morning of day 4.
use tendrix_seed::time::{DAY, HOUR};
use tendrix_seed::Ts;
use tendrix_terrarium::model::Fault;
use tendrix_terrarium::run::run_tendrix;
use tendrix_terrarium::scenarios::sensor_outage_heatwave;

fn main() {
    for hours in [72_u64, 96, 120, 144] {
        for fallback in [false, true] {
            let mut sc = sensor_outage_heatwave(fallback);
            let from = Ts(4 * DAY + 6 * HOUR);
            sc.faults = vec![Fault::SensorDropout {
                bed: 0,
                from,
                to: from + hours * HOUR,
            }];
            let r = run_tendrix(&sc);
            let Some(b) = r.beds.first() else { return };
            println!(
                "outage {hours:>3} h fallback={fallback:<5} basil: dry {:>5.1} h, waterlogged {:.1} h, water {:>4.1} L, drained {:.1} L",
                b.dry_stress_s as f32 / 3600.0,
                b.waterlogged_s as f32 / 3600.0,
                b.irrigated_l,
                b.drained_l
            );
        }
    }
}
