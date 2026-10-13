//! Getting a request onto the bus, and finding out what became of it.
//!
//! hub-api never actuates. A "water now" becomes a `CambiumCommand` on
//! `hub/cambium/cmd`, which Cambium turns into an `OpenValve` for Heartwood,
//! which applies every limit to a person exactly as it does to automation
//! (SAF-033, HUB-055). The ACL enforces that too — `Service::HubApi` may write
//! those two topics and nothing else (`vein::acl`) — so a bug here is caught by
//! the broker rather than opening a valve.
//!
//! The outbox is a channel rather than the `Bus` itself so the router is
//! testable without a broker: the tests hold the receiving end and read what
//! would have been published.

use std::collections::{BTreeMap, VecDeque};

use tendrix_seed::ValveId;
use tokio::sync::mpsc;

use crate::dto::{CommandResult, CommandStatus};

/// One message on its way to the broker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Publish {
    pub topic: String,
    pub payload: Vec<u8>,
}

/// The sending half. Cloneable, so every handler can publish.
#[derive(Debug, Clone)]
pub struct Outbox(mpsc::UnboundedSender<Publish>);

/// The receiving half: the service task that owns the `Bus`, or a test.
#[derive(Debug)]
pub struct OutboxRx(mpsc::UnboundedReceiver<Publish>);

impl Outbox {
    #[must_use]
    pub fn new() -> (Self, OutboxRx) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self(tx), OutboxRx(rx))
    }

    /// Queues a message.
    ///
    /// Unbounded, and deliberately: back-pressure here would mean a slow broker
    /// stalling the HTTP handler that is telling someone their valve is opening.
    /// The queue only ever holds commands a person typed, so it cannot run away.
    pub fn send(&self, topic: String, payload: Vec<u8>) {
        if self.0.send(Publish { topic, payload }).is_err() {
            // The forwarder is gone, which means the process is shutting down.
            tracing::warn!("the bus forwarder has stopped; a command was dropped");
        }
    }
}

impl OutboxRx {
    pub async fn recv(&mut self) -> Option<Publish> {
        self.0.recv().await
    }

    /// Whatever is queued right now, without waiting.
    pub fn drain(&mut self) -> Vec<Publish> {
        let mut out = Vec::new();
        while let Ok(p) = self.0.try_recv() {
            out.push(p);
        }
        out
    }
}

/// How many command outcomes are remembered. A person issues a handful a day;
/// a thousand covers any plausible look-up and bounds the memory a hostile
/// paired client could make the hub use.
pub const MAX_COMMANDS: usize = 1000;

#[derive(Debug, Clone)]
struct Pending {
    result: CommandResult,
    /// Set for commands that should resolve when this valve moves.
    valve: Option<ValveId>,
}

/// `GET /commands/{id}` (CLD-031): what happened to a command that was accepted.
#[derive(Debug, Default)]
pub struct CommandLog {
    by_id: BTreeMap<String, Pending>,
    order: VecDeque<String>,
}

impl CommandLog {
    /// Records an accepted command and returns its id.
    pub fn accept(&mut self, at: u64, kind: &str, valve: Option<ValveId>) -> String {
        let id = crate::auth::Tokens::generate();
        let result = CommandResult {
            command_id: id.clone(),
            at,
            kind: kind.to_owned(),
            status: CommandStatus::Pending,
            detail: None,
        };
        self.by_id.insert(id.clone(), Pending { result, valve });
        self.order.push_back(id.clone());
        while self.order.len() > MAX_COMMANDS {
            if let Some(old) = self.order.pop_front() {
                self.by_id.remove(&old);
            }
        }
        id
    }

    #[must_use]
    pub fn get(&self, id: &str) -> Option<CommandResult> {
        self.by_id.get(id).map(|p| p.result.clone())
    }

    /// Resolves the oldest pending command for this valve.
    ///
    /// Heartwood's `Action`s carry no command id — they are statements about
    /// the garden, not replies — so a valve moving is matched to the oldest
    /// pending request for it. With at most a handful of manual commands in
    /// flight that is unambiguous, and being wrong only mislabels a look-up;
    /// nothing acts on it.
    pub fn resolve(&mut self, valve: ValveId, status: CommandStatus, detail: Option<String>) {
        for id in &self.order {
            let Some(p) = self.by_id.get_mut(id) else {
                continue;
            };
            if p.valve == Some(valve) && p.result.status == CommandStatus::Pending {
                p.result.status = status;
                p.result.detail = detail;
                return;
            }
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }
}
