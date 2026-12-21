//! What the hub sends upward, and how fast (HUB-051, HUB-052).
//!
//! Two requirements that only make sense together. HUB-051 says telemetry
//! travels in batches — at most two hundred readings, at most sixty
//! seconds of waiting — while actions, alarms and notifications go the
//! moment they happen. HUB-052 says that after an outage the backlog is
//! replayed oldest first, no faster than fifty messages a second.
//!
//! A hub coming back after a day offline is where the two meet: a
//! thousand batches queued behind a pacer, with an alarm that must not
//! wait behind them.
//!
//! Pure, like [`crate::downlink`]: readings and a clock reading in,
//! "publish this now" or "nothing until then" out. No broker, no timer of
//! its own. That is what makes the twenty-four-hour replay a test that
//! runs in milliseconds rather than a day.

use std::collections::{BTreeMap, VecDeque};

use prost::Message as _;
use tendrix_genome::v1 as pb;

/// HUB-051's batch limits: whichever comes first.
pub const MAX_READINGS: usize = 200;
/// Sixty seconds, in milliseconds.
pub const MAX_BATCH_MS: u64 = 60_000;

/// HUB-052's ceiling, in messages per second. A *message*, not a reading:
/// a full batch of two hundred readings costs one.
pub const MAX_MSG_PER_S: u64 = 50;

/// The smallest gap between two messages that keeps HUB-052. Rounded
/// up, so a rate that does not divide a second still cannot exceed it.
const MIN_GAP_MS: u64 = 1_000_u64.div_ceil(MAX_MSG_PER_S);

/// Which `canopy/<site>/up/…` topic a message belongs on (spec 06 §6.7).
///
/// The site prefix is the session's business, not this module's: what is
/// decided here is *what kind of thing* is going out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Telemetry,
    Event,
    State,
}

impl Stream {
    /// The topic suffix under `canopy/<site_id>/`.
    #[must_use]
    pub const fn suffix(self) -> &'static str {
        match self {
            Stream::Telemetry => "up/telemetry",
            Stream::Event => "up/event",
            Stream::State => "up/state",
        }
    }
}

/// One message to put on the wire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing {
    pub stream: Stream,
    pub payload: Vec<u8>,
    /// What the submitter attached, returned untouched once this message
    /// is handed out.
    ///
    /// Opaque on purpose: it is how the replay knows which Rings cursor a
    /// batch corresponds to, without this module learning what Rings is.
    /// Live telemetry and events carry `None`.
    pub mark: Option<u64>,
}

/// HUB-052's rate limit, as a minimum gap between messages.
///
/// A token bucket was the first attempt, and the replay test refused it.
/// A full bucket lets fifty go at once; fifty at the end of one second
/// and the steady fifty of the next put eighty-seven inside a sliding
/// second, and there is no reading of "fifty messages a second" under
/// which eighty-seven is fifty. A fixed gap cannot burst.
///
/// It costs nothing in the case a bucket was meant to help: a hub with
/// nothing queued has no recent send, so its first alarm still goes the
/// instant it arrives. Only back-to-back traffic waits.
#[derive(Debug)]
struct Pace {
    /// The earliest the next message may go; `None` before the first.
    next_ms: Option<u64>,
}

impl Pace {
    const fn new() -> Self {
        Self { next_ms: None }
    }

    /// Claims the next slot, if it has come round.
    fn take(&mut self, now_ms: u64) -> bool {
        if self.ready_at(now_ms) > now_ms {
            return false;
        }
        self.next_ms = Some(now_ms.saturating_add(MIN_GAP_MS));
        true
    }

    /// The earliest instant [`Pace::take`] would succeed.
    fn ready_at(&self, now_ms: u64) -> u64 {
        match self.next_ms {
            Some(at) => at.max(now_ms),
            None => now_ms,
        }
    }
}

/// The hub's outbound queue.
#[derive(Debug)]
pub struct Uplink {
    /// The batch still being filled, oldest reading first.
    open: Vec<pb::Telemetry>,
    /// When the open batch's first reading arrived; `None` when empty.
    opened_ms: Option<u64>,
    /// Batches a limit has closed, waiting on the pacer, oldest first,
    /// each with the mark its submitter attached.
    closed: VecDeque<(pb::TelemetryBatch, Option<u64>)>,
    /// Actions, alarms, notifications and command outcomes, oldest first.
    events: VecDeque<pb::CloudEvent>,
    /// The newest state of each zone not sent yet, by zone id.
    states: BTreeMap<u32, pb::ZoneState>,
    pace: Pace,
}

impl Uplink {
    #[must_use]
    pub fn new() -> Self {
        Self {
            open: Vec::new(),
            opened_ms: None,
            closed: VecDeque::new(),
            events: VecDeque::new(),
            states: BTreeMap::new(),
            pace: Pace::new(),
        }
    }

    /// A reading joins the open batch (HUB-051).
    ///
    /// `now_ms` is when it was *offered*, not when it was measured. During
    /// a replay the readings are a day old and the batch still closes on
    /// count, which is the point: the sixty seconds is a bound on how long
    /// a reading waits in memory, not on how old it may be.
    pub fn telemetry(&mut self, item: pb::Telemetry, now_ms: u64) {
        if self.open.is_empty() {
            self.opened_ms = Some(now_ms);
        }
        self.open.push(item);
        if self.open.len() >= MAX_READINGS {
            self.close();
        }
    }

    /// An action, alarm or notification. These do not wait for a batch
    /// (HUB-051) and they do not wait behind one either — see
    /// [`Uplink::poll`].
    pub fn event(&mut self, event: pb::CloudEvent) {
        self.events.push_back(event);
    }

    /// What a zone is doing now. Replaces a state of the same zone that is
    /// still waiting: an old one is not history, only wrong.
    pub fn state(&mut self, state: pb::ZoneState) {
        if let Some(zone) = state.zone {
            self.states.insert(zone.value, state);
        }
    }

    /// Queues a batch that is already complete, with a `mark` returned
    /// on the [`Outgoing`] it becomes.
    ///
    /// For the replay, where Rings has already done the batching: its
    /// `LIMIT` is the batch size and its cursor is the mark. The open
    /// batch of live readings is untouched and keeps its own place in
    /// the queue, so a replay in progress does not reorder what the hub
    /// is measuring right now.
    pub fn batch(&mut self, items: Vec<pb::Telemetry>, mark: Option<u64>) {
        if items.is_empty() {
            return;
        }
        self.closed.push_back((pb::TelemetryBatch { items }, mark));
    }

    /// Forgets every queued batch that carries a mark.
    ///
    /// For a dropped connection. A marked batch came from the replay,
    /// so Rings still has every reading in it — the cursor only moves
    /// on a confirmed publish — and the next `top_up` will read them
    /// again. Keeping both copies would send each reading twice.
    ///
    /// Events and live batches are untouched: nothing else holds them.
    pub fn forget_replayed(&mut self) {
        self.closed.retain(|(_, mark)| mark.is_none());
    }

    /// Closes the open batch whatever its size.
    ///
    /// For the end of a replay and for a clean disconnect: without it the
    /// last few readings of a backlog would sit in memory until either the
    /// next reading or the next minute, and a hub that is shutting down
    /// has neither.
    pub fn flush(&mut self) {
        self.close();
    }

    /// The next message, if one is waiting and HUB-052 allows it now.
    ///
    /// Events first. A hub replaying a day of telemetry has hundreds of
    /// batches queued; an alarm raised while that is draining would be
    /// twenty minutes late if it took its turn. Events are rare — a
    /// handful an hour against tens of thousands of readings — so the
    /// telemetry they step in front of loses nothing measurable.
    pub fn poll(&mut self, now_ms: u64) -> Option<Outgoing> {
        if self.batch_is_due(now_ms) {
            self.close();
        }
        let next = if !self.events.is_empty() {
            Stream::Event
        } else if !self.states.is_empty() {
            Stream::State
        } else if !self.closed.is_empty() {
            Stream::Telemetry
        } else {
            return None;
        };
        if !self.pace.take(now_ms) {
            return None;
        }
        match next {
            Stream::Event => self.events.pop_front().map(|event| Outgoing {
                stream: Stream::Event,
                payload: event.encode_to_vec(),
                mark: None,
            }),
            Stream::State => self.states.pop_first().map(|(_, state)| Outgoing {
                stream: Stream::State,
                payload: state.encode_to_vec(),
                mark: None,
            }),
            Stream::Telemetry => self.closed.pop_front().map(|(batch, mark)| Outgoing {
                stream: Stream::Telemetry,
                payload: batch.encode_to_vec(),
                mark,
            }),
        }
    }

    /// When [`Uplink::poll`] could next produce something; `None` when
    /// nothing at all is waiting and the caller can sleep until woken.
    #[must_use]
    pub fn wake_at(&self, now_ms: u64) -> Option<u64> {
        let paced = self.pace.ready_at(now_ms);
        if !self.events.is_empty() || !self.states.is_empty() || !self.closed.is_empty() {
            return Some(paced);
        }
        // Only a part-filled batch left. It is not sendable until its
        // sixty seconds are up, and the pacer still applies after that.
        let deadline = self.opened_ms?.saturating_add(MAX_BATCH_MS);
        Some(deadline.max(paced))
    }

    /// Readings and messages held, for `trowel status` and a metric.
    #[must_use]
    pub fn pending(&self) -> Pending {
        Pending {
            open_readings: self.open.len(),
            closed_batches: self.closed.len(),
            events: self.events.len(),
            states: self.states.len(),
        }
    }

    fn batch_is_due(&self, now_ms: u64) -> bool {
        match self.opened_ms {
            Some(at) => now_ms.saturating_sub(at) >= MAX_BATCH_MS,
            None => false,
        }
    }

    fn close(&mut self) {
        if self.open.is_empty() {
            return;
        }
        self.closed.push_back((
            pb::TelemetryBatch {
                items: std::mem::take(&mut self.open),
            },
            None,
        ));
        self.opened_ms = None;
    }
}

impl Default for Uplink {
    fn default() -> Self {
        Self::new()
    }
}

/// What [`Uplink::pending`] reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pending {
    pub open_readings: usize,
    pub closed_batches: usize,
    pub events: usize,
    pub states: usize,
}

impl Pending {
    /// Nothing held at all.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.open_readings == 0 && self.closed_batches == 0 && self.events == 0 && self.states == 0
    }
}
