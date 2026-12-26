//! The event loop: MQTT and a tick in, actions and leased commands out
//! (HUB-002, HUB-003, HUB-008).
//!
//! The ordering here is a requirement, not an implementation detail. HUB-003
//! says every `Action` is published to `hub/action` **before** the hardware is
//! driven. If the order were reversed, a hub that died between the two would
//! have opened a valve that no other service — and no person — ever saw
//! recorded. Publishing first means the worst case is a recorded action that
//! did not happen, which Cambium reconciles, rather than an unrecorded one that
//! did.
//!
//! The loop owns the `Heartwood` and is the only thing that calls `handle`, so
//! there is exactly one place where safety state changes and exactly one place
//! that persists it.

use prost::Message as _;
use tendrix_genome::v1;
use tendrix_heartwood::{Event, Heartwood};
use tendrix_hub_common::bus::{Bus, Incoming, Qos};
use tendrix_hub_common::config::HeartwoodSetup;
use tendrix_hub_common::Topics;
use tendrix_seed::msg::Action;
use tendrix_seed::time::Ts;
use tendrix_seed::SensorId;
use tracing::{debug, error, info, warn};

use crate::driver::StemDriver;
use crate::outcome;
use crate::reload::{Decision, ReloadGate};
use crate::state::StateFile;

/// Something the hub can do to get a person's attention locally: the Grove
/// Hub's buzzer and red LED (HUB-011). A no-op on a laptop.
pub trait LocalAlarm: Send + Sync {
    fn set(&self, sounding: bool);
}

/// Used where there is no buzzer.
#[derive(Debug, Clone, Copy, Default)]
pub struct SilentAlarm;

impl LocalAlarm for SilentAlarm {
    fn set(&self, _sounding: bool) {}
}

/// Everything the loop needs.
pub struct Service {
    pub heartwood: Heartwood,
    pub driver: StemDriver,
    pub state: StateFile,
    pub topics: Topics,
    pub alarm: Box<dyn LocalAlarm>,
    /// Set when the persisted state differs from what was last written.
    dirty: bool,
    /// A validated configuration waiting for the garden to go quiet (HUB-010).
    reload: ReloadGate,
}

impl core::fmt::Debug for Service {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Service")
            .field("open_valves", &self.heartwood.open_valves())
            .field("supply_on", &self.heartwood.supply_on())
            .field("lockout", &self.heartwood.lockout())
            .finish()
    }
}

impl Service {
    #[must_use]
    pub fn new(
        heartwood: Heartwood,
        setup: &HeartwoodSetup,
        state: StateFile,
        topics: Topics,
        alarm: Box<dyn LocalAlarm>,
    ) -> Self {
        Self {
            heartwood,
            driver: StemDriver::new(setup),
            state,
            topics,
            alarm,
            dirty: true,
            reload: ReloadGate::default(),
        }
    }

    /// Whether a new configuration may be applied right now (HUB-010).
    ///
    /// All three conditions matter. An open valve or a live supply means the
    /// valve map must not change under the hardware; an unacknowledged
    /// command means a Stem may be about to report an output this hub is
    /// about to stop believing in.
    #[must_use]
    pub fn is_quiescent(&self) -> bool {
        self.heartwood.open_valves().is_empty()
            && !self.heartwood.supply_on()
            && self.driver.awaiting_acks() == 0
    }

    /// Queues a validated configuration (HUB-010).
    pub fn request_reload(&mut self, setup: HeartwoodSetup) {
        if self.is_quiescent() {
            info!("configuration reload requested");
        } else {
            info!("configuration reload requested; waiting for watering to finish");
        }
        self.reload.request(setup);
    }

    #[must_use]
    pub fn reload_pending(&self) -> bool {
        self.reload.is_pending()
    }

    /// Applies a queued configuration if it is safe to (HUB-010).
    ///
    /// The runtime state is carried across rather than restarted:
    /// `Heartwood::restore` rebuilds from a snapshot, so the daily budget
    /// already spent, a latched lockout and the wet sensors all survive a
    /// reload. A reload that reset the day's usage would be a way to water
    /// twice the daily limit by editing a comment.
    ///
    /// Returns the actions the restore produced. They should be empty — the
    /// hub is quiescent, so there is nothing to close — except when a lockout
    /// is being re-announced.
    pub fn poll_reload(&mut self, now: Ts) -> Vec<Action> {
        let Decision::Apply(setup) = self.reload.poll(self.is_quiescent()) else {
            return Vec::new();
        };

        let snapshot = self.heartwood.snapshot(now);
        let (heartwood, actions) = Heartwood::restore(setup.config.clone(), &snapshot, now);
        self.heartwood = heartwood;
        // The wiring lives in the driver, not in Heartwood, and it can change
        // between versions too. Safe to rebuild only because nothing is open
        // and nothing is awaiting an acknowledgement.
        self.driver = StemDriver::new(&setup);
        self.dirty = true;

        info!(
            max_run_s = setup.config.max_run_s,
            max_daily_s = setup.config.max_daily_s,
            valves = setup.valves.len(),
            "configuration reloaded"
        );
        actions
    }

    /// The topics Heartwood listens on (HUB-002).
    #[must_use]
    pub fn subscriptions(&self) -> Vec<String> {
        vec![
            self.topics.hub_cmd(),
            self.topics.any_device_telemetry(),
            self.topics.any_device_ack(),
            self.topics.cambium_heartbeat(),
        ]
    }

    /// Feeds one event through Heartwood and does what its actions say.
    ///
    /// # Errors
    /// If publishing fails. A failure to publish is not a reason to skip
    /// driving the hardware when the action is a *close*: see below.
    pub async fn handle(
        &mut self,
        bus: &Bus,
        now: Ts,
        event: Event,
    ) -> anyhow::Result<Vec<Action>> {
        let actions = self.heartwood.handle(now, event);
        if actions.is_empty() {
            return Ok(actions);
        }
        self.dirty = true;

        for action in &actions {
            // HUB-003: publish first, then drive.
            let encoded = v1::Action::from(*action).encode_to_vec();
            if let Err(e) = bus
                .publish_raw(&self.topics.hub_action(), encoded, Qos::AtLeastOnce, false)
                .await
            {
                // Carrying on is deliberate. Not driving the hardware because
                // the broker is unhappy would leave a valve open that Heartwood
                // has decided to close, and closing is always the safe side.
                error!(error = %e, ?action, "could not publish an action; driving anyway");
            }

            if let Action::Alarm(alarm) = action {
                warn!(?alarm, "safety alarm");
                if alarm.locks_out() {
                    self.alarm.set(true);
                }
            }
            if matches!(action, Action::LockoutCleared) {
                self.alarm.set(false);
            }

            for out in self.driver.on_action(now, action) {
                self.send(bus, &out).await;
            }
        }

        self.persist(now)?;
        self.publish_safety_state(bus, now).await;
        Ok(actions)
    }

    /// Acts on a message from the bus, and answers it if it was a command
    /// somebody is waiting on (CLD-031).
    ///
    /// # Errors
    /// As [`Service::handle`].
    pub async fn receive(&mut self, bus: &Bus, now: Ts, msg: &Incoming) -> anyhow::Result<()> {
        let Some(event) = self.event_from(msg) else {
            return Ok(());
        };
        let actions = self.handle(bus, now, event).await?;
        let Event::Command(command) = event else {
            return Ok(());
        };
        if let Some(verdict) = outcome::verdict(&command, &actions) {
            let why = verdict.err().map(outcome::reason);
            bus.publish_outcome(
                &self.topics.outcome(),
                &msg.command_id(),
                now,
                why.as_deref().map_or(Ok(()), Err),
            )
            .await;
        }
        Ok(())
    }

    /// Closes every output this hub drives, and holds back opens for one
    /// lease ([`StemDriver::start`]). Call once, before anything else is sent.
    pub async fn start_outputs(&mut self, bus: &Bus, now: Ts) {
        for out in self.driver.start(now) {
            self.send(bus, &out).await;
        }
    }

    /// The one-second tick (HUB-008), plus lease renewals and ACK chasing.
    ///
    /// # Errors
    /// If the state cannot be persisted.
    pub async fn tick(&mut self, bus: &Bus, now: Ts) -> anyhow::Result<()> {
        let (send, events) = self.driver.poll(now);
        for out in &send {
            self.send(bus, out).await;
        }
        // A Stem that stopped answering is news for Heartwood, which closes the
        // valve for accounting and refuses it until it is back (HUB-007).
        for e in events {
            Box::pin(self.handle(bus, now, e)).await?;
        }
        Box::pin(self.handle(bus, now, Event::Tick)).await?;
        Ok(())
    }

    async fn send(&self, bus: &Bus, out: &crate::driver::Outgoing) {
        let topic = self.topics.device_cmd(&out.stem);
        let payload = out.command.encode_to_vec();
        if let Err(e) = bus
            .publish_raw(&topic, payload, Qos::AtLeastOnce, false)
            .await
        {
            error!(error = %e, stem = %out.stem, "could not send a valve command");
        } else {
            debug!(
                stem = %out.stem,
                output = out.command.output,
                open = out.command.open,
                seq = out.command.seq,
                "valve command"
            );
        }
    }

    /// Writes the safety state now, whatever has happened.
    ///
    /// Called once at startup so that a hub which cannot persist says so
    /// immediately instead of at its first valve. `persist` only runs when
    /// something changed, and on an idle hub nothing does — so a unit that
    /// had not been granted write access to its own state directory started
    /// cleanly, looked healthy, and was one event away from failing to save
    /// a lockout (HUB-012). Failing at startup is the loud version of that.
    ///
    /// # Errors
    /// If the state cannot be written.
    pub fn persist_now(&mut self, now: Ts) -> anyhow::Result<()> {
        self.dirty = true;
        self.persist(now)
    }

    fn persist(&mut self, now: Ts) -> anyhow::Result<()> {
        if !self.dirty {
            return Ok(());
        }
        self.state.save(&self.heartwood.snapshot(now))?;
        self.dirty = false;
        Ok(())
    }

    /// Retained on `hub/safety/state` so a restarting service or a reconnecting
    /// app learns the posture without waiting for the next event (spec 06 §6.2).
    async fn publish_safety_state(&self, bus: &Bus, now: Ts) {
        let snap = self.heartwood.snapshot(now);
        let state = v1::SafetyState {
            at: now.0,
            lockout: snap.lockout.map(v1::Alarm::from),
            wet_sensors: snap.wet_sensors.into_iter().map(Into::into).collect(),
            faulted_valves: snap.faulted.into_iter().map(Into::into).collect(),
            open_valves: self
                .heartwood
                .open_valves()
                .into_iter()
                .map(Into::into)
                .collect(),
            supply_on: self.heartwood.supply_on(),
        };
        if let Err(e) = bus
            .publish_raw(
                &self.topics.safety_state(),
                state.encode_to_vec(),
                Qos::AtLeastOnce,
                true,
            )
            .await
        {
            warn!(error = %e, "could not publish the safety state");
        }
    }

    /// Turns a message from the bus into a Heartwood event, if it is one.
    ///
    /// Anything unrecognised is dropped with a log line rather than guessed at:
    /// a malformed telemetry frame must not become a plausible reading.
    #[must_use]
    pub fn event_from(&self, msg: &Incoming) -> Option<Event> {
        let topic = &msg.topic;
        if topic == &self.topics.hub_cmd() {
            return match msg.command() {
                Ok(c) => Some(Event::Command(c)),
                Err(e) => {
                    warn!(error = %e, "ignoring an undecodable command");
                    None
                }
            };
        }
        if topic == &self.topics.cambium_heartbeat() {
            return Some(Event::EngineHeartbeat);
        }
        let device = self.topics.device_in(topic)?;
        if topic.ends_with("/ack") {
            // Acks are handled by the driver, not Heartwood.
            return None;
        }
        let t = v1::Telemetry::decode(msg.payload.as_slice())
            .inspect_err(|e| warn!(error = %e, %device, "ignoring undecodable telemetry"))
            .ok()?;
        telemetry_event(&t)
    }

    /// Lets the driver see an ack before Heartwood does.
    pub fn ack_from(&mut self, msg: &Incoming) -> Vec<Event> {
        let Some(stem) = self.topics.device_in(&msg.topic) else {
            return Vec::new();
        };
        if !msg.topic.ends_with("/ack") {
            return Vec::new();
        }
        match v1::ValveAck::decode(msg.payload.as_slice()) {
            Ok(ack) => {
                if let Some(fault) = ack.fault {
                    warn!(%stem, output = ack.output, fault, "stem reports an output fault");
                }
                self.driver.on_ack(stem, ack.seq)
            }
            Err(e) => {
                warn!(error = %e, %stem, "ignoring an undecodable ack");
                Vec::new()
            }
        }
    }

    /// Replays the actions a restore produced, so the rest of the hub sees them.
    ///
    /// # Errors
    /// If publishing fails.
    pub async fn announce_restore(
        &mut self,
        bus: &Bus,
        now: Ts,
        actions: &[Action],
    ) -> anyhow::Result<()> {
        for action in actions {
            let encoded = v1::Action::from(*action).encode_to_vec();
            let _ = bus
                .publish_raw(&self.topics.hub_action(), encoded, Qos::AtLeastOnce, false)
                .await;
            if let Action::Alarm(a) = action {
                if a.locks_out() {
                    self.alarm.set(true);
                }
            }
        }
        if let Some(lockout) = self.heartwood.lockout() {
            info!(?lockout, "starting locked out");
            self.alarm.set(true);
        }
        self.publish_safety_state(bus, now).await;
        Ok(())
    }
}

/// Maps a telemetry frame to the event Heartwood cares about, if any.
///
/// Heartwood listens for leaks, flow, tank level and air temperature. Soil
/// moisture is Cambium's business, so it is not an event here.
fn telemetry_event(t: &v1::Telemetry) -> Option<Event> {
    use v1::telemetry::Reading;
    match t.reading.as_ref()? {
        Reading::Leak(l) => Some(Event::Leak {
            sensor: SensorId(u16::try_from(l.sensor.as_ref()?.value).ok()?),
            wet: l.wet,
        }),
        Reading::Flow(f) => Some(Event::Flow { lpm: f.lpm }),
        Reading::Tank(t) => Some(Event::TankLevel { pct: t.level_pct }),
        Reading::Climate(c) => Some(Event::AirTemp { c: c.air_temp_c }),
        // Soil is Cambium's; weather does not reach Heartwood.
        Reading::Soil(_) | Reading::Weather(_) => None,
    }
}
