//! The loop that joins the session to a socket (HUB-050…055).
//!
//! Everything else in Pollen decides and this one acts. It reads bytes
//! and hands them to [`Session`], carries out the [`Action`]s that come
//! back, asks [`Uplink`] what to publish, tops up the backlog from Rings
//! and confirms what reaches the wire.
//!
//! Generic over the stream, so the same code runs on the `tokio-rustls`
//! connection a hub uses and on an in-memory duplex a test uses. That is
//! the last piece of DEC-027's bargain: having written the session state
//! machine ourselves, nothing here needs a broker to exercise.

use std::collections::VecDeque;

use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};
use tokio::time::{Duration, Instant};

use tendrix_rings::{Rings, RingsError};

use crate::replay::Replay;
use crate::session::{Action, Session, SessionError, TimerKind};
use crate::uplink::Uplink;
use crate::weather::{self, Weather};

/// Which Rings stream the uplink drains.
const STREAM: &str = "canopy";

/// How long to wait for bytes before looking at the clock again.
///
/// The uplink's own deadlines — a batch's sixty seconds, the pacer's
/// twenty milliseconds — are checked between reads, so this bounds how
/// late a publish can be when the broker is silent.
const TICK: Duration = Duration::from_millis(20);

/// Why the loop ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The broker went away. The caller waits
    /// [`Link::reconnect_delay`] and calls [`Link::run`] again.
    Disconnected,
    /// The session asked to stop: a refused certificate, a refused
    /// subscription. Waiting and retrying is still right — the
    /// certificate may be renewed — but the cause is worth logging
    /// differently from a dropped socket.
    Refused,
}

#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    #[error(transparent)]
    Session(#[from] SessionError),
    #[error("the hub's history: {0}")]
    Rings(#[from] RingsError),
}

/// One hub's connection to Canopy.
#[derive(Debug)]
pub struct Link {
    session: Session,
    replay: Replay,
    /// Signed commands that arrived, oldest first, for
    /// [`crate::downlink::Downlink`] to rule on. Nothing here looks
    /// inside them.
    commands: VecDeque<Vec<u8>>,
    /// Timers the session asked for since they were last armed. The
    /// session names a delay; turning that into an instant is this
    /// side's job, because the session has no clock.
    pending_timers: PendingTimers,
    /// HUB-054. Holds what Canopy last said about the weather and
    /// decides what is worth passing on.
    weather: Weather,
    /// Outlooks to republish on `hub/weather`, retained, oldest first.
    /// Taken by the service that owns the local broker connection —
    /// this one only has Canopy's.
    outlooks: VecDeque<Vec<u8>>,
}

impl Link {
    /// # Errors
    /// If the site or client id cannot go in a topic or a CONNECT.
    pub fn new(site_id: &str, client_id: &str) -> Result<Self, LinkError> {
        Ok(Self {
            session: Session::new(site_id, client_id)?,
            replay: Replay::new(STREAM),
            commands: VecDeque::new(),
            pending_timers: Vec::new(),
            weather: Weather::default(),
            outlooks: VecDeque::new(),
        })
    }

    /// Commands received since the last [`Link::take_commands`].
    #[must_use]
    pub fn commands(&self) -> Vec<Vec<u8>> {
        self.commands.iter().cloned().collect()
    }

    /// Takes the commands received so far.
    pub fn take_commands(&mut self) -> Vec<Vec<u8>> {
        self.commands.drain(..).collect()
    }

    /// Takes the outlooks to publish on [`weather::LOCAL_TOPIC`],
    /// retained (HUB-054).
    ///
    /// Handed over rather than published here: `hub/weather` is on the
    /// hub's own broker and this type holds the connection to Canopy's.
    pub fn take_outlooks(&mut self) -> Vec<Vec<u8>> {
        self.outlooks.drain(..).collect()
    }

    /// What Canopy last said about the weather, if anything.
    #[must_use]
    pub fn outlook(&self) -> Option<weather::Outlook> {
        self.weather.latest()
    }

    /// How long to wait before calling [`Link::run`] again.
    #[must_use]
    pub fn reconnect_delay(&self) -> Duration {
        Duration::from_millis(self.session.reconnect_delay_ms())
    }

    /// Runs one connection to exhaustion.
    ///
    /// Returns when the broker goes away or the session gives up. The
    /// caller reconnects; this does not, so that the socket and its TLS
    /// belong to whoever made them.
    ///
    /// # Errors
    /// If Rings cannot be read or its cursor written. A broker that
    /// hangs up is an [`Outcome`], not an error — it is the normal way a
    /// hub's day goes.
    pub async fn run<S>(
        &mut self,
        mut stream: S,
        rings: &Rings,
        up: &mut Uplink,
    ) -> Result<Outcome, LinkError>
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        let started = Instant::now();
        let now = || u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

        let mut outcome = Outcome::Disconnected;
        let actions = self.session.open(now());
        if !self
            .carry_out(actions, &mut stream, rings, &mut outcome)
            .await?
        {
            return self.ended(rings, outcome);
        }

        let mut deadlines = Timers::default();
        let mut buf = vec![0u8; 8 * 1024];
        loop {
            // Anything the uplink will give up now, paced by its own
            // clock rather than by how often the broker speaks.
            if !self
                .pump(up, rings, &mut stream, &mut outcome, now())
                .await?
            {
                break;
            }
            self.replay.top_up(rings, up).await?;

            match tokio::time::timeout(TICK, stream.read(&mut buf)).await {
                // A clean end: the broker closed the connection.
                Ok(Ok(0)) => break,
                Ok(Ok(n)) => {
                    let Some(bytes) = buf.get(..n) else { break };
                    let actions = self.session.received(bytes, now());
                    if !self
                        .carry_out(actions, &mut stream, rings, &mut outcome)
                        .await?
                    {
                        break;
                    }
                }
                Ok(Err(_)) => break,
                // Nothing to read. Fire whatever is due and go round.
                Err(_) => {
                    for kind in deadlines.due(Instant::now()) {
                        let actions = self.session.timer_fired(kind, now());
                        if !self
                            .carry_out(actions, &mut stream, rings, &mut outcome)
                            .await?
                        {
                            return self.ended(rings, outcome);
                        }
                    }
                }
            }
            deadlines.absorb(&mut self.pending_timers);
        }
        self.ended(rings, outcome)
    }

    fn ended(&mut self, _rings: &Rings, outcome: Outcome) -> Result<Outcome, LinkError> {
        // Batches handed to a session that no longer exists will never
        // be confirmed. Rings still has them — the cursor never moved —
        // so putting them back is the whole of the recovery.
        self.replay.connection_lost();
        self.session.closed(0);
        Ok(outcome)
    }

    /// Publishes whatever the uplink is willing to part with.
    ///
    /// Returns false when the connection is finished.
    async fn pump<S>(
        &mut self,
        up: &mut Uplink,
        rings: &Rings,
        stream: &mut S,
        outcome: &mut Outcome,
        now_ms: u64,
    ) -> Result<bool, LinkError>
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        // Asked before anything is polled, not after. `Uplink::poll`
        // hands the message over and forgets it, so a message taken out
        // and then refused by the session is simply gone — the first
        // version did exactly that during the gap between SUBSCRIBE and
        // SUBACK, and the link sat there for ever: the batch lost, the
        // cursor correctly unmoved, and `Replay` still waiting on a
        // confirmation for a mark nothing would ever send. Rings kept
        // the readings, which is the only reason it was a stall and not
        // a loss.
        if !self.session.is_ready() {
            return Ok(true);
        }
        // One clock for the whole link, passed in. The first version
        // started a fresh `Instant` here, so `now_ms` was near zero on
        // every call: the uplink's pacer set its next slot twenty
        // milliseconds after an instant that never arrived, and nothing
        // was ever published. A paced component given a clock that does
        // not advance simply stops, silently.
        loop {
            let Some(message) = up.poll(now_ms) else {
                return Ok(true);
            };
            let actions = match self
                .session
                .publish(message.stream, message.payload, now_ms)
            {
                Ok(actions) => actions,
                // Unreachable while the check above holds, and still
                // handled: the alternative is a `expect` on a path that
                // silently drops a batch of history if it is ever wrong.
                Err(_) => return Ok(true),
            };
            if !self.carry_out(actions, stream, rings, outcome).await? {
                return Ok(false);
            }
            // Written to the socket. At QoS 0 that is as confirmed as
            // this gets, so the cursor may move.
            self.replay.sent(rings, message.mark).await?;
        }
    }

    /// Returns false when the connection is finished.
    async fn carry_out<S>(
        &mut self,
        actions: Vec<Action>,
        stream: &mut S,
        _rings: &Rings,
        outcome: &mut Outcome,
    ) -> Result<bool, LinkError>
    where
        S: AsyncRead + AsyncWrite + Unpin,
    {
        for action in actions {
            match action {
                Action::Send(bytes) => {
                    if stream.write_all(&bytes).await.is_err() || stream.flush().await.is_err() {
                        return Ok(false);
                    }
                }
                Action::SetTimer { kind, ms } => {
                    self.pending_timers.push((kind, ms));
                }
                Action::CancelTimer(kind) => {
                    self.pending_timers.push((kind, u64::MAX));
                }
                Action::Close => {
                    *outcome = Outcome::Refused;
                    return Ok(false);
                }
                Action::Command(bytes) => self.commands.push_back(bytes),
                Action::Weather(bytes) => {
                    // The clock here is Unix seconds, which the outlook
                    // is stamped in — not the link's own milliseconds.
                    let now_s = unix_now_s();
                    match self.weather.accept(&bytes, now_s) {
                        Ok(republish) => self.outlooks.push_back(republish),
                        Err(reason) => {
                            tracing::debug!(
                                reason = reason.name(),
                                "the outlook from Canopy was not passed on"
                            );
                        }
                    }
                }
            }
        }
        Ok(true)
    }
}

/// The wall clock, in Unix seconds, for the one thing that needs it.
///
/// Everything else in Pollen takes `now` as a parameter, which is what
/// makes it testable. The outlook cannot: it is stamped in Unix seconds
/// by another machine, and comparing that to a duration since this
/// process started would be meaningless. The comparison itself lives in
/// `weather`, where a test can supply any clock it likes.
fn unix_now_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Timers the session has asked for, waiting to be armed.
type PendingTimers = Vec<(TimerKind, u64)>;

/// When each kind of timer is next due.
#[derive(Debug, Default)]
struct Timers {
    pingreq_send: Option<Instant>,
    pingreq_recv: Option<Instant>,
    pingresp_recv: Option<Instant>,
}

impl Timers {
    fn slot(&mut self, kind: TimerKind) -> &mut Option<Instant> {
        match kind {
            TimerKind::PingreqSend => &mut self.pingreq_send,
            TimerKind::PingreqRecv => &mut self.pingreq_recv,
            TimerKind::PingrespRecv => &mut self.pingresp_recv,
        }
    }

    fn absorb(&mut self, pending: &mut PendingTimers) {
        for (kind, ms) in pending.drain(..) {
            *self.slot(kind) = if ms == u64::MAX {
                None
            } else {
                Some(Instant::now() + Duration::from_millis(ms))
            };
        }
    }

    /// The kinds whose moment has come, disarming each as it is reported
    /// so one deadline cannot fire twice.
    fn due(&mut self, now: Instant) -> Vec<TimerKind> {
        let mut fired = Vec::new();
        for kind in [
            TimerKind::PingreqSend,
            TimerKind::PingreqRecv,
            TimerKind::PingrespRecv,
        ] {
            let slot = self.slot(kind);
            if slot.is_some_and(|at| at <= now) {
                *slot = None;
                fired.push(kind);
            }
        }
        fired
    }
}
