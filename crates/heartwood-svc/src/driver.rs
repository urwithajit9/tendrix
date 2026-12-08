//! Driving Stems with leased valve commands (HUB-005…007, PRO-020…023).
//!
//! The lease is the point. A Stem opens an output only on a command carrying
//! `lease_s`, and closes it when the lease expires unless renewed (FW-050). So
//! the worst a crashed hub can do is leave water running for the remainder of
//! one lease — 90 seconds — rather than until someone notices. Heartwood's
//! limits protect against bad decisions; the lease protects against Heartwood
//! not being there at all.
//!
//! This module is pure: [`StemDriver::poll`] returns the commands to send and
//! the events to feed back, and the service does the I/O. Lease timing, retry
//! counting and sequence numbering are therefore testable at any speed without
//! a broker or a device.

use std::collections::BTreeMap;

use tendrix_genome::v1;
use tendrix_heartwood::Event;
use tendrix_hub_common::config::{HeartwoodSetup, OutputRef};
use tendrix_seed::msg::Action;
use tendrix_seed::time::{Secs, Ts};
use tendrix_seed::ValveId;

/// How long a Stem holds an output open without hearing from us (HUB-005).
/// FW-050 caps this at 120 s.
pub const LEASE_S: Secs = 90;
/// How often an open output is renewed (HUB-005). Three renewals fit in one
/// lease, so two may be lost before the Stem closes the valve (PRO-023).
pub const RENEW_EVERY_S: Secs = 30;
/// How long to wait for a `ValveAck` before retrying (HUB-007). PRO-022 asks
/// the Stem to answer within 500 ms.
pub const ACK_TIMEOUT_S: Secs = 3;
/// Retries after the first attempt, then the Stem is declared unreachable
/// (HUB-007).
pub const ACK_RETRIES: u8 = 2;

/// A command, and the Stem to send it to. The caller publishes it on
/// `dev/<stem>/cmd` — the topic only Heartwood may write (PRO-030).
#[derive(Debug, Clone, PartialEq)]
pub struct Outgoing {
    pub stem: String,
    pub command: v1::ValveCommand,
}

/// What an output is being driven for, so an expiring ACK can be reported
/// against the right valve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Driving {
    Valve(ValveId),
    /// The master valve or pump (HUB-006). It has no `ValveId`, and a silent
    /// Stem here is reported against every valve that Stem carries.
    Supply,
}

#[derive(Debug, Clone)]
struct Held {
    stem: String,
    output: u32,
    /// When the lease was last renewed, so `poll` knows when the next is due.
    renewed_at: Ts,
}

#[derive(Debug, Clone)]
struct Pending {
    stem: String,
    seq: u64,
    output: u32,
    open: bool,
    driving: Driving,
    sent_at: Ts,
    attempts: u8,
}

/// Translates Heartwood's actions into leased Stem commands.
#[derive(Debug, Clone)]
pub struct StemDriver {
    wiring: BTreeMap<ValveId, OutputRef>,
    supply: Option<OutputRef>,
    /// Strictly increasing per Stem (PRO-021).
    next_seq: BTreeMap<String, u64>,
    /// Outputs that should currently be on, and so need renewing.
    held: BTreeMap<Driving, Held>,
    awaiting: Vec<Pending>,
    /// Stems we have given up on, so recovery can be reported once.
    unreachable: BTreeMap<String, bool>,
    /// Until this, no open goes to a Stem still in `closing`; see
    /// [`Self::start`].
    quiet_until: Ts,
    /// Per Stem, the startup closes it has not yet acknowledged.
    closing: BTreeMap<String, Vec<u64>>,
}

impl StemDriver {
    #[must_use]
    pub fn new(setup: &HeartwoodSetup) -> Self {
        let wiring = setup
            .valves
            .iter()
            .map(|w| {
                (
                    w.valve,
                    OutputRef {
                        stem: w.stem.clone(),
                        output: w.output,
                    },
                )
            })
            .collect();
        Self {
            wiring,
            supply: setup.master.clone(),
            next_seq: BTreeMap::new(),
            held: BTreeMap::new(),
            awaiting: Vec::new(),
            unreachable: BTreeMap::new(),
            quiet_until: Ts(0),
            closing: BTreeMap::new(),
        }
    }

    /// Strictly increasing per Stem, and across hub restarts too: the Stem
    /// keeps the last seq it accepted while it is powered, so a hub that
    /// counted from 1 again would be refused as stale (PRO-021) until someone
    /// power-cycled it. Floored at the clock × 1 000, which a restart cannot
    /// go back past unless the clock itself does (shortcut: a Pi without an
    /// RTC battery boots on fake-hwclock until NTP syncs; commands sent in
    /// that window may be refused, closed-safe, until the clock catches up).
    fn seq_for(&mut self, now: Ts, stem: &str) -> u64 {
        let n = self.next_seq.entry(stem.to_owned()).or_insert(0);
        *n = (*n + 1).max(now.0.saturating_mul(1_000));
        *n
    }

    fn command(&mut self, now: Ts, target: &OutputRef, open: bool, driving: Driving) -> Outgoing {
        let seq = self.seq_for(now, &target.stem);
        let out = Outgoing {
            stem: target.stem.clone(),
            command: v1::ValveCommand {
                at: now.0,
                seq,
                output: target.output,
                open,
                // Ignored by the Stem when closing (PRO-020), but sent as the
                // real value so a packet capture reads honestly.
                lease_s: u32::try_from(LEASE_S).unwrap_or(u32::MAX),
            },
        };
        self.awaiting.push(Pending {
            stem: target.stem.clone(),
            seq,
            output: target.output,
            open,
            driving,
            sent_at: now,
            attempts: 0,
        });
        out
    }

    /// Call once when the service starts. Closes every output this hub
    /// drives, and sends a Stem no open until it has acknowledged those
    /// closes, or for one lease if it never does.
    ///
    /// A restarted Heartwood believes nothing is open, but an open sent
    /// before the crash may still be running on its lease. The close makes
    /// the Stem match that belief; waiting for its ack covers a close that is
    /// lost, so a new run can never join the old one into one open longer
    /// than max_run_s (SAF-002). After a lease the old open has ended by
    /// itself (FW-050). DEVELOPMENT.md finding 56.
    #[must_use]
    pub fn start(&mut self, now: Ts) -> Vec<Outgoing> {
        self.quiet_until = Ts(now.0.saturating_add(LEASE_S));
        let targets: Vec<(OutputRef, Driving)> = self
            .wiring
            .iter()
            .map(|(v, t)| (t.clone(), Driving::Valve(*v)))
            .chain(self.supply.clone().map(|t| (t, Driving::Supply)))
            .collect();
        let out: Vec<Outgoing> = targets
            .into_iter()
            .map(|(t, driving)| self.command(now, &t, false, driving))
            .collect();
        for o in &out {
            self.closing
                .entry(o.stem.clone())
                .or_default()
                .push(o.command.seq);
        }
        out
    }

    /// Records an open to hold. Sent now, or once the start-up wait is over
    /// (`poll` sends it as the first renewal).
    fn hold(&mut self, now: Ts, target: OutputRef, driving: Driving) -> Vec<Outgoing> {
        let quiet = now < self.quiet_until && self.closing.contains_key(&target.stem);
        let renewed_at = if quiet {
            Ts(self.quiet_until.0.saturating_sub(RENEW_EVERY_S))
        } else {
            now
        };
        let out = (!quiet).then(|| self.command(now, &target, true, driving));
        self.held.insert(
            driving,
            Held {
                stem: target.stem,
                output: target.output,
                renewed_at,
            },
        );
        out.into_iter().collect()
    }

    /// Turns one of Heartwood's actions into the commands it implies.
    ///
    /// Actions that are not about hardware — alarms, rejections, lockout
    /// cleared — produce nothing.
    #[must_use]
    pub fn on_action(&mut self, now: Ts, action: &Action) -> Vec<Outgoing> {
        match action {
            Action::OpenValve { valve, .. } => {
                let Some(target) = self.wiring.get(valve).cloned() else {
                    // Heartwood should never ask for a valve that is not in the
                    // config, and if it does, addressing some arbitrary output
                    // would be far worse than doing nothing.
                    tracing::error!(%valve, "no wiring for this valve; not driving anything");
                    return Vec::new();
                };
                self.hold(now, target, Driving::Valve(*valve))
            }
            Action::CloseValve { valve, .. } => {
                let Some(target) = self.wiring.get(valve).cloned() else {
                    return Vec::new();
                };
                self.held.remove(&Driving::Valve(*valve));
                // Any unacknowledged open for this valve is moot now.
                self.awaiting
                    .retain(|p| p.driving != Driving::Valve(*valve) || !p.open);
                vec![self.command(now, &target, false, Driving::Valve(*valve))]
            }
            Action::SupplyOn => {
                let Some(target) = self.supply.clone() else {
                    // Plain mains with no master valve has nothing to switch.
                    return Vec::new();
                };
                self.hold(now, target, Driving::Supply)
            }
            Action::SupplyOff => {
                let Some(target) = self.supply.clone() else {
                    return Vec::new();
                };
                self.held.remove(&Driving::Supply);
                self.awaiting
                    .retain(|p| p.driving != Driving::Supply || !p.open);
                vec![self.command(now, &target, false, Driving::Supply)]
            }
            Action::Alarm(_) | Action::Rejected { .. } | Action::LockoutCleared => Vec::new(),
        }
    }

    /// Renews leases that are due and chases commands that were not
    /// acknowledged. Call at least once a second, alongside Heartwood's tick.
    ///
    /// Returns the commands to send and the events to hand to Heartwood.
    #[must_use]
    pub fn poll(&mut self, now: Ts) -> (Vec<Outgoing>, Vec<Event>) {
        let mut send = Vec::new();
        let mut events = Vec::new();

        // Retries first: a command still unacknowledged is more urgent than a
        // renewal, and giving up on it may close the valve anyway.
        let mut give_up = Vec::new();
        let mut retry = Vec::new();
        for p in &mut self.awaiting {
            if now.since(p.sent_at) < ACK_TIMEOUT_S {
                continue;
            }
            if p.attempts >= ACK_RETRIES {
                give_up.push(p.clone());
            } else {
                p.attempts += 1;
                p.sent_at = now;
                retry.push(p.clone());
            }
        }
        for p in retry {
            tracing::warn!(stem = %p.stem, seq = p.seq, "no ack; retrying");
            send.push(Outgoing {
                stem: p.stem.clone(),
                command: v1::ValveCommand {
                    at: now.0,
                    // The same seq: this is the same command, and a new number
                    // would let the Stem apply both (PRO-021).
                    seq: p.seq,
                    output: p.output,
                    open: p.open,
                    lease_s: u32::try_from(LEASE_S).unwrap_or(u32::MAX),
                },
            });
        }
        for p in &give_up {
            self.awaiting
                .retain(|q| !(q.stem == p.stem && q.seq == p.seq));
            // Stop renewing something we cannot reach; the lease closes it.
            self.held.remove(&p.driving);
            if self.unreachable.insert(p.stem.clone(), true) != Some(true) {
                tracing::error!(stem = %p.stem, "stem is not answering");
            }
            for valve in self.valves_on(&p.stem) {
                events.push(Event::ValveLink {
                    valve,
                    reachable: false,
                });
            }
        }

        // Renewals.
        let due: Vec<Driving> = self
            .held
            .iter()
            .filter(|(_, h)| now.since(h.renewed_at) >= RENEW_EVERY_S)
            .map(|(d, _)| *d)
            .collect();
        for driving in due {
            let Some(held) = self.held.get(&driving).cloned() else {
                continue;
            };
            let target = OutputRef {
                stem: held.stem.clone(),
                output: held.output,
            };
            send.push(self.command(now, &target, true, driving));
            if let Some(h) = self.held.get_mut(&driving) {
                h.renewed_at = now;
            }
        }

        (send, events)
    }

    /// A Stem answered. Clears the pending command and, if that Stem had been
    /// given up on, reports it reachable again.
    #[must_use]
    pub fn on_ack(&mut self, stem: &str, seq: u64) -> Vec<Event> {
        self.awaiting.retain(|p| !(p.stem == stem && p.seq == seq));
        if let Some(pending) = self.closing.get_mut(stem) {
            pending.retain(|&s| s != seq);
            if pending.is_empty() {
                // Every startup close confirmed: what waited goes at the
                // next poll, as a renewal that is due.
                self.closing.remove(stem);
                for h in self.held.values_mut().filter(|h| h.stem == stem) {
                    h.renewed_at = Ts(0);
                }
            }
        }
        if self.unreachable.get(stem).copied().unwrap_or(false) {
            self.unreachable.insert(stem.to_owned(), false);
            tracing::info!(%stem, "stem is answering again");
            return self
                .valves_on(stem)
                .into_iter()
                .map(|valve| Event::ValveLink {
                    valve,
                    reachable: true,
                })
                .collect();
        }
        Vec::new()
    }

    /// The valves wired to one Stem. A Stem carries several outputs, so one
    /// silent Stem affects every valve on it — and only those.
    fn valves_on(&self, stem: &str) -> Vec<ValveId> {
        self.wiring
            .iter()
            .filter(|(_, r)| r.stem == stem)
            .map(|(v, _)| *v)
            .collect()
    }

    /// Outputs currently being held open, for logging and diagnostics.
    #[must_use]
    pub fn held_outputs(&self) -> usize {
        self.held.len()
    }

    /// Commands sent but not yet acknowledged.
    ///
    /// A simulation stepping in minutes needs this: the ACK timeout is three
    /// *seconds*, so a command still outstanding when the clock jumps a minute
    /// looks like a Stem that has stopped answering. A harness can wait on this
    /// instead of racing it.
    #[must_use]
    pub fn awaiting_acks(&self) -> usize {
        self.awaiting.len()
    }
}
