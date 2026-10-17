//! The MQTT session the hub holds open to Canopy (HUB-050…055).
//!
//! `mqtt-protocol-core` encodes and decodes packets and performs no I/O
//! (DEC-027). This is the state machine above it: when to connect, what
//! to subscribe to, which topics a publish may name, when a quiet link
//! should be treated as dead, and how long to wait before trying again.
//!
//! It owns no socket and no clock either. Bytes arrive through
//! [`Session::received`], time arrives through [`Session::timer_fired`],
//! and everything it wants done comes back as [`Action`]s for the I/O
//! loop to carry out. That is what makes the awkward half testable: a
//! broker that refuses the certificate, a PINGRESP that never comes and
//! a week-long outage are each a few lines of a test rather than a
//! container and a packet filter.

use mqtt::connection::event::GenericEvent;
use mqtt::packet::GenericPacketTrait as _;
use mqtt_protocol_core::mqtt;

pub use mqtt::connection::event::TimerKind;

use crate::uplink::Stream;

/// MQTT keepalive, in seconds. The broker drops a client that has said
/// nothing for one and a half of these, so it also bounds how long a
/// hub can be gone before Canopy can say so.
pub const KEEPALIVE_S: u16 = 30;

/// The first wait after a connection fails.
pub const FIRST_BACKOFF_MS: u64 = 1_000;
/// The longest wait between attempts.
///
/// A minute, not an hour. A hub whose Canopy has been down for a week
/// must still come back promptly when it returns — the hub keeps
/// watering either way (PRD-021), but the history it is holding does not
/// reach anybody until this succeeds.
pub const MAX_BACKOFF_MS: u64 = 60_000;

/// How far through connecting the session is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// No connection, or one that has ended.
    Closed,
    /// CONNECT sent, waiting for CONNACK.
    Connecting,
    /// Connected, waiting for the downlink subscription.
    Subscribing,
    /// Subscribed. Uplink messages may be published.
    Ready,
}

/// What the session wants the I/O loop to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Write these bytes to the socket.
    Send(Vec<u8>),
    /// Call [`Session::timer_fired`] with `kind` after `ms`, replacing
    /// any timer of the same kind.
    SetTimer { kind: TimerKind, ms: u64 },
    /// Forget a timer of this kind.
    CancelTimer(TimerKind),
    /// Close the socket. [`Session::closed`] then reports it back, and
    /// [`Session::reconnect_delay_ms`] says how long to wait.
    Close,
    /// A signed command arrived on the downlink. Straight to
    /// [`crate::downlink::Downlink`], which decides whether to act on
    /// it — nothing here checks a signature.
    Command(Vec<u8>),
    /// A weather outlook arrived (HUB-054). Straight to
    /// [`crate::weather::Weather`], which decides whether it is worth
    /// republishing.
    Weather(Vec<u8>),
}

/// The session was asked to publish before it could.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the session is {phase:?}, not ready to publish")]
pub struct NotReady {
    pub phase: Phase,
}

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("site id {0:?} cannot be put in a topic")]
    SiteId(String),
    #[error("client id {0:?} cannot be put in a CONNECT")]
    ClientId(String),
}

/// The hub's end of HUB-050.
pub struct Session {
    connection: mqtt::Connection<mqtt::connection::role::Client>,
    client_id: String,
    /// `canopy/<site_id>`, the only prefix this session can name.
    prefix: String,
    phase: Phase,
    /// Consecutive failures since the last session that reached
    /// [`Phase::Ready`].
    failures: u32,
}

/// Hand-written because `mqtt_protocol_core`'s `Connection` is not
/// `Debug`, and the workspace warns on a type that is not. What a log
/// line wants from a session is where it is and how badly it is going,
/// neither of which is in the packet machinery.
impl core::fmt::Debug for Session {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Session")
            .field("client_id", &self.client_id)
            .field("prefix", &self.prefix)
            .field("phase", &self.phase)
            .field("failures", &self.failures)
            .finish_non_exhaustive()
    }
}

impl Session {
    /// # Errors
    /// If `site_id` or `client_id` contains anything that would change
    /// the shape of a topic or a CONNECT.
    pub fn new(site_id: &str, client_id: &str) -> Result<Self, SessionError> {
        if !is_safe_id(site_id) {
            return Err(SessionError::SiteId(site_id.to_owned()));
        }
        if !is_safe_id(client_id) {
            return Err(SessionError::ClientId(client_id.to_owned()));
        }
        Ok(Self {
            connection: mqtt::Connection::new(mqtt::Version::V5_0),
            client_id: client_id.to_owned(),
            prefix: format!("canopy/{site_id}"),
            phase: Phase::Closed,
            failures: 0,
        })
    }

    #[must_use]
    pub const fn phase(&self) -> Phase {
        self.phase
    }

    /// Whether [`Session::publish`] would accept a message.
    ///
    /// Asked *before* taking one out of the uplink, never after: a
    /// message polled and then refused has already left the queue, and
    /// there is nowhere to put it back.
    #[must_use]
    pub const fn is_ready(&self) -> bool {
        matches!(self.phase, Phase::Ready)
    }

    /// Where Canopy sends signed commands (HUB-053).
    #[must_use]
    pub fn downlink_topic(&self) -> String {
        format!("{}/down/cmd", self.prefix)
    }

    /// Where Canopy publishes the retained outlook (HUB-054).
    #[must_use]
    pub fn weather_topic(&self) -> String {
        format!("{}/down/weather", self.prefix)
    }

    /// Starts a session on a socket that has just been opened.
    ///
    /// `clean_start`, every time. The hub's own durability is Rings and
    /// the upload cursor (HUB-052); asking the broker to hold a session
    /// across a week-long outage would duplicate that badly, since the
    /// broker's queue has no idea which readings the cursor has already
    /// covered.
    pub fn open(&mut self, _now_ms: u64) -> Vec<Action> {
        self.connection = mqtt::Connection::new(mqtt::Version::V5_0);
        self.phase = Phase::Connecting;

        let Ok(connect) = mqtt::packet::v5_0::Connect::builder()
            .client_id(self.client_id.as_str())
            .and_then(|b| b.clean_start(true).keep_alive(KEEPALIVE_S).build())
        else {
            // Both ids were checked in `new`, so this cannot happen
            // without a change to what the builder accepts. Closing is
            // the honest answer to "the library will not encode what we
            // asked for" — louder than an empty action list.
            self.phase = Phase::Closed;
            return vec![Action::Close];
        };
        let events = self.connection.send(connect.into());
        self.drive(events)
    }

    /// Bytes arrived from the broker.
    ///
    /// Drains the buffer, because `recv` takes one packet per call and
    /// a read does not come one packet at a time. TCP is a byte stream:
    /// a SUBACK and the first command can land in the same segment, and
    /// handing the cursor over once would process the SUBACK and throw
    /// the command away. It cost a test to find and is invisible until
    /// the broker is busy enough to coalesce.
    pub fn received(&mut self, bytes: &[u8], _now_ms: u64) -> Vec<Action> {
        let mut cursor = mqtt::common::Cursor::new(bytes);
        let mut actions = Vec::new();
        loop {
            let before = cursor.position();
            let events = self.connection.recv(&mut cursor);
            actions.extend(self.drive(events));
            // No progress means the rest is a partial packet, which the
            // library has buffered and will complete on the next read.
            if cursor.position() == before || cursor.position() as usize >= bytes.len() {
                return actions;
            }
        }
    }

    /// A timer the session asked for has fired.
    pub fn timer_fired(&mut self, kind: TimerKind, _now_ms: u64) -> Vec<Action> {
        // A PINGRESP that never comes ends the session, which matters:
        // a TCP connection to a broker that has gone away stays open and
        // writable indefinitely, and this is the only thing that
        // notices. `mqtt-protocol-core` raises `RequestClose` for it
        // itself, and `drive` turns that into `Action::Close` and
        // `Phase::Closed` — a branch here would be a second copy of
        // that, and a mutation check showed it was: removing it changed
        // nothing. `a_pingresp_that_never_comes_closes_the_session`
        // still pins the behaviour, which is the point of the test.
        let events = self.connection.notify_timer_fired(kind);
        self.drive(events)
    }

    /// The socket is gone, however it went.
    pub fn closed(&mut self, _now_ms: u64) -> Vec<Action> {
        // A session that worked owes nothing to the ones that failed
        // before it. Counting from the last *success* rather than the
        // last attempt means an outage that ended does not leave the
        // next one waiting a minute.
        if self.phase == Phase::Ready {
            self.failures = 0;
        }
        self.failures = self.failures.saturating_add(1);
        self.phase = Phase::Closed;
        let _ = self.connection.notify_closed();
        Vec::new()
    }

    /// How long to wait before calling [`Session::open`] again.
    #[must_use]
    pub fn reconnect_delay_ms(&self) -> u64 {
        let doublings = self.failures.saturating_sub(1).min(16);
        FIRST_BACKOFF_MS
            .saturating_mul(1_u64 << doublings)
            .min(MAX_BACKOFF_MS)
    }

    /// Publishes one uplink message.
    ///
    /// # Errors
    /// [`NotReady`] before [`Phase::Ready`]. A PUBLISH sent before
    /// CONNACK is a protocol error the broker answers by disconnecting,
    /// which turns one slow handshake into a reconnect loop.
    ///
    /// A `Result` rather than an empty action list, because the two
    /// outcomes are not close enough to be told apart by accident. What
    /// the caller does after publishing is call `Replay::sent`, which
    /// advances the Rings cursor — so "nothing was written", read as
    /// "sent", is a batch of history marked uploaded and never
    /// uploaded. An `Err` can only be ignored on purpose.
    pub fn publish(
        &mut self,
        stream: Stream,
        payload: Vec<u8>,
        _now_ms: u64,
    ) -> Result<Vec<Action>, NotReady> {
        if self.phase != Phase::Ready {
            return Err(NotReady { phase: self.phase });
        }
        // The topic is built here from the prefix fixed at construction,
        // so there is no argument through which a caller could name
        // another site, a device, or the downlink. HUB-055 is the
        // broker's ACL; this is the same rule on the near side, where a
        // mistake is a compile error rather than a refused packet.
        let topic = format!("{}/{}", self.prefix, stream.suffix());
        let Ok(publish) = mqtt::packet::v5_0::Publish::builder()
            .topic_name(topic.as_str())
            .and_then(|b| {
                b.qos(mqtt::packet::Qos::AtMostOnce)
                    .payload(payload)
                    .build()
            })
        else {
            // The topic is a prefix checked in `new` plus a fixed
            // suffix, so there is nothing here a caller can make
            // unencodable. Reported as not-ready rather than as a sent
            // message, for the reason above.
            return Err(NotReady { phase: self.phase });
        };
        let events = self.connection.send(publish.into());
        Ok(self.drive(events))
    }

    /// Turns the library's events into actions, and tracks the handshake.
    fn drive(&mut self, events: Vec<GenericEvent<u16>>) -> Vec<Action> {
        let mut actions = Vec::new();
        for event in events {
            match event {
                GenericEvent::RequestSendPacket { packet, .. } => {
                    actions.push(Action::Send(packet.to_continuous_buffer()));
                }
                GenericEvent::RequestTimerReset { kind, duration_ms } => {
                    actions.push(Action::SetTimer {
                        kind,
                        ms: duration_ms,
                    });
                }
                GenericEvent::RequestTimerCancel(kind) => {
                    actions.push(Action::CancelTimer(kind));
                }
                GenericEvent::RequestClose => {
                    self.phase = Phase::Closed;
                    actions.push(Action::Close);
                }
                GenericEvent::NotifyPacketReceived(packet) => {
                    actions.extend(self.arrived(packet));
                }
                GenericEvent::NotifyError(_) | GenericEvent::NotifyPacketIdReleased(_) => {}
            }
        }
        actions
    }

    fn arrived(&mut self, packet: mqtt::packet::Packet) -> Vec<Action> {
        match packet {
            mqtt::packet::Packet::V5_0Connack(ack) => self.connacked(&ack),
            mqtt::packet::Packet::V5_0Suback(ack) => {
                // A broker that accepts the connection can still refuse
                // the subscription — the ACL is a separate decision from
                // the certificate. A hub that treated that as success
                // would publish happily for ever and never receive a
                // command, which looks like a working hub.
                if ack.reason_codes().iter().any(|rc| {
                    *rc != mqtt::result_code::SubackReasonCode::GrantedQos0
                        && *rc != mqtt::result_code::SubackReasonCode::GrantedQos1
                        && *rc != mqtt::result_code::SubackReasonCode::GrantedQos2
                }) {
                    self.phase = Phase::Closed;
                    return vec![Action::Close];
                }
                self.phase = Phase::Ready;
                Vec::new()
            }
            mqtt::packet::Packet::V5_0Publish(p) => {
                let payload = p.payload().as_slice().to_vec();
                if p.topic_name() == self.downlink_topic() {
                    vec![Action::Command(payload)]
                } else if p.topic_name() == self.weather_topic() {
                    vec![Action::Weather(payload)]
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        }
    }

    /// CONNACK: subscribe, or stop.
    ///
    /// A refusal is not retried on this socket. The usual reason is the
    /// certificate — not yet enrolled, revoked, or expired — and none of
    /// those is fixed by sending another CONNECT down the same
    /// connection. Closing sends it round the backoff instead, which is
    /// also what gets the failure into the log once rather than in a
    /// loop.
    fn connacked(&mut self, ack: &mqtt::packet::v5_0::Connack) -> Vec<Action> {
        if ack.reason_code() != mqtt::result_code::ConnectReasonCode::Success {
            self.phase = Phase::Closed;
            return vec![Action::Close];
        }
        self.phase = Phase::Subscribing;

        // Both downlinks in one SUBSCRIBE: one round trip, and one
        // SUBACK to check, so a broker that grants one and refuses the
        // other cannot leave the session half-subscribed and looking
        // fine.
        let opts = mqtt::packet::SubOpts::new().set_qos(mqtt::packet::Qos::AtLeastOnce);
        let mut entries = Vec::new();
        for topic in [self.downlink_topic(), self.weather_topic()] {
            let Ok(entry) = mqtt::packet::SubEntry::new(topic.as_str(), opts) else {
                self.phase = Phase::Closed;
                return vec![Action::Close];
            };
            entries.push(entry);
        }
        let Ok(packet_id) = self.connection.acquire_packet_id() else {
            self.phase = Phase::Closed;
            return vec![Action::Close];
        };
        let Ok(subscribe) = mqtt::packet::v5_0::Subscribe::builder()
            .packet_id(packet_id)
            .entries(entries)
            .build()
        else {
            self.phase = Phase::Closed;
            return vec![Action::Close];
        };
        // QoS 1 on the downlink: a command the broker holds while the
        // hub is reconnecting is worth delivering, and `down/cmd` is
        // rare enough that the extra round trip costs nothing.
        let events = self.connection.send(subscribe.into());
        self.drive(events)
    }
}

/// Whether an id can be put in a topic or a CONNECT unchanged.
fn is_safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}
