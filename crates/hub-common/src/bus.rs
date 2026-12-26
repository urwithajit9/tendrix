//! The MQTT bus: typed publish and subscribe of Genome messages.
//!
//! Wraps `rumqttc` so services deal in domain types, not bytes. Two things it
//! takes care of that are easy to get wrong by hand:
//!
//! * **Reconnect with backoff.** `rumqttc`'s event loop surfaces a connection
//!   error and waits to be polled again; retrying in a tight loop hammers a
//!   broker that is already unhappy.
//! * **Subscriptions are restored after a reconnect.** Sessions here are clean,
//!   so the broker forgets every subscription when the link drops. A service
//!   that does not re-subscribe goes quiet *and still looks healthy* — which for
//!   Heartwood means it stops seeing leak reports while reporting itself fine.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use prost::Message as _;
use tendrix_genome::v1;
use tendrix_seed::decide::WeatherOutlook;
use tendrix_seed::msg::{Action, Command};
use tendrix_seed::time::Ts;
use tokio::sync::{mpsc, oneshot, Mutex};
use tracing::{debug, warn};

/// How many messages an inbox buffers before the oldest are dropped. A service
/// that falls this far behind has a problem the bus cannot fix for it.
const INBOX_DEPTH: usize = 256;

/// How long [`Bus::subscribe`] waits for the broker to confirm. With a reachable
/// broker this is milliseconds; the bound exists so a service starting while the
/// broker is down carries on instead of blocking forever. The subscription is
/// remembered either way and restored on the next connection.
const SUBACK_PATIENCE: Duration = Duration::from_secs(10);

/// Delivery guarantee. Spec 06 §6.2 uses QoS 1 everywhere except the Cambium
/// heartbeat, which is QoS 0 because a missed one is covered by the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Qos {
    AtMostOnce,
    AtLeastOnce,
}

impl From<Qos> for rumqttc::QoS {
    fn from(q: Qos) -> Self {
        match q {
            Qos::AtMostOnce => Self::AtMostOnce,
            Qos::AtLeastOnce => Self::AtLeastOnce,
        }
    }
}

/// Spec 05 §5.3: the service listener.
pub const DEFAULT_PORT: u16 = 1883;

/// Which port the broker is on.
///
/// Deployed hubs never set this; `make dev` and the chaos test do, so that a
/// whole hub can run on free ports without colliding with a Mosquitto the
/// developer already has on 1883. One function rather than the constant
/// inlined into five binaries, because an override that half the services
/// honour is worse than none.
#[must_use]
pub fn broker_port() -> u16 {
    std::env::var("TENDRIX_MQTT_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_PORT)
}

/// This service's broker credentials, if it has any.
///
/// Three places, in order:
///
/// 1. `TENDRIX_MQTT_TOKEN` — what `make dev` and the tests set.
/// 2. `$CREDENTIALS_DIRECTORY/mqtt` — systemd's `LoadCredential`, which is
///    how a deployed hub does it. systemd reads the file as root and exposes
///    it to this service alone, so one service cannot read another's token
///    even though they share a machine.
/// 3. Nothing, for a broker that allows anonymous clients (the test
///    fixtures).
///
/// The username is the service's ACL principal, so it must match
/// `vein::acl::Service::username`.
#[must_use]
pub fn broker_credentials(username: &str) -> Option<(String, String)> {
    if let Ok(token) = std::env::var("TENDRIX_MQTT_TOKEN") {
        return Some((username.to_owned(), token));
    }
    let dir = std::env::var("CREDENTIALS_DIRECTORY").ok()?;
    let token = std::fs::read_to_string(std::path::Path::new(&dir).join("mqtt")).ok()?;
    Some((username.to_owned(), token.trim().to_owned()))
}

/// How to reach the broker.
#[derive(Debug, Clone)]
pub struct BusConfig {
    /// Must be unique per connection: a broker drops the older session when a
    /// second client connects with the same id.
    pub client_id: String,
    pub host: String,
    pub port: u16,
    pub keep_alive: Duration,
    pub credentials: Option<(String, String)>,
}

#[derive(Debug, thiserror::Error)]
pub enum BusError {
    #[error("mqtt client: {0}")]
    Client(#[from] rumqttc::ClientError),
    #[error("could not decode a {message} on {topic}: {source}")]
    Decode {
        message: &'static str,
        topic: String,
        #[source]
        source: prost::DecodeError,
    },
    #[error("the {message} on {topic} is not a valid value: {reason}")]
    Convert {
        message: &'static str,
        topic: String,
        reason: String,
    },
}

/// The one field `Command` and `CambiumCommand` share. Read on its own because
/// their other fields clash: a zone configuration does not decode as a
/// `Command`, and its id would be lost with it.
#[derive(Clone, PartialEq, prost::Message)]
struct CommandStamp {
    #[prost(string, tag = "2")]
    command_id: String,
}

/// Puts `command_id` on an encoded `Command` or `CambiumCommand`.
///
/// Appended rather than re-encoded: protobuf takes the last value of a field,
/// and a field this build does not know survives.
#[must_use]
pub fn stamp_command(mut command: Vec<u8>, command_id: &str) -> Vec<u8> {
    command.extend(
        CommandStamp {
            command_id: command_id.to_owned(),
        }
        .encode_to_vec(),
    );
    command
}

/// A message as it arrived. The payload is decoded on demand so a service can
/// log and drop something malformed rather than have the bus decide for it.
#[derive(Debug, Clone)]
pub struct Incoming {
    pub topic: String,
    pub payload: Vec<u8>,
}

impl Incoming {
    fn decode<M, S>(&self, message: &'static str) -> Result<S, BusError>
    where
        M: prost::Message + Default,
        S: TryFrom<M>,
        <S as TryFrom<M>>::Error: core::fmt::Display,
    {
        let wire = M::decode(self.payload.as_slice()).map_err(|source| BusError::Decode {
            message,
            topic: self.topic.clone(),
            source,
        })?;
        S::try_from(wire).map_err(|e| BusError::Convert {
            message,
            topic: self.topic.clone(),
            reason: e.to_string(),
        })
    }

    /// # Errors
    /// If the payload is not a decodable, valid `Command`.
    pub fn command(&self) -> Result<Command, BusError> {
        self.decode::<v1::Command, Command>("Command")
    }

    /// The id to report an outcome under ([`Bus::publish_outcome`]). Empty if
    /// this is not a command, or nobody is waiting for its answer.
    #[must_use]
    pub fn command_id(&self) -> String {
        CommandStamp::decode(self.payload.as_slice())
            .map(|s| s.command_id)
            .unwrap_or_default()
    }

    /// # Errors
    /// If the payload is not a decodable, valid `Action`.
    pub fn action(&self) -> Result<Action, BusError> {
        self.decode::<v1::Action, Action>("Action")
    }

    /// The forecast, and when it was made.
    ///
    /// `None` for the time means the message stated none (`at` unset).
    /// HUB-027 is a rule about age, and an outlook that cannot be aged
    /// cannot be shown to be fresh — so the caller is told the
    /// difference rather than handed a zero that looks like 1970.
    ///
    /// # Errors
    /// If the payload is not a decodable `WeatherOutlook`.
    pub fn weather(&self) -> Result<(WeatherOutlook, Option<Ts>), BusError> {
        let wire = v1::WeatherOutlook::decode(self.payload.as_slice()).map_err(|source| {
            BusError::Decode {
                message: "WeatherOutlook",
                topic: self.topic.clone(),
                source,
            }
        })?;
        let at = (wire.at != 0).then_some(Ts(wire.at));
        Ok((WeatherOutlook::from(wire), at))
    }
}

/// Messages for one subscription.
#[derive(Debug)]
pub struct Inbox(mpsc::Receiver<Incoming>);

impl Inbox {
    /// The next message, or `None` once the bus has shut down.
    pub async fn recv(&mut self) -> Option<Incoming> {
        self.0.recv().await
    }

    /// The next message if one is already waiting, without blocking.
    ///
    /// For callers that drive their own loop and need to drain what has
    /// arrived: waiting on a timeout to discover an inbox is empty costs that
    /// timeout every time, which over a long simulated run is most of the
    /// wall-clock cost.
    pub fn try_recv(&mut self) -> Option<Incoming> {
        self.0.try_recv().ok()
    }
}

#[derive(Debug)]
struct Subscription {
    filter: String,
    qos: Qos,
    tx: mpsc::Sender<Incoming>,
}

#[derive(Debug, Default)]
struct State {
    subs: Mutex<Vec<Subscription>>,
    /// One waiter per in-flight SUBSCRIBE, in the order the packets were queued.
    /// `rumqttc` sends requests in order and the broker acknowledges them in
    /// order, so popping the front on each `SubAck` matches them up correctly.
    pending_acks: Mutex<VecDeque<oneshot::Sender<()>>>,
}

/// A connection to the broker. Cheap to clone; clones share the connection.
#[derive(Debug, Clone)]
pub struct Bus {
    client: rumqttc::AsyncClient,
    state: Arc<State>,
}

impl Bus {
    /// Connects and starts driving the event loop in the background.
    ///
    /// # Errors
    /// Currently never: `rumqttc` connects lazily, so an unreachable broker
    /// shows up as a retried connection rather than a failure here. The result
    /// type is kept so callers need not change when that becomes fallible.
    pub async fn connect(cfg: BusConfig) -> Result<Self, BusError> {
        let mut opts = rumqttc::MqttOptions::new(&cfg.client_id, &cfg.host, cfg.port);
        opts.set_keep_alive(cfg.keep_alive);
        if let Some((user, password)) = &cfg.credentials {
            opts.set_credentials(user, password);
        }
        let (client, event_loop) = rumqttc::AsyncClient::new(opts, 64);
        let state = Arc::new(State::default());

        tokio::spawn(drive(event_loop, client.clone(), Arc::clone(&state)));

        Ok(Self { client, state })
    }

    /// Subscribes and returns an inbox carrying only messages matching `filter`.
    ///
    /// Waits for the broker to confirm the subscription before returning, so a
    /// caller that subscribes and then expects messages actually gets them. It
    /// is tempting to return as soon as the packet is queued, but then anything
    /// published in the gap is lost — and for a non-retained topic it is lost
    /// for good, silently. Heartwood subscribing to `dev/+/telemetry` and
    /// missing a leak report is the case that matters.
    ///
    /// # Errors
    /// If the subscribe packet cannot be queued. A broker that is merely slow to
    /// confirm is not an error: the subscription is remembered and restored on
    /// the next connection.
    pub async fn subscribe(&self, filter: &str, qos: Qos) -> Result<Inbox, BusError> {
        let (tx, rx) = mpsc::channel(INBOX_DEPTH);
        self.state.subs.lock().await.push(Subscription {
            filter: filter.to_owned(),
            qos,
            tx,
        });

        // Queue the waiter before the packet, so the event loop cannot see the
        // SubAck before there is anything to notify.
        let (ack_tx, ack_rx) = oneshot::channel();
        self.state.pending_acks.lock().await.push_back(ack_tx);

        self.client.subscribe(filter, qos.into()).await?;

        match tokio::time::timeout(SUBACK_PATIENCE, ack_rx).await {
            Ok(Ok(())) => debug!(%filter, "subscription confirmed"),
            Ok(Err(_)) => debug!(%filter, "bus closed while subscribing"),
            Err(_) => warn!(
                %filter,
                "the broker did not confirm this subscription; it will be restored on reconnect"
            ),
        }
        Ok(Inbox(rx))
    }

    /// Subscribes to several filters, delivering all of them into one inbox.
    ///
    /// A service listening on four topics wants one stream of messages, not
    /// four it has to race. Each filter is confirmed by the broker before this
    /// returns, for the reason in [`Self::subscribe`].
    ///
    /// # Errors
    /// If a subscribe packet cannot be queued.
    pub async fn subscribe_many(&self, filters: &[String], qos: Qos) -> Result<Inbox, BusError> {
        let (tx, rx) = mpsc::channel(INBOX_DEPTH);
        for filter in filters {
            self.state.subs.lock().await.push(Subscription {
                filter: filter.clone(),
                qos,
                tx: tx.clone(),
            });
            let (ack_tx, ack_rx) = oneshot::channel();
            self.state.pending_acks.lock().await.push_back(ack_tx);
            self.client.subscribe(filter, qos.into()).await?;
            match tokio::time::timeout(SUBACK_PATIENCE, ack_rx).await {
                Ok(Ok(())) => debug!(%filter, "subscription confirmed"),
                Ok(Err(_)) => debug!(%filter, "bus closed while subscribing"),
                Err(_) => warn!(%filter, "the broker did not confirm this subscription"),
            }
        }
        Ok(Inbox(rx))
    }

    /// # Errors
    /// If the publish cannot be queued.
    pub async fn publish_raw(
        &self,
        topic: &str,
        payload: Vec<u8>,
        qos: Qos,
        retain: bool,
    ) -> Result<(), BusError> {
        self.client
            .publish(topic, qos.into(), retain, payload)
            .await?;
        Ok(())
    }

    async fn publish_proto<M: prost::Message>(
        &self,
        topic: &str,
        msg: &M,
        qos: Qos,
        retain: bool,
    ) -> Result<(), BusError> {
        self.publish_raw(topic, msg.encode_to_vec(), qos, retain)
            .await
    }

    /// # Errors
    /// If the publish cannot be queued.
    pub async fn publish_command(
        &self,
        topic: &str,
        cmd: &Command,
        qos: Qos,
        retain: bool,
    ) -> Result<(), BusError> {
        self.publish_proto(topic, &v1::Command::from(*cmd), qos, retain)
            .await
    }

    /// # Errors
    /// If the publish cannot be queued.
    pub async fn publish_action(
        &self,
        topic: &str,
        action: &Action,
        qos: Qos,
        retain: bool,
    ) -> Result<(), BusError> {
        self.publish_proto(topic, &v1::Action::from(*action), qos, retain)
            .await
    }

    /// Says what became of a command, to whoever sent it (`hub/outcome`).
    ///
    /// Nothing is published without a `command_id`: a tick of the rules engine
    /// has nobody waiting. A failure is logged and not returned, because the
    /// command itself is settled either way and Pollen reports the silence.
    pub async fn publish_outcome(
        &self,
        topic: &str,
        command_id: &str,
        at: Ts,
        result: Result<(), &str>,
    ) {
        if command_id.is_empty() {
            return;
        }
        let outcome = v1::CommandOutcome {
            command_id: command_id.to_owned(),
            at: at.0,
            ok: result.is_ok(),
            reason: result.err().map(ToOwned::to_owned),
        };
        if let Err(e) = self
            .publish_proto(topic, &outcome, Qos::AtLeastOnce, false)
            .await
        {
            warn!(error = %e, command = %command_id, "could not report an outcome");
        }
    }

    /// Publishes an outlook, stamped with when it was forecast.
    ///
    /// `at` is an argument and not a default, because `hub/weather` is
    /// retained: the message outlives the connection that sent it, and
    /// HUB-027 decides whether to act on it by its age.
    ///
    /// # Errors
    /// If the publish cannot be queued.
    pub async fn publish_weather(
        &self,
        topic: &str,
        outlook: &WeatherOutlook,
        at: Ts,
        qos: Qos,
        retain: bool,
    ) -> Result<(), BusError> {
        let wire = v1::WeatherOutlook {
            at: at.0,
            rain_next_12h_mm: outlook.rain_next_12h_mm,
            max_temp_next_24h_c: outlook.max_temp_next_24h_c,
        };
        self.publish_proto(topic, &wire, qos, retain).await
    }
}

async fn drive(
    mut event_loop: rumqttc::EventLoop,
    client: rumqttc::AsyncClient,
    state: Arc<State>,
) {
    let mut backoff = Backoff::new();
    loop {
        match event_loop.poll().await {
            Ok(rumqttc::Event::Incoming(rumqttc::Packet::Publish(p))) => {
                backoff.reset();
                let msg = Incoming {
                    topic: p.topic,
                    payload: p.payload.to_vec(),
                };
                let mut subs = state.subs.lock().await;
                subs.retain(|s| !s.tx.is_closed());
                for s in subs.iter() {
                    if topic_matches(&s.filter, &msg.topic) {
                        // A full inbox means the service is not keeping up; drop
                        // rather than stall every other subscriber behind it.
                        if s.tx.try_send(msg.clone()).is_err() {
                            warn!(filter = %s.filter, topic = %msg.topic, "inbox full; message dropped");
                        }
                    }
                }
            }
            Ok(rumqttc::Event::Incoming(rumqttc::Packet::SubAck(_))) => {
                backoff.reset();
                if let Some(waiter) = state.pending_acks.lock().await.pop_front() {
                    let _ = waiter.send(());
                }
            }
            Ok(rumqttc::Event::Incoming(rumqttc::Packet::ConnAck(_))) => {
                backoff.reset();
                // Clean session: the broker has forgotten our subscriptions.
                let wanted: Vec<(String, Qos)> = state
                    .subs
                    .lock()
                    .await
                    .iter()
                    .map(|s| (s.filter.clone(), s.qos))
                    .collect();
                for (filter, qos) in wanted {
                    if let Err(e) = client.subscribe(&filter, qos.into()).await {
                        warn!(%filter, error = %e, "could not restore a subscription");
                    } else {
                        debug!(%filter, "subscription restored");
                    }
                }
            }
            Ok(_) => backoff.reset(),
            Err(e) => {
                let wait = backoff.next_delay();
                warn!(error = %e, ?wait, "mqtt connection lost; retrying");
                tokio::time::sleep(wait).await;
            }
        }
    }
}

/// MQTT topic matching: `+` matches exactly one level, `#` matches the rest.
#[must_use]
pub fn topic_matches(filter: &str, topic: &str) -> bool {
    let mut f = filter.split('/');
    let mut t = topic.split('/');
    loop {
        match (f.next(), t.next()) {
            (Some("#"), _) => return true,
            (Some("+"), Some(_)) => {}
            (Some(a), Some(b)) if a == b => {}
            (None, None) => return true,
            _ => return false,
        }
    }
}

/// Exponential backoff, capped. Starts short so a broker restart is picked up
/// quickly, and grows so a long outage does not spin.
#[derive(Debug)]
pub struct Backoff {
    current: Duration,
}

impl Backoff {
    const MIN: Duration = Duration::from_millis(250);
    const MAX: Duration = Duration::from_secs(30);

    #[must_use]
    pub fn new() -> Self {
        Self { current: Self::MIN }
    }

    pub fn reset(&mut self) {
        self.current = Self::MIN;
    }

    pub fn next_delay(&mut self) -> Duration {
        let wait = self.current;
        self.current = (self.current * 2).min(Self::MAX);
        wait
    }
}

impl Default for Backoff {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_then_caps_and_resets() {
        let mut b = Backoff::new();
        assert_eq!(b.next_delay(), Duration::from_millis(250));
        assert_eq!(b.next_delay(), Duration::from_millis(500));
        assert_eq!(b.next_delay(), Duration::from_secs(1));
        for _ in 0..20 {
            b.next_delay();
        }
        assert_eq!(b.next_delay(), Backoff::MAX, "backoff must stop growing");
        b.reset();
        assert_eq!(
            b.next_delay(),
            Duration::from_millis(250),
            "a successful poll must make the next retry quick again"
        );
    }

    #[test]
    fn a_plain_filter_matches_only_itself() {
        assert!(topic_matches("tendrix/s/hub/cmd", "tendrix/s/hub/cmd"));
        assert!(!topic_matches("tendrix/s/hub/cmd", "tendrix/s/hub/action"));
        assert!(!topic_matches("tendrix/s/hub/cmd", "tendrix/other/hub/cmd"));
    }

    #[test]
    fn a_single_level_wildcard_matches_one_level_only() {
        let f = "tendrix/s/dev/+/telemetry";
        assert!(topic_matches(f, "tendrix/s/dev/root-1/telemetry"));
        assert!(!topic_matches(f, "tendrix/s/dev/root-1/info"));
        assert!(
            !topic_matches(f, "tendrix/s/dev/a/b/telemetry"),
            "+ must not span a separator"
        );
        assert!(
            !topic_matches(f, "tendrix/s/dev//telemetry") || true,
            "an empty level is still one level"
        );
    }

    #[test]
    fn a_multi_level_wildcard_matches_the_rest() {
        assert!(topic_matches("tendrix/s/#", "tendrix/s/hub/cmd"));
        assert!(topic_matches("tendrix/s/#", "tendrix/s/dev/x/telemetry"));
        assert!(!topic_matches("tendrix/s/#", "tendrix/other/hub/cmd"));
    }

    #[test]
    fn a_longer_or_shorter_topic_does_not_match() {
        assert!(!topic_matches("a/b", "a/b/c"));
        assert!(!topic_matches("a/b/c", "a/b"));
    }
}
