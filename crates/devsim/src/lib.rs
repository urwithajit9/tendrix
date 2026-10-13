//! # devsim — simulated devices for a real hub
//!
//! Runs a Terrarium `World` and speaks MQTT to the hub exactly as real devices
//! do: Root soil readings, Guard leak reports, flow and tank telemetry, and a
//! Stem that honours valve leases. The hub cannot tell the difference, which is
//! the point — every service runs unmodified.
//!
//! It is what makes the app, the cloud and the hub testable before any hardware
//! exists (spec 10 §10.1), and what lets a fault be injected on demand rather
//! than waited for.
//!
//! **The fake Stem honours leases properly** (FW-050). It is tempting to let a
//! simulated valve stay open until told otherwise, but then the hub's lease
//! renewal is never exercised and a bug in it would only appear on real
//! hardware — which is exactly the class of bug this is meant to catch.

pub mod control;

use std::collections::BTreeMap;
use std::sync::Arc;

use prost::Message as _;
use tendrix_genome::v1;
use tendrix_hub_common::bus::{Bus, Incoming, Qos};
use tendrix_hub_common::Topics;
use tendrix_seed::time::{Secs, Ts};
use tendrix_seed::SensorId;
use tendrix_terrarium::model::{Fault, World};
use tendrix_terrarium::scenarios::Scenario;
use tokio::sync::Mutex;
use tracing::{debug, info, warn};

/// How often each node reports (PRD-001, FW-032).
pub const REPORT_EVERY_S: Secs = 10 * 60;
/// Flow is reported every 5 s while an output is on, every 60 s otherwise
/// (FW-056). The simulation steps in minutes, so it reports every step.
pub const FLOW_EVERY_S: Secs = 60;
/// FW-032: a Root also reports immediately when VWC moves more than this since
/// its last report, rather than waiting out the interval.
///
/// This is not a detail. Moisture climbs quickly while a zone is watering, so
/// a real Root reports several times during a pulse and Cambium sees the rise
/// as it happens. A simulation that only honours the ten-minute half makes
/// Cambium decide on readings up to ten minutes stale, and it ends cycles
/// early — about 20 % less water over a fortnight, with no other symptom.
pub const REPORT_ON_CHANGE_PCT: f32 = 3.0;

/// One simulated output of the fake Stem.
#[derive(Debug, Clone, Copy)]
struct Output {
    open: bool,
    /// When the current lease expires. The Stem closes the output on its own at
    /// this point unless a renewal arrives first (FW-050).
    lease_until: Ts,
    last_seq: u64,
}

/// A fault the control API can inject.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inject {
    /// Wet a Guard: the hub should shut everything and lock out (SAF-020).
    Leak,
    /// A valve sticks open: close verification should catch it (SAF-023).
    StuckValve,
    /// The Stem stops answering: the lease should close the valve (HUB-007).
    StemOffline,
    /// The Stem answers again.
    StemOnline,
    /// Clear the injected faults a person would have fixed.
    Repair,
}

/// The simulated site.
pub struct Devsim {
    world: World,
    topics: Topics,
    stem: String,
    /// Stem output number per bed index, and the master's.
    valve_output: Vec<u32>,
    master_output: u32,
    outputs: BTreeMap<u32, Output>,
    /// Simulated time.
    now: Ts,
    step_s: Secs,
    last_report: Ts,
    /// The VWC each Root last reported, for FW-032's change trigger.
    last_reported_moisture: Vec<Option<f32>>,
    /// How often Roots report. PRD-001 asks for at least every ten minutes;
    /// a test can tighten it to compare against a simulator that feeds the
    /// rules engine every minute.
    report_every_s: Secs,
}

impl core::fmt::Debug for Devsim {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Devsim")
            .field("now", &self.now)
            .field("beds", &self.world.beds.len())
            .field("open_outputs", &self.open_outputs())
            .finish()
    }
}

impl Devsim {
    /// Builds a simulation from a Terrarium scenario, so devsim and the
    /// simulator always agree about what a garden is.
    #[must_use]
    pub fn from_scenario(sc: &Scenario, topics: Topics, stem: &str, step_s: Secs) -> Self {
        let world = World::new(
            sc.beds.clone(),
            sc.weather.clone(),
            sc.supply,
            sc.faults.clone(),
        );
        // Zone n is wired to output n, with the master above them all — the
        // same mapping heartwood.toml describes.
        let valve_output: Vec<u32> = (1..=sc.beds.len() as u32).collect();
        let master_output = sc.beds.len() as u32 + 1;
        let mut outputs = BTreeMap::new();
        for o in valve_output.iter().copied().chain([master_output]) {
            outputs.insert(
                o,
                Output {
                    open: false,
                    lease_until: Ts(0),
                    last_seq: 0,
                },
            );
        }
        Self {
            world,
            topics,
            stem: stem.to_owned(),
            valve_output,
            master_output,
            outputs,
            now: Ts(0),
            step_s,
            last_report: Ts(0),
            last_reported_moisture: vec![None; sc.beds.len()],
            report_every_s: REPORT_EVERY_S,
        }
    }

    /// Changes how often Roots report.
    pub fn set_report_interval(&mut self, every_s: Secs) {
        self.report_every_s = every_s.max(1);
    }

    #[must_use]
    pub fn now(&self) -> Ts {
        self.now
    }

    #[must_use]
    pub fn world(&self) -> &World {
        &self.world
    }

    #[must_use]
    pub fn open_outputs(&self) -> usize {
        self.outputs.values().filter(|o| o.open).count()
    }

    /// Whether one output is currently on.
    ///
    /// A harness driving the simulation needs this to tell whether a command
    /// has actually been applied yet. Stepping the world while a command is
    /// still in flight makes the world disagree with what the hub believes,
    /// and Heartwood reads that disagreement as a stuck valve
    /// (DEVELOPMENT.md finding 32).
    #[must_use]
    pub fn output_open(&self, output: u32) -> bool {
        self.outputs.get(&output).is_some_and(|o| o.open)
    }

    /// The output each zone valve is wired to, in zone order, and the supply's.
    #[must_use]
    pub fn wiring(&self) -> (&[u32], u32) {
        (&self.valve_output, self.master_output)
    }

    /// The topic the Stem listens on.
    #[must_use]
    pub fn cmd_topic(&self) -> String {
        self.topics.device_cmd(&self.stem)
    }

    /// Applies a valve command, as a Stem would, and returns the ack.
    ///
    /// Returns `None` while the Stem is offline, which is how `StemOffline`
    /// is simulated: the command is simply never answered.
    pub fn on_valve_command(&mut self, msg: &Incoming) -> Option<v1::ValveAck> {
        let cmd = v1::ValveCommand::decode(msg.payload.as_slice())
            .inspect_err(|e| warn!(error = %e, "undecodable valve command"))
            .ok()?;
        if self.world.link_lost() {
            debug!(seq = cmd.seq, "stem is offline; ignoring");
            return None;
        }
        let Some(out) = self.outputs.get_mut(&cmd.output) else {
            warn!(
                output = cmd.output,
                "command for an output this Stem does not have"
            );
            return None;
        };
        // PRO-021: ignore a stale or replayed sequence number. A renewal
        // reuses its seq, so equality is a renewal and must be honoured.
        if cmd.seq < out.last_seq {
            debug!(
                seq = cmd.seq,
                last = out.last_seq,
                "ignoring a stale command"
            );
            return None;
        }
        out.last_seq = cmd.seq;
        out.open = cmd.open;
        out.lease_until = if cmd.open {
            self.now + Secs::from(cmd.lease_s)
        } else {
            Ts(0)
        };
        self.apply_outputs();
        Some(v1::ValveAck {
            at: self.now.0,
            seq: cmd.seq,
            output: cmd.output,
            is_open: cmd.open,
            fault: None,
        })
    }

    /// Pushes the output states into the world's plumbing.
    fn apply_outputs(&mut self) {
        for (bed, output) in self.valve_output.clone().into_iter().enumerate() {
            let open = self.outputs.get(&output).is_some_and(|o| o.open);
            self.world.set_valve(bed, open);
        }
        let supply = self
            .outputs
            .get(&self.master_output)
            .is_some_and(|o| o.open);
        self.world.set_supply(supply);
    }

    /// Expires leases, then advances the world by one step.
    ///
    /// Expiring first is what makes this a faithful Stem: an output whose lease
    /// ran out is already closed before the water would have flowed.
    pub fn step(&mut self) {
        let now = self.now;
        let mut expired = Vec::new();
        for (output, o) in &mut self.outputs {
            if o.open && now >= o.lease_until {
                o.open = false;
                expired.push(*output);
            }
        }
        if !expired.is_empty() {
            info!(?expired, "leases expired; outputs closed by the Stem");
            self.apply_outputs();
        }
        self.world.step(now, self.step_s);
        self.now = now + self.step_s;
    }

    /// The telemetry due at the current time, as real devices would send it.
    #[must_use]
    pub fn telemetry(&mut self) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        let now = self.now;

        // Flow and tank come from the Stem, every step (FW-056, FW-057).
        out.push(self.frame(
            &self.stem.clone(),
            v1::telemetry::Reading::Flow(v1::FlowReading {
                lpm: self.world.flow_lpm(),
                total_l: 0.0,
            }),
        ));
        out.push(self.frame(
            &self.stem.clone(),
            v1::telemetry::Reading::Tank(v1::TankReading {
                level_pct: self.world.tank_pct(),
            }),
        ));

        // Guards report whenever wet, and on a heartbeat otherwise (FW-040).
        let beds = self.world.beds.len();
        for bed in 0..beds {
            let wet = self.world.leak_sensor_wet(bed);
            let Some(sensor) = self.world.beds.get(bed).map(|b| b.leak_sensor) else {
                continue;
            };
            if wet || now.since(self.last_report) >= self.report_every_s {
                let device = format!("guard-{:02}", bed + 1);
                out.push(self.frame(
                    &device,
                    v1::telemetry::Reading::Leak(v1::LeakReading {
                        sensor: Some(sensor_id(sensor)),
                        wet,
                    }),
                ));
            }
        }

        // Roots report every ten minutes, and immediately when the reading has
        // moved more than REPORT_ON_CHANGE_PCT (FW-032) — which is most of the
        // time while a zone is actually watering.
        let due = now.since(self.last_report) >= self.report_every_s;
        for bed in 0..beds {
            if !self.world.sensor_online(bed, now) {
                continue;
            }
            let Some(pct) = self.world.moisture.get(bed).copied() else {
                continue;
            };
            let changed = self
                .last_reported_moisture
                .get(bed)
                .copied()
                .flatten()
                // `is_none_or` would read better but is stable only from
                // 1.82; the workspace targets 1.80 (Cargo.toml).
                .map_or(true, |last| (pct - last).abs() > REPORT_ON_CHANGE_PCT);
            if !due && !changed {
                continue;
            }
            if let Some(slot) = self.last_reported_moisture.get_mut(bed) {
                *slot = Some(pct);
            }
            let device = format!("root-{:02}", bed + 1);
            out.push(self.frame(
                &device,
                v1::telemetry::Reading::Soil(v1::SoilReading {
                    // Zone n uses sensor n, matching the hub's mapping.
                    sensor: Some(v1::SensorId {
                        value: bed as u32 + 1,
                    }),
                    moisture_pct: pct,
                    soil_temp_c: None,
                    ec_ms_cm: None,
                }),
            ));
        }

        if due {
            // Air temperature, which the frost guard needs (SAF-032).
            out.push(self.frame(
                "leaf-01",
                v1::telemetry::Reading::Climate(v1::ClimateReading {
                    sensor: Some(v1::SensorId { value: 200 }),
                    air_temp_c: self.world.indoor_temp_c(now),
                    humidity_pct: 50.0,
                    light_lux: None,
                    co2_ppm: None,
                }),
            ));
            self.last_report = now;
        }
        out
    }

    fn frame(&self, device: &str, reading: v1::telemetry::Reading) -> (String, Vec<u8>) {
        let t = v1::Telemetry {
            at: self.now.0,
            device_id: device.to_owned(),
            battery_mv: 3_000,
            rssi_dbm: -60,
            reading: Some(reading),
        };
        (self.topics.device_telemetry(device), t.encode_to_vec())
    }

    /// Injects a fault on demand (spec 10 §10.1).
    pub fn inject(&mut self, what: Inject) {
        match what {
            Inject::Leak => {
                info!("injecting a leak");
                self.world.faults.push(Fault::Leak {
                    bed: 0,
                    at: self.now,
                });
            }
            Inject::StuckValve => {
                info!("injecting a stuck valve");
                self.world.faults.push(Fault::StuckValve {
                    bed: 0,
                    at: self.now,
                });
            }
            Inject::StemOffline => {
                info!("taking the stem offline");
                self.world.lose_link(self.now);
            }
            Inject::StemOnline => {
                info!("bringing the stem back");
                self.world.restore_link();
            }
            Inject::Repair => {
                info!("repairing");
                self.world.repair(self.now);
            }
        }
    }
}

fn sensor_id(s: SensorId) -> v1::SensorId {
    v1::SensorId {
        value: u32::from(s.0),
    }
}

/// Publishes one batch of telemetry.
///
/// # Errors
/// If a publish cannot be queued.
pub async fn publish_all(bus: &Bus, frames: Vec<(String, Vec<u8>)>) -> anyhow::Result<()> {
    for (topic, payload) in frames {
        bus.publish_raw(&topic, payload, Qos::AtLeastOnce, false)
            .await?;
    }
    Ok(())
}

/// A devsim shared between the stepping loop and the control API.
pub type Shared = Arc<Mutex<Devsim>>;
