//! Cambium's event loop (HUB-021, HUB-022, HUB-023, HUB-027).
//!
//! Cambium decides what *should* happen and asks Heartwood, which decides
//! whether it is safe. Nothing in this file opens a valve: "water now" becomes
//! an `OpenValve` on `hub/cmd` with `source: User`, and Heartwood applies the
//! same limits to a person as to automation (SAF-033). Vein enforces that at
//! the broker — Cambium has no permission to publish to `dev/+/cmd` (PRO-030).

use prost::Message as _;
use tendrix_cambium::{Cambium, Notification};
use tendrix_genome::v1;
use tendrix_hub_common::bus::{Bus, Incoming, Qos};
use tendrix_hub_common::Topics;
use tendrix_seed::decide::WeatherOutlook;
use tendrix_seed::msg::{Command, CommandSource};
use tendrix_seed::time::{Secs, Ts, HOUR};
use tendrix_seed::ZoneId;
use tracing::{debug, info, warn};

use crate::commands::SiteCommand;
use crate::quiet::{Delivery, NotificationQueue};
use crate::store::Store;

/// HUB-021.
pub const TICK_S: Secs = 60;
/// HUB-022: Heartwood's engine watchdog expects these (SAF-009).
pub const HEARTBEAT_S: Secs = 10;
/// HUB-027: an outlook older than this is treated as unknown — no rain skip,
/// no heat boost. Guessing at stale weather is how `forecast-wrong` happened
/// (DEC-020).
pub const WEATHER_STALE_S: Secs = 6 * HOUR;

/// How far ahead of this hub's clock a forecast's timestamp may be.
///
/// Two machines, two clocks. Five minutes covers ordinary drift;
/// beyond it the timestamp is not skew but a wrong clock, and an
/// outlook from the future is the one that never goes stale — because
/// [`Ts::since`] saturates at zero.
pub const MAX_FORECAST_SKEW_S: Secs = 5 * 60;

/// Cambium plus everything it needs to run.
pub struct Service {
    pub cambium: Cambium,
    pub store: Store,
    pub notifications: NotificationQueue,
    pub topics: Topics,
    weather: Option<(WeatherOutlook, Ts)>,
    hold_until: Option<Ts>,
    away: bool,
    /// Notifications produced outside a tick (from Heartwood's actions),
    /// delivered on the next one so quiet hours apply to them too.
    pending: Vec<Notification>,
}

impl core::fmt::Debug for Service {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Service")
            .field("weather", &self.weather.map(|(_, at)| at))
            .field("hold_until", &self.hold_until)
            .field("away", &self.away)
            .finish()
    }
}

/// What became of a [`SiteCommand`], as far as Cambium can say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    Done,
    Refused(&'static str),
    /// Only Heartwood knows whether a valve opens, so it answers.
    AskedHeartwood,
}

const UNKNOWN_ZONE: &str = "unknown_zone";

impl Service {
    #[must_use]
    pub fn new(
        cambium: Cambium,
        store: Store,
        notifications: NotificationQueue,
        topics: Topics,
    ) -> Self {
        Self {
            cambium,
            store,
            notifications,
            topics,
            weather: None,
            hold_until: None,
            away: false,
            pending: Vec::new(),
        }
    }

    /// HUB-022's subscriptions.
    #[must_use]
    pub fn subscriptions(&self) -> Vec<String> {
        vec![
            self.topics.any_device_telemetry(),
            self.topics.hub_action(),
            self.topics.weather(),
            self.topics.cambium_cmd(),
        ]
    }

    /// Restores the site switches a person set before the last restart.
    ///
    /// # Errors
    /// If the store cannot be read.
    pub async fn load_switches(&mut self) -> anyhow::Result<()> {
        self.hold_until = self.store.hold().await?;
        self.away = self.store.away().await?;
        Ok(())
    }

    #[must_use]
    pub fn is_held(&self, now: Ts) -> bool {
        match self.hold_until {
            None => false,
            // Stored as 0 for "until a person resumes".
            Some(Ts(0)) => true,
            Some(until) => now < until,
        }
    }

    /// The outlook, or `None` if it is missing or stale (HUB-027).
    #[must_use]
    pub fn weather_now(&self, now: Ts) -> WeatherOutlook {
        match self.weather {
            Some((w, at)) if now.since(at) <= WEATHER_STALE_S => w,
            Some((_, at)) => {
                debug!(
                    age_s = now.since(at),
                    "weather is stale; treating as unknown"
                );
                WeatherOutlook::default()
            }
            None => WeatherOutlook::default(),
        }
    }

    /// One Cambium tick: decide, ask Heartwood, tell the person (HUB-021).
    ///
    /// # Errors
    /// If the store cannot be written.
    pub async fn tick(&mut self, bus: &Bus, now: Ts) -> anyhow::Result<()> {
        // A hold means the person has said stop. Decisions still run — the app
        // should still show a zone as dry — but nothing is asked of Heartwood.
        let held = self.is_held(now);
        let weather = self.weather_now(now);
        let out = self.cambium.tick(now, &weather);

        for cmd in out.commands {
            if held {
                debug!(?cmd, "site is on hold; not asking Heartwood");
                continue;
            }
            self.send_command(bus, &cmd, "").await;
        }
        for n in core::mem::take(&mut self.pending)
            .into_iter()
            .chain(out.notifications)
        {
            self.deliver(bus, now, n).await;
        }
        for (zone, _) in &out.decisions {
            self.publish_zone_state(bus, *zone).await;
        }

        // Anything the quiet-hours queue has been holding overnight.
        for d in self.notifications.poll(now) {
            self.send_delivery(bus, &d).await;
        }

        self.persist_states(now).await?;
        self.store.sweep_approvals(now).await?;
        Ok(())
    }

    /// HUB-022: Heartwood's engine watchdog closes everything if these stop
    /// (SAF-009), so this is the one publish that must never be skipped.
    pub async fn heartbeat(&self, bus: &Bus, now: Ts) {
        let hb = v1::Heartbeat {
            at: now.0,
            service: "cambium".to_owned(),
            uptime_s: 0,
        };
        if let Err(e) = bus
            .publish_raw(
                &self.topics.cambium_heartbeat(),
                hb.encode_to_vec(),
                // QoS 0 (spec 06 §6.2): a missed one is covered by the next,
                // and queueing them behind a slow link would be worse.
                Qos::AtMostOnce,
                false,
            )
            .await
        {
            warn!(error = %e, "could not send a heartbeat");
        }
    }

    /// `command_id` is the person's request this carries out, or empty for the
    /// engine's own.
    async fn send_command(&self, bus: &Bus, cmd: &Command, command_id: &str) {
        let payload = v1::Command {
            command_id: command_id.to_owned(),
            ..v1::Command::from(*cmd)
        }
        .encode_to_vec();
        if let Err(e) = bus
            .publish_raw(&self.topics.hub_cmd(), payload, Qos::AtLeastOnce, false)
            .await
        {
            warn!(error = %e, ?cmd, "could not ask Heartwood");
        }
    }

    /// Offers a notification directly. Exposed for tests that need to exercise
    /// quiet hours without manufacturing a decision that produces one.
    pub async fn notify_for_test(&mut self, bus: &Bus, now: Ts, n: Notification) {
        self.deliver(bus, now, n).await;
    }

    async fn deliver(&mut self, bus: &Bus, now: Ts, n: Notification) {
        for d in self.notifications.offer(now, n) {
            self.send_delivery(bus, &d).await;
        }
    }

    async fn send_delivery(&self, bus: &Bus, d: &Delivery) {
        // HUB-025 says *one* summary, not a burst at 07:00. Publishing the held
        // notifications individually would wake someone with five pushes at the
        // moment quiet hours end, which is the thing quiet hours exist to avoid.
        let payload = match d {
            Delivery::Now(n) => encode_notification(n),
            Delivery::Summary(all) => v1::Notification {
                at: 0,
                kind: Some(v1::notification::Kind::Summary(v1::notification::Summary {
                    items: all.iter().map(wire_notification).collect(),
                })),
            }
            .encode_to_vec(),
        };
        if let Err(e) = bus
            .publish_raw(&self.topics.notify(), payload, Qos::AtLeastOnce, false)
            .await
        {
            warn!(error = %e, "could not publish a notification");
        }
    }

    async fn publish_zone_state(&self, bus: &Bus, zone: ZoneId) {
        let Some(state) = self.cambium.zone_state(zone) else {
            return;
        };
        let wire = v1::ZoneState::from((zone, state.clone()));
        if let Err(e) = bus
            .publish_raw(
                &self.topics.zone_state(zone),
                wire.encode_to_vec(),
                Qos::AtLeastOnce,
                // Retained, so a late subscriber sees the garden immediately.
                true,
            )
            .await
        {
            warn!(error = %e, %zone, "could not publish zone state");
        }
    }

    async fn persist_states(&self, _now: Ts) -> anyhow::Result<()> {
        let zones: Vec<ZoneId> = self.cambium.zone_configs().map(|z| z.id).collect();
        for zone in zones {
            if let Some(state) = self.cambium.zone_state(zone) {
                self.store.save_state(zone, state).await?;
            }
        }
        Ok(())
    }

    /// Takes a message from `hub/cambium/cmd`, acts on it, and answers whoever
    /// is waiting (CLD-031). Returns whether it was one.
    ///
    /// # Errors
    /// If the store cannot be written.
    pub async fn receive(&mut self, bus: &Bus, now: Ts, msg: &Incoming) -> anyhow::Result<bool> {
        if msg.topic != self.topics.cambium_cmd() {
            return Ok(false);
        }
        let id = msg.command_id();
        let settled = match command_from(&self.topics, msg) {
            Some(command) => self.apply_as(bus, now, command, &id).await,
            None => Ok(Settled::Refused("invalid")),
        };
        let result = match &settled {
            // Heartwood has the command now, and the id with it.
            Ok(Settled::AskedHeartwood) => return Ok(true),
            Ok(Settled::Done) => Ok(()),
            Ok(Settled::Refused(why)) => Err(*why),
            Err(_) => Err("not_stored"),
        };
        bus.publish_outcome(&self.topics.outcome(), &id, now, result)
            .await;
        settled.map(|_| true)
    }

    /// Applies one request from the app, the API or a bridge (HUB-023).
    ///
    /// # Errors
    /// If the store cannot be written.
    pub async fn apply(
        &mut self,
        bus: &Bus,
        now: Ts,
        command: SiteCommand,
    ) -> anyhow::Result<Settled> {
        self.apply_as(bus, now, command, "").await
    }

    async fn apply_as(
        &mut self,
        bus: &Bus,
        now: Ts,
        command: SiteCommand,
        command_id: &str,
    ) -> anyhow::Result<Settled> {
        match command {
            SiteCommand::SetZoneConfig(cfg) => {
                // Checked before stored: a stored config the engine refuses
                // would stop Cambium starting at all.
                let zone = cfg.id;
                if let Err(why) = self.cambium.set_zone_config((*cfg).clone()) {
                    warn!(%zone, %why, "zone configuration refused");
                    return Ok(Settled::Refused("invalid"));
                }
                info!(%zone, "zone configuration changed");
                self.store.save_zone(&cfg).await?;
                self.publish_zone_state(bus, zone).await;
            }
            SiteCommand::SetProfile(profile) => {
                // Checked before stored, for the same reason.
                if let Err(why) = self.cambium.set_profile((*profile).clone()) {
                    warn!(%why, "plant profile refused");
                    return Ok(Settled::Refused("invalid"));
                }
                info!(key = %profile.key, "plant profile changed");
                self.store.save_profile(&profile).await?;
            }
            SiteCommand::SetMode { zone, .. } | SiteCommand::Approve { zone }
                if self.cambium.zone_state(zone).is_none() =>
            {
                warn!(%zone, "a command for an unknown zone");
                return Ok(Settled::Refused(UNKNOWN_ZONE));
            }
            SiteCommand::SetMode { zone, mode } => {
                info!(%zone, ?mode, "mode changed");
                self.cambium.set_mode(zone, mode);
                if let Some(mut cfg) = self.cambium.zone_configs().find(|z| z.id == zone).cloned() {
                    cfg.mode = mode;
                    self.store.save_zone(&cfg).await?;
                }
                self.publish_zone_state(bus, zone).await;
            }
            SiteCommand::Approve { zone } => {
                info!(%zone, "approved");
                self.store.approve(zone, now).await?;
                self.cambium.approve(zone);
                self.publish_zone_state(bus, zone).await;
            }
            SiteCommand::WaterNow { zone, duration_s } => {
                // Becomes a request to Heartwood, which still applies every
                // limit (SAF-033). Cambium cannot open a valve itself.
                let Some(cfg) = self.cambium.zone_configs().find(|z| z.id == zone) else {
                    warn!(%zone, "water now for an unknown zone");
                    return Ok(Settled::Refused(UNKNOWN_ZONE));
                };
                let cmd = Command::OpenValve {
                    valve: cfg.valve,
                    duration_s,
                    source: CommandSource::User,
                };
                info!(%zone, duration_s, "watering on request");
                self.send_command(bus, &cmd, command_id).await;
                return Ok(Settled::AskedHeartwood);
            }
            SiteCommand::Hold { until } => {
                info!(?until, "site on hold");
                self.hold_until = Some(until.unwrap_or(Ts(0)));
                self.store.set_hold(self.hold_until).await?;
                // Stop anything running now, through Heartwood (PRD-012).
                self.send_command(bus, &Command::CloseAll, "").await;
            }
            SiteCommand::Resume => {
                info!("hold released");
                self.hold_until = None;
                self.store.set_hold(None).await?;
            }
            SiteCommand::SetAway { away } => {
                info!(away, "away mode");
                self.away = away;
                self.store.set_away(away).await?;
            }
        }
        Ok(Settled::Done)
    }

    /// Feeds a message from the bus in. Returns `true` if it was a new soil
    /// reading, which HUB-021 says should tick immediately rather than wait.
    #[must_use]
    pub fn absorb(&mut self, now: Ts, msg: &Incoming) -> bool {
        let topic = &msg.topic;
        if topic == &self.topics.hub_action() {
            if let Ok(action) = msg.action() {
                let notes = self.cambium.on_action(now, &action);
                self.pending.extend(notes);
            }
            return false;
        }
        if topic == &self.topics.weather() {
            match msg.weather() {
                // Stored against the time it was *forecast*, not the
                // time it arrived. `hub/weather` is retained, so a
                // Cambium that restarts is handed whatever is sitting
                // there — stamping it `now` made a week-old forecast
                // from a Canopy that had gone quiet read as current,
                // and a stuck "rain expected" holds watering.
                Ok((w, Some(at))) if at.0 <= now.0.saturating_add(MAX_FORECAST_SKEW_S) => {
                    debug!(?w, age_s = now.since(at), "weather outlook");
                    self.weather = Some((w, at));
                }
                // Dated further ahead than two clocks can plausibly
                // differ. `Ts::since` saturates at zero, so such an
                // outlook never ages: it would be fresh until the hub's
                // clock caught up.
                Ok((_, Some(at))) => {
                    warn!(
                        ahead_s = at.0.saturating_sub(now.0),
                        "an outlook dated in the future cannot be aged; ignoring it"
                    );
                }
                // No `at` at all. HUB-027 is a rule about age, and this
                // one has none to judge.
                Ok((_, None)) => {
                    warn!("an outlook with no timestamp cannot be aged; ignoring it");
                }
                Err(e) => debug!(error = %e, "undecodable weather outlook"),
            }
            return false;
        }
        if self.topics.device_in(topic).is_some() {
            if let Ok(t) = v1::Telemetry::decode(msg.payload.as_slice()) {
                if let Some(v1::telemetry::Reading::Soil(s)) = t.reading {
                    if let Some(zone) = self.zone_for_sensor(&s) {
                        self.cambium.record_moisture(zone, s.moisture_pct, now);
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Which zone a soil reading belongs to.
    ///
    /// For now a sensor id maps to the zone of the same number. Real sensor
    /// assignment arrives with the zone wizard (APP-005) and `hub-api`.
    fn zone_for_sensor(&self, s: &v1::SoilReading) -> Option<ZoneId> {
        let id = u16::try_from(s.sensor.as_ref()?.value).ok()?;
        let zone = ZoneId(id);
        self.cambium
            .zone_configs()
            .any(|z| z.id == zone)
            .then_some(zone)
    }
}

/// Decodes a request on `hub/cambium/cmd` (HUB-023, spec 06 §6.2).
///
/// Separate from [`Service::absorb`] because the two have different
/// consequences and the caller should see which it is handling: `absorb` folds
/// an observation into Cambium's view, while a `SiteCommand` is somebody asking
/// for something and is passed to [`Service::apply`], which may publish an
/// `OpenValve` for Heartwood to judge.
///
/// Anything undecodable is dropped with a log line. An unknown mode or an
/// out-of-range duration must not become a plausible command — that is the
/// validation boundary `commands::SiteCommand` exists to be, and hub-api and
/// Pollen both write this topic from outside the hub.
#[must_use]
pub fn command_from(topics: &Topics, msg: &Incoming) -> Option<SiteCommand> {
    if msg.topic != topics.cambium_cmd() {
        return None;
    }
    let wire = v1::CambiumCommand::decode(msg.payload.as_slice())
        .inspect_err(|e| warn!(error = %e, "ignoring an undecodable site command"))
        .ok()?;
    SiteCommand::try_from(wire)
        .inspect_err(|e| warn!(error = %e, "ignoring an unusable site command"))
        .ok()
}

/// Encodes a notification for `hub/notify`.
fn encode_notification(n: &Notification) -> Vec<u8> {
    wire_notification(n).encode_to_vec()
}

/// The wire form, so a summary can carry several.
fn wire_notification(n: &Notification) -> v1::Notification {
    use v1::notification::Kind;
    let kind = match n {
        Notification::ZoneDry { zone, pct } => Kind::ZoneDry(v1::notification::ZoneDry {
            zone: Some((*zone).into()),
            pct: *pct,
        }),
        Notification::WateringSuggested {
            zone,
            duration_s,
            pct,
        } => Kind::WateringSuggested(v1::notification::WateringSuggested {
            zone: Some((*zone).into()),
            duration_s: *duration_s,
            pct: *pct,
        }),
        Notification::NoReading { zone } => Kind::NoReading(v1::notification::NoReading {
            zone: Some((*zone).into()),
        }),
        Notification::SensorStale { zone, last_seen } => {
            Kind::SensorStale(v1::notification::SensorStale {
                zone: Some((*zone).into()),
                last_seen: last_seen.0,
            })
        }
        Notification::Waterlogged { zone, pct } => {
            Kind::Waterlogged(v1::notification::Waterlogged {
                zone: Some((*zone).into()),
                pct: *pct,
            })
        }
        Notification::DailyLimitReached { zone, pct } => {
            Kind::DailyLimitReached(v1::notification::DailyLimitReached {
                zone: Some((*zone).into()),
                pct: *pct,
            })
        }
        Notification::WateringBlocked { zone, reason } => {
            Kind::WateringBlocked(v1::notification::WateringBlocked {
                zone: Some((*zone).into()),
                reason: v1::RejectReason::from(*reason) as i32,
            })
        }
        Notification::Safety(alarm) => Kind::Safety(v1::Alarm::from(*alarm)),
        Notification::LockoutCleared => Kind::LockoutCleared(true),
        Notification::FallbackWatering { zone, last_seen } => {
            Kind::FallbackWatering(v1::notification::FallbackWatering {
                zone: Some((*zone).into()),
                last_seen: last_seen.0,
            })
        }
    };
    v1::Notification {
        at: 0,
        kind: Some(kind),
    }
}
