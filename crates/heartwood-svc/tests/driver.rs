//! The Stem valve driver (P1-T08, HUB-005…007, PRO-020…023).
//!
//! This is the last stretch of wire between Heartwood's decision and a valve
//! actually moving, and it is where the lease lives. The lease is what makes a
//! hub crash survivable: the Stem closes the output on its own if nobody renews
//! it (FW-050), so the worst a dead hub can do is leave water running for the
//! remainder of one lease.
//!
//! Everything here is pure — `poll` returns the commands to send and the events
//! to feed back to Heartwood — so the timing rules can be tested at any speed
//! without a broker, a Stem, or a clock.

// Test-harness helpers: `allow-expect-in-tests` and friends only cover `#[test]`
// functions, not the helpers they call.
#![allow(clippy::expect_used, clippy::panic)]

use tendrix_heartwood::Event;
use tendrix_heartwood_svc::driver::{
    StemDriver, ACK_RETRIES, ACK_TIMEOUT_S, LEASE_S, RENEW_EVERY_S,
};
use tendrix_hub_common::config;
use tendrix_seed::msg::{Action, CloseReason};
use tendrix_seed::time::Ts;
use tendrix_seed::ValveId;

const MAINS: &str = r#"
supply = "mains_master"
[[valve]]
id = 1
stem = "stem-a"
output = 1
[[valve]]
id = 2
stem = "stem-b"
output = 4
[master]
stem = "stem-a"
output = 7
"#;

const PUMP: &str = r#"
supply = "pump"
[[valve]]
id = 1
stem = "stem-a"
output = 1
[master]
stem = "stem-a"
output = 7
"#;

fn driver(toml: &str) -> StemDriver {
    let setup = config::parse_heartwood(toml).expect("config");
    StemDriver::new(&setup)
}

/// The lease and the renewal interval are a pair: PRO-023 wants two missed
/// renewals tolerated before the Stem closes the valve on its own.
#[test]
fn the_lease_tolerates_two_missed_renewals() {
    assert_eq!(LEASE_S, 90, "FW-050 caps a lease at 120 s; HUB-005 uses 90");
    assert_eq!(RENEW_EVERY_S, 30, "HUB-005");
    assert_eq!(
        LEASE_S / RENEW_EVERY_S,
        3,
        "a 90 s lease renewed every 30 s survives two missed renewals (PRO-023)"
    );
}

#[test]
fn opening_a_valve_sends_a_leased_open_to_the_right_output() {
    let mut d = driver(MAINS);
    let out = d.on_action(
        Ts(1_000),
        &Action::OpenValve {
            valve: ValveId(2),
            until: Ts(1_600),
        },
    );
    assert_eq!(out.len(), 1, "one command expected: {out:?}");
    let c = &out[0];
    assert_eq!(c.stem, "stem-b", "valve 2 is wired to stem-b");
    assert_eq!(c.command.output, 4);
    assert!(c.command.open);
    assert_eq!(c.command.lease_s, LEASE_S as u32);
    assert_eq!(c.command.at, 1_000);
}

#[test]
fn closing_a_valve_sends_a_close_and_stops_renewing() {
    let mut d = driver(MAINS);
    let _ = d.on_action(
        Ts(0),
        &Action::OpenValve {
            valve: ValveId(1),
            until: Ts(900),
        },
    );
    let out = d.on_action(
        Ts(10),
        &Action::CloseValve {
            valve: ValveId(1),
            reason: CloseReason::Completed,
            ran_s: 10,
        },
    );
    assert_eq!(out.len(), 1);
    assert!(!out[0].command.open, "close must clear the output");

    // Well past a renewal interval, nothing more should be sent.
    let (sent, _) = d.poll(Ts(10 + RENEW_EVERY_S * 3));
    assert!(
        sent.iter().all(|c| !c.command.open),
        "a closed valve is still being renewed: {sent:?}"
    );
}

#[test]
fn an_open_valve_is_renewed_every_thirty_seconds() {
    let mut d = driver(MAINS);
    let _ = d.on_action(
        Ts(0),
        &Action::OpenValve {
            valve: ValveId(1),
            until: Ts(900),
        },
    );
    let _ = d.on_ack("stem-a", 1);

    // Nothing due yet.
    let (sent, _) = d.poll(Ts(RENEW_EVERY_S - 1));
    assert!(sent.is_empty(), "renewed too early: {sent:?}");

    // Due now.
    let (sent, _) = d.poll(Ts(RENEW_EVERY_S));
    assert_eq!(sent.len(), 1, "no renewal at {RENEW_EVERY_S} s");
    assert!(sent[0].command.open);
    assert_eq!(sent[0].command.lease_s, LEASE_S as u32);
    let _ = d.on_ack("stem-a", sent[0].command.seq);

    // And again one interval later.
    let (sent, _) = d.poll(Ts(RENEW_EVERY_S * 2));
    assert_eq!(sent.len(), 1, "renewal stopped after the first");
}

/// PRO-021: the Stem ignores a stale or replayed `seq`, so the driver must never
/// reuse one. A repeated number would make a renewal look like a replay and the
/// Stem would drop it — and the valve would close mid-cycle.
#[test]
fn sequence_numbers_increase_strictly_per_stem() {
    let mut d = driver(MAINS);
    let mut a = Vec::new();
    let mut b = Vec::new();

    for round in 0..4_u64 {
        let t = Ts(round * RENEW_EVERY_S);
        for (valve, sink) in [(ValveId(1), &mut a), (ValveId(2), &mut b)] {
            let out = d.on_action(
                t,
                &Action::OpenValve {
                    valve,
                    until: Ts(900),
                },
            );
            for c in out {
                sink.push(c.command.seq);
            }
        }
    }

    for (name, seqs) in [("stem-a", &a), ("stem-b", &b)] {
        assert!(
            seqs.windows(2).all(|w| w[1] > w[0]),
            "{name} sequence numbers are not strictly increasing: {seqs:?}"
        );
    }
}

/// The Stem remembers the last seq it accepted for as long as it is powered,
/// and the hub restarts far more often than that: every deploy, every crash.
/// A hub that counted from 1 again would have every command refused as stale
/// (PRO-021) until someone power-cycled the Stem — fail-safe, but on a site
/// nobody can visit it means no watering after the first update.
#[test]
fn a_restarted_hub_sends_seqs_above_any_it_sent_before() {
    let open = Action::OpenValve {
        valve: ValveId(1),
        until: Ts(1_000_000),
    };
    let mut before = driver(MAINS);
    let mut last = 0;
    for i in 0..50_u64 {
        for c in before.on_action(Ts(1_000 + i), &open) {
            last = last.max(c.command.seq);
        }
    }
    // A restart one second after the last command, a fresh driver.
    let mut after = driver(MAINS);
    let first = after.on_action(Ts(1_050), &open);
    assert!(
        first.iter().all(|c| c.command.seq > last),
        "a restarted hub reused seq {} after sending {last}",
        first[0].command.seq
    );
}

/// A restarted hub believes every valve is closed (Heartwood restores with
/// nothing open), but an open from before the crash may still be running on
/// its lease. Starting closes everything it drives, so the world matches what
/// Heartwood believes. Found by the chaos test once restarted hubs were
/// heard again (DEVELOPMENT.md finding 56).
#[test]
fn starting_closes_every_output_it_drives() {
    let mut d = driver(MAINS);
    let mut closed: Vec<(String, u32)> = d
        .start(Ts(5_000))
        .into_iter()
        .map(|o| {
            assert!(
                !o.command.open,
                "starting opened {}:{}",
                o.stem, o.command.output
            );
            (o.stem, o.command.output)
        })
        .collect();
    closed.sort();
    assert_eq!(
        closed,
        [
            ("stem-a".into(), 1),
            ("stem-a".into(), 7),
            ("stem-b".into(), 4)
        ]
    );
}

/// Until the Stem confirms that startup close, no open is sent to it. A
/// close can be lost; if it were, a new run opened at once would join the old
/// one into a single open longer than max_run_s (SAF-002). If the Stem never
/// confirms, the wait ends after a lease, by which time the old open has
/// closed by itself (FW-050).
#[test]
fn no_open_reaches_a_stem_before_it_confirms_the_startup_close() {
    let mut d = driver(MAINS);
    let t = Ts(5_000);
    let _ = d.start(t);
    let open = Action::OpenValve {
        valve: ValveId(1),
        until: Ts(t.0 + 600),
    };
    let mut sent = d.on_action(Ts(t.0 + 1), &open);
    for s in 2..LEASE_S {
        sent.extend(d.poll(Ts(t.0 + s)).0);
    }
    assert!(
        sent.iter().all(|o| !o.command.open),
        "an open reached a Stem that never confirmed its startup close"
    );
}

/// A healthy restart costs a round trip, not a lease: once the Stem has
/// acknowledged the close, the open that was waiting goes at the next poll.
#[test]
fn an_open_waits_only_for_the_startup_close_to_be_acknowledged() {
    let mut d = driver(MAINS);
    let t = Ts(5_000);
    let closes = d.start(t);
    let open = Action::OpenValve {
        valve: ValveId(1),
        until: Ts(t.0 + 600),
    };
    assert!(d
        .on_action(Ts(t.0 + 1), &open)
        .iter()
        .all(|o| !o.command.open));
    for o in closes {
        let _ = d.on_ack(&o.stem, o.command.seq);
    }
    let (send, _) = d.poll(Ts(t.0 + 2));
    assert!(
        send.iter().any(|o| o.command.open && o.command.output == 1),
        "the open still waited after the close was confirmed: {send:?}"
    );
}

#[test]
fn a_close_is_sent_at_once_even_while_starting() {
    let mut d = driver(MAINS);
    let t = Ts(5_000);
    let _ = d.start(t);
    let sent = d.on_action(
        Ts(t.0 + 5),
        &Action::CloseValve {
            valve: ValveId(1),
            reason: CloseReason::Completed,
            ran_s: 0,
        },
    );
    assert!(sent
        .iter()
        .any(|o| !o.command.open && o.command.output == 1));
}

// ---------------------------------------------------------------------------
// HUB-007 — no ACK within 3 s: retry twice, then report the Stem unreachable
// ---------------------------------------------------------------------------

#[test]
fn an_unacknowledged_command_is_retried_before_giving_up() {
    let mut d = driver(MAINS);
    let _ = d.on_action(
        Ts(0),
        &Action::OpenValve {
            valve: ValveId(1),
            until: Ts(900),
        },
    );

    let mut retries = 0;
    let mut unreachable = None;
    for step in 1..=20_u64 {
        let (sent, events) = d.poll(Ts(step * ACK_TIMEOUT_S));
        retries += sent.len();
        for e in events {
            if let Event::ValveLink {
                valve,
                reachable: false,
            } = e
            {
                unreachable.get_or_insert((valve, step));
            }
        }
        if unreachable.is_some() {
            break;
        }
    }

    assert_eq!(
        retries, ACK_RETRIES as usize,
        "expected exactly {ACK_RETRIES} retries before giving up"
    );
    let (valve, _) = unreachable.expect("the Stem was never reported unreachable");
    assert_eq!(valve, ValveId(1));
}

/// An ACK must stop the retries, or a healthy Stem gets declared unreachable
/// and Heartwood closes a valve that was working.
#[test]
fn an_acknowledged_command_is_not_retried() {
    let mut d = driver(MAINS);
    let out = d.on_action(
        Ts(0),
        &Action::OpenValve {
            valve: ValveId(1),
            until: Ts(900),
        },
    );
    let _ = d.on_ack("stem-a", out[0].command.seq);

    for step in 1..=5_u64 {
        let (sent, events) = d.poll(Ts(step * ACK_TIMEOUT_S));
        assert!(
            !events.iter().any(|e| matches!(
                e,
                Event::ValveLink {
                    reachable: false,
                    ..
                }
            )),
            "an acknowledged command was reported unreachable"
        );
        // Renewals are fine; retries of the original are not.
        assert!(
            sent.len() <= 1,
            "an acknowledged command was retried: {sent:?}"
        );
    }
}

/// A Stem that comes back must be usable again without restarting the hub.
#[test]
fn a_stem_that_answers_again_is_reported_reachable() {
    let mut d = driver(MAINS);
    let _ = d.on_action(
        Ts(0),
        &Action::OpenValve {
            valve: ValveId(1),
            until: Ts(900),
        },
    );
    // Let it fail.
    let mut gave_up = false;
    for step in 1..=20_u64 {
        let (_, events) = d.poll(Ts(step * ACK_TIMEOUT_S));
        if events.iter().any(|e| {
            matches!(
                e,
                Event::ValveLink {
                    reachable: false,
                    ..
                }
            )
        }) {
            gave_up = true;
            break;
        }
    }
    assert!(gave_up, "setup: the Stem should have been given up on");

    // Now it answers a later command.
    let out = d.on_action(
        Ts(1_000),
        &Action::OpenValve {
            valve: ValveId(1),
            until: Ts(1_900),
        },
    );
    let events = d.on_ack("stem-a", out[0].command.seq);
    assert!(
        events.iter().any(|e| matches!(
            e,
            Event::ValveLink {
                valve: ValveId(1),
                reachable: true
            }
        )),
        "the Stem was not reported reachable again: {events:?}"
    );
}

/// Only the Stem that went quiet is affected. Marking a healthy Stem
/// unreachable would stop zones that are working perfectly well.
#[test]
fn one_silent_stem_does_not_affect_another() {
    let mut d = driver(MAINS);
    let a = d.on_action(
        Ts(0),
        &Action::OpenValve {
            valve: ValveId(1),
            until: Ts(900),
        },
    );
    let _ = d.on_action(
        Ts(0),
        &Action::OpenValve {
            valve: ValveId(2),
            until: Ts(900),
        },
    );
    // Only stem-a answers — and a healthy Stem answers *everything*, renewals
    // included. Acknowledging only the first command would make stem-a look
    // silent from its first renewal onwards, which is what HUB-007 says it
    // would be.
    let _ = d.on_ack("stem-a", a[0].command.seq);

    let mut unreachable = Vec::new();
    for step in 1..=20_u64 {
        let (sent, events) = d.poll(Ts(step * ACK_TIMEOUT_S));
        for c in sent {
            if c.stem == "stem-a" {
                let _ = d.on_ack("stem-a", c.command.seq);
            }
        }
        for e in events {
            if let Event::ValveLink {
                valve,
                reachable: false,
            } = e
            {
                unreachable.push(valve);
            }
        }
    }
    assert!(
        unreachable.contains(&ValveId(2)),
        "the silent Stem was not reported"
    );
    assert!(
        !unreachable.contains(&ValveId(1)),
        "a healthy Stem was reported unreachable"
    );
}

// ---------------------------------------------------------------------------
// HUB-006 — the supply output
// ---------------------------------------------------------------------------

#[test]
fn the_supply_maps_to_the_master_output_on_a_mains_site() {
    let mut d = driver(MAINS);
    let out = d.on_action(Ts(0), &Action::SupplyOn);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].stem, "stem-a");
    assert_eq!(out[0].command.output, 7, "the [master] output");
    assert!(out[0].command.open);

    let out = d.on_action(Ts(1), &Action::SupplyOff);
    assert_eq!(out.len(), 1);
    assert!(!out[0].command.open);
}

#[test]
fn the_supply_maps_to_the_pump_output_on_a_pump_site() {
    let mut d = driver(PUMP);
    let out = d.on_action(Ts(0), &Action::SupplyOn);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].command.output, 7);
    assert!(out[0].command.open);
}

/// The supply is held open by the same lease mechanism as a zone valve, or a
/// dead hub would leave the master valve open indefinitely.
#[test]
fn the_supply_is_renewed_while_it_is_on() {
    let mut d = driver(MAINS);
    let out = d.on_action(Ts(0), &Action::SupplyOn);
    let _ = d.on_ack("stem-a", out[0].command.seq);

    let (sent, _) = d.poll(Ts(RENEW_EVERY_S));
    assert_eq!(sent.len(), 1, "the supply lease was not renewed");
    assert_eq!(sent[0].command.output, 7);
    assert!(sent[0].command.open);
}

/// Actions that are not about hardware must not produce a command.
#[test]
fn an_alarm_or_rejection_drives_nothing() {
    let mut d = driver(MAINS);
    for action in [
        Action::Alarm(tendrix_seed::msg::Alarm::EngineSilent),
        Action::Rejected {
            valve: Some(ValveId(1)),
            reason: tendrix_seed::msg::RejectReason::Busy,
        },
        Action::LockoutCleared,
    ] {
        let out = d.on_action(Ts(0), &action);
        assert!(out.is_empty(), "{action:?} produced {out:?}");
    }
}

/// A valve that is not in the wiring cannot be driven. Heartwood should never
/// ask, but if it does the driver must not silently address output 0 of some
/// arbitrary Stem.
#[test]
fn an_unknown_valve_drives_nothing() {
    let mut d = driver(MAINS);
    let out = d.on_action(
        Ts(0),
        &Action::OpenValve {
            valve: ValveId(99),
            until: Ts(900),
        },
    );
    assert!(out.is_empty(), "an unwired valve produced {out:?}");
}
