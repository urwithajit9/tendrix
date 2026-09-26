use super::*;
use tendrix_seed::msg::CommandSource;
use tendrix_seed::time::DAY;

const V1: ValveId = ValveId(1);
const V2: ValveId = ValveId(2);
const LEAK: SensorId = SensorId(90);

fn open(valve: ValveId, duration_s: Secs) -> Event {
    Event::Command(Command::OpenValve {
        valve,
        duration_s,
        source: CommandSource::Automation,
    })
}

fn mains() -> Heartwood {
    let mut cfg = Config::new(
        vec![V1, V2],
        Supply::Mains {
            has_master_valve: true,
        },
    );
    cfg.has_flow_meter = false;
    Heartwood::new(cfg)
}

// ---- guarantees, one by one ---------------------------------------------------

#[test]
fn opens_with_supply_first_and_closes_it_last() {
    let mut h = mains();
    let a = h.handle(Ts(0), open(V1, 60));
    assert_eq!(
        a,
        vec![
            Action::SupplyOn,
            Action::OpenValve {
                valve: V1,
                until: Ts(60)
            }
        ]
    );
    h.handle(Ts(30), Event::EngineHeartbeat);
    let a = h.handle(Ts(60), Event::Tick);
    assert_eq!(
        a,
        vec![
            Action::CloseValve {
                valve: V1,
                reason: CloseReason::Completed,
                ran_s: 60
            },
            Action::SupplyOff
        ]
    );
}

#[test]
fn run_time_is_clamped_to_max_run() {
    let mut h = mains();
    let max = h.config().max_run_s;
    let a = h.handle(Ts(0), open(V1, 10 * max));
    assert!(a.contains(&Action::OpenValve {
        valve: V1,
        until: Ts(max)
    }));
    h.handle(Ts(max - 10), Event::EngineHeartbeat);
    let a = h.handle(Ts(max), Event::Tick);
    assert!(a.contains(&Action::CloseValve {
        valve: V1,
        reason: CloseReason::MaxRunTime,
        ran_s: max
    }));
}

#[test]
fn daily_budget_limits_and_resets_next_day() {
    let mut cfg = Config::new(
        vec![V1],
        Supply::Mains {
            has_master_valve: true,
        },
    );
    cfg.has_flow_meter = false;
    cfg.max_daily_s = 10 * MINUTE;
    cfg.max_run_s = 8 * MINUTE;
    let mut h = Heartwood::new(cfg);

    h.handle(Ts(0), open(V1, 8 * MINUTE));
    h.handle(Ts(8 * MINUTE), Event::Tick);
    // Only 2 minutes left today.
    let a = h.handle(Ts(HOUR), open(V1, 8 * MINUTE));
    assert!(a.contains(&Action::OpenValve {
        valve: V1,
        until: Ts(HOUR + 2 * MINUTE)
    }));
    let a = h.handle(Ts(HOUR + 2 * MINUTE), Event::Tick);
    assert!(a.iter().any(|x| matches!(
        x,
        Action::CloseValve {
            reason: CloseReason::DailyLimit,
            ..
        }
    )));
    let a = h.handle(Ts(2 * HOUR), open(V1, MINUTE));
    assert!(a.contains(&Action::Rejected {
        valve: Some(V1),
        reason: RejectReason::DailyLimit
    }));
    // Next day the budget is back.
    let a = h.handle(Ts(DAY + HOUR), open(V1, MINUTE));
    assert!(a.iter().any(|x| matches!(x, Action::OpenValve { .. })));
}

#[test]
fn concurrent_valves_are_limited() {
    let mut h = mains();
    h.handle(Ts(0), open(V1, 60));
    let a = h.handle(Ts(1), open(V2, 60));
    assert_eq!(
        a,
        vec![Action::Rejected {
            valve: Some(V2),
            reason: RejectReason::Busy
        }]
    );
}

#[test]
fn leak_closes_everything_and_locks_out_until_dry_and_reset() {
    let mut h = mains();
    h.handle(Ts(0), open(V1, 600));
    let a = h.handle(
        Ts(10),
        Event::Leak {
            sensor: LEAK,
            wet: true,
        },
    );
    assert_eq!(
        a,
        vec![
            Action::Alarm(Alarm::Leak { sensor: LEAK }),
            Action::CloseValve {
                valve: V1,
                reason: CloseReason::Lockout,
                ran_s: 10
            },
            Action::SupplyOff
        ]
    );
    let a = h.handle(Ts(20), open(V1, 60));
    assert_eq!(
        a,
        vec![Action::Rejected {
            valve: Some(V1),
            reason: RejectReason::Lockout
        }]
    );

    // Reset refused while the sensor is still wet.
    let a = h.handle(Ts(30), Event::Command(Command::ResetLockout));
    assert_eq!(
        a,
        vec![Action::Rejected {
            valve: None,
            reason: RejectReason::Lockout
        }]
    );

    // Drying out alone does not clear the lockout: a person must confirm.
    h.handle(
        Ts(40),
        Event::Leak {
            sensor: LEAK,
            wet: false,
        },
    );
    let a = h.handle(Ts(50), open(V1, 60));
    assert_eq!(
        a,
        vec![Action::Rejected {
            valve: Some(V1),
            reason: RejectReason::Lockout
        }]
    );

    let a = h.handle(Ts(60), Event::Command(Command::ResetLockout));
    assert_eq!(a, vec![Action::LockoutCleared]);
    let a = h.handle(Ts(70), open(V1, 60));
    assert!(a.iter().any(|x| matches!(x, Action::OpenValve { .. })));
}

#[test]
fn unexpected_flow_shuts_supply_and_locks_out() {
    let mut cfg = Config::new(
        vec![V1],
        Supply::Mains {
            has_master_valve: true,
        },
    );
    cfg.flow_grace_s = 60;
    let mut h = Heartwood::new(cfg);

    // Water draining right after a close is tolerated for the grace period.
    h.handle(Ts(0), Event::Flow { lpm: 3.0 });
    assert!(h.handle(Ts(59), Event::Tick).is_empty());
    let a = h.handle(Ts(60), Event::Tick);
    assert_eq!(
        a,
        vec![
            Action::Alarm(Alarm::UnexpectedFlow { lpm: 3.0 }),
            Action::SupplyOff
        ]
    );
    assert!(h.lockout().is_some());
    let a = h.handle(Ts(61), open(V1, 60));
    assert_eq!(
        a,
        vec![Action::Rejected {
            valve: Some(V1),
            reason: RejectReason::Lockout
        }]
    );
}

#[test]
fn close_verification_waits_for_flow_to_stop() {
    let mut h = Heartwood::new(Config::new(
        vec![V1],
        Supply::Mains {
            has_master_valve: true,
        },
    ));
    h.handle(Ts(0), open(V1, 60));
    h.handle(Ts(30), Event::Flow { lpm: 2.0 });
    // Valve closes on schedule; the supply stays on until flow is seen to stop.
    let a = h.handle(Ts(60), Event::Tick);
    assert_eq!(
        a,
        vec![Action::CloseValve {
            valve: V1,
            reason: CloseReason::Completed,
            ran_s: 60
        }]
    );
    assert!(h.supply_on());
    let a = h.handle(Ts(70), Event::Flow { lpm: 0.0 });
    assert_eq!(a, vec![Action::SupplyOff]);
    assert!(h.lockout().is_none());
}

#[test]
fn stuck_valve_is_detected_by_close_verification() {
    let mut h = Heartwood::new(Config::new(
        vec![V1],
        Supply::Mains {
            has_master_valve: true,
        },
    ));
    h.handle(Ts(0), open(V1, 60));
    h.handle(Ts(30), Event::Flow { lpm: 2.0 });
    h.handle(Ts(60), Event::Tick);
    // Valve reported closed, but water keeps flowing: it is stuck.
    assert!(h.handle(Ts(90), Event::Flow { lpm: 2.0 }).is_empty());
    let a = h.handle(Ts(120), Event::Flow { lpm: 2.0 });
    assert_eq!(
        a,
        vec![
            Action::Alarm(Alarm::UnexpectedFlow { lpm: 2.0 }),
            Action::SupplyOff
        ]
    );
    assert!(h.lockout().is_some());
}

#[test]
fn safety_close_shuts_supply_without_waiting() {
    let mut h = Heartwood::new(Config::new(
        vec![V1],
        Supply::Mains {
            has_master_valve: true,
        },
    ));
    h.handle(Ts(0), open(V1, 600));
    h.handle(Ts(5), Event::Flow { lpm: 2.0 });
    let a = h.handle(
        Ts(10),
        Event::Leak {
            sensor: LEAK,
            wet: true,
        },
    );
    assert_eq!(a.last(), Some(&Action::SupplyOff));
}

#[test]
fn no_flow_closes_valves_and_alarms() {
    let mut cfg = Config::new(
        vec![V1],
        Supply::Mains {
            has_master_valve: true,
        },
    );
    cfg.flow_grace_s = 60;
    let mut h = Heartwood::new(cfg);
    h.handle(Ts(0), Event::Flow { lpm: 0.0 });
    h.handle(Ts(1), open(V1, 600));
    h.handle(Ts(30), Event::EngineHeartbeat);
    let a = h.handle(Ts(61), Event::Tick);
    assert_eq!(
        a,
        vec![
            Action::Alarm(Alarm::NoFlow { valve: V1 }),
            Action::CloseValve {
                valve: V1,
                reason: CloseReason::NoFlow,
                ran_s: 60
            },
            Action::SupplyOff
        ]
    );
    // Not a lockout, but the valve is latched until the user confirms a fix,
    // so retries don't flood the user with alarms.
    assert!(h.lockout().is_none());
    let a = h.handle(Ts(200), open(V1, 60));
    assert_eq!(
        a,
        vec![Action::Rejected {
            valve: Some(V1),
            reason: RejectReason::ValveFault
        }]
    );
    h.handle(Ts(210), Event::Command(Command::ResetLockout));
    assert!(h
        .handle(Ts(220), open(V1, 60))
        .iter()
        .any(|x| matches!(x, Action::OpenValve { .. })));
}

#[test]
fn flow_thresholds_follow_expected_zone_flow() {
    // A low-flow drip zone (0.07 L/min) must not trip "no flow"...
    let mut cfg = Config::new(
        vec![V1, V2],
        Supply::Mains {
            has_master_valve: true,
        },
    );
    cfg.flow_grace_s = 60;
    cfg.expected_lpm = [(V1, 0.07), (V2, 0.27)].into_iter().collect();
    let mut h = Heartwood::new(cfg);
    h.handle(Ts(0), open(V1, 600));
    for t in (10..300).step_by(10) {
        let a = h.handle(Ts(t), Event::Flow { lpm: 0.07 });
        assert!(
            !a.iter().any(|x| matches!(x, Action::Alarm(_))),
            "false alarm at {t}"
        );
    }
    h.handle(Ts(300), Event::Command(Command::CloseValve { valve: V1 }));
    h.handle(Ts(310), Event::Flow { lpm: 0.0 });

    // ...and a stuck 0.27 L/min valve (below the default 0.3 threshold) is caught.
    h.handle(Ts(400), open(V2, 60));
    h.handle(Ts(430), Event::Flow { lpm: 0.27 });
    h.handle(Ts(460), Event::Tick);
    h.handle(Ts(490), Event::Flow { lpm: 0.27 });
    let a = h.handle(Ts(521), Event::Flow { lpm: 0.27 });
    assert!(
        a.contains(&Action::Alarm(Alarm::UnexpectedFlow { lpm: 0.27 })),
        "{a:?}"
    );
}

#[test]
fn pump_needs_fresh_tank_level_and_stops_when_low() {
    let mut cfg = Config::new(vec![V1], Supply::Pump);
    cfg.has_flow_meter = false;
    let mut h = Heartwood::new(cfg);

    let a = h.handle(Ts(0), open(V1, 300));
    assert_eq!(
        a,
        vec![Action::Rejected {
            valve: Some(V1),
            reason: RejectReason::TankUnknown
        }]
    );

    h.handle(Ts(1), Event::TankLevel { pct: 5.0 });
    let a = h.handle(Ts(2), open(V1, 300));
    assert_eq!(
        a,
        vec![Action::Rejected {
            valve: Some(V1),
            reason: RejectReason::TankLow
        }]
    );

    h.handle(Ts(3), Event::TankLevel { pct: 50.0 });
    assert!(h.handle(Ts(4), open(V1, 300)).contains(&Action::SupplyOn));

    let a = h.handle(Ts(60), Event::TankLevel { pct: 8.0 });
    assert_eq!(
        a,
        vec![
            Action::Alarm(Alarm::TankLow { pct: 8.0 }),
            Action::CloseValve {
                valve: V1,
                reason: CloseReason::TankLow,
                ran_s: 56
            },
            Action::SupplyOff
        ]
    );
}

#[test]
fn stale_tank_reading_stops_the_pump() {
    let mut cfg = Config::new(vec![V1], Supply::Pump);
    cfg.has_flow_meter = false;
    cfg.max_run_s = 2 * HOUR;
    cfg.max_daily_s = 3 * HOUR;
    let stale = cfg.tank_stale_s;
    let mut h = Heartwood::new(cfg);
    h.handle(Ts(0), Event::TankLevel { pct: 80.0 });
    h.handle(Ts(1), open(V1, 2 * HOUR));
    h.handle(Ts(stale / 2), Event::EngineHeartbeat);
    let a = h.handle(Ts(stale + 1), Event::EngineHeartbeat);
    assert!(a.iter().any(|x| matches!(
        x,
        Action::CloseValve {
            reason: CloseReason::TankLow,
            ..
        }
    )));
}

#[test]
fn frost_guard_blocks_and_closes() {
    let mut cfg = Config::new(
        vec![V1],
        Supply::Mains {
            has_master_valve: true,
        },
    );
    cfg.has_flow_meter = false;
    cfg.frost_guard_c = Some(2.0);
    let mut h = Heartwood::new(cfg);
    h.handle(Ts(0), Event::AirTemp { c: 10.0 });
    h.handle(Ts(1), open(V1, 600));
    let a = h.handle(Ts(10), Event::AirTemp { c: 0.5 });
    assert!(a.contains(&Action::Alarm(Alarm::Frost { temp_c: 0.5 })));
    assert!(a.iter().any(|x| matches!(
        x,
        Action::CloseValve {
            reason: CloseReason::Frost,
            ..
        }
    )));
    let a = h.handle(Ts(20), open(V1, 60));
    assert_eq!(
        a,
        vec![Action::Rejected {
            valve: Some(V1),
            reason: RejectReason::Frost
        }]
    );
}

#[test]
fn frost_guard_needs_a_fresh_temperature() {
    let mut cfg = Config::new(
        vec![V1],
        Supply::Mains {
            has_master_valve: true,
        },
    );
    cfg.has_flow_meter = false;
    cfg.frost_guard_c = Some(2.0);
    let mut h = Heartwood::new(cfg);
    // No reading yet (e.g. just restarted): refuse.
    assert_eq!(
        h.handle(Ts(0), open(V1, 60)),
        vec![Action::Rejected {
            valve: Some(V1),
            reason: RejectReason::Frost
        }]
    );
    h.handle(Ts(10), Event::AirTemp { c: 12.0 });
    assert!(h
        .handle(Ts(20), open(V1, 60))
        .iter()
        .any(|a| matches!(a, Action::OpenValve { .. })));
    h.handle(Ts(80), Event::Tick);
    // The reading goes stale: refuse again, without a frost alarm.
    let later = Ts(10) + AIR_TEMP_STALE_S + 1;
    assert_eq!(
        h.handle(later, open(V1, 60)),
        vec![Action::Rejected {
            valve: Some(V1),
            reason: RejectReason::Frost
        }]
    );
}

#[test]
fn silent_engine_closes_valves() {
    let mut h = mains();
    let timeout = h.config().engine_timeout_s;
    h.handle(Ts(0), open(V1, 14 * MINUTE));
    let a = h.handle(Ts(timeout + 1), Event::Tick);
    assert_eq!(
        a,
        vec![
            Action::Alarm(Alarm::EngineSilent),
            Action::CloseValve {
                valve: V1,
                reason: CloseReason::EngineSilent,
                ran_s: timeout + 1
            },
            Action::SupplyOff
        ]
    );
}

#[test]
fn unknown_valve_and_zero_duration_rejected() {
    let mut h = mains();
    assert_eq!(
        h.handle(Ts(0), open(ValveId(99), 60)),
        vec![Action::Rejected {
            valve: Some(ValveId(99)),
            reason: RejectReason::UnknownValve
        }]
    );
    assert_eq!(
        h.handle(Ts(0), open(V1, 0)),
        vec![Action::Rejected {
            valve: Some(V1),
            reason: RejectReason::ZeroDuration
        }]
    );
}

// ---- restarts, Guards, unreachable Stems (P1-T03) ------------------------------

const G1: SensorId = SensorId(50);
const G2: SensorId = SensorId(51);

#[test]
fn snapshot_restore_keeps_lockout_faults_and_budget() {
    let mut cfg = Config::new(
        vec![V1, V2],
        Supply::Mains {
            has_master_valve: true,
        },
    );
    cfg.flow_grace_s = 60;
    let mut h = Heartwood::new(cfg.clone());
    // Use 10 min of V1's budget, latch a no-flow fault on V2, then a leak.
    h.handle(Ts(0), open(V1, 600));
    h.handle(Ts(300), Event::Flow { lpm: 2.0 });
    h.handle(Ts(600), Event::Tick);
    h.handle(Ts(610), Event::Flow { lpm: 0.0 });
    h.handle(Ts(700), open(V2, 600));
    h.handle(Ts(710), Event::Flow { lpm: 0.0 });
    assert!(h
        .handle(Ts(780), Event::EngineHeartbeat)
        .contains(&Action::Alarm(Alarm::NoFlow { valve: V2 })));
    h.handle(
        Ts(900),
        Event::Leak {
            sensor: LEAK,
            wet: true,
        },
    );

    let snap = h.snapshot(Ts(1000));
    let (mut r, acts) = Heartwood::restore(cfg, &snap, Ts(2000));
    assert!(acts.is_empty(), "nothing was open: {acts:?}");
    assert_eq!(r.lockout(), Some(Alarm::Leak { sensor: LEAK }));
    assert_eq!(r.snapshot(Ts(2000)).usage, snap.usage);
    // The sensor is still wet after the restart: reset refused.
    assert_eq!(
        r.handle(Ts(2100), Event::Command(Command::ResetLockout)),
        vec![Action::Rejected {
            valve: None,
            reason: RejectReason::Lockout
        }]
    );
    // V2's no-flow fault survived too.
    r.handle(
        Ts(2150),
        Event::Leak {
            sensor: LEAK,
            wet: false,
        },
    );
    assert_eq!(snap.faulted, vec![V2]);
    // Dry + confirmed: lockout and fault cleared together.
    assert_eq!(
        r.handle(Ts(2200), Event::Command(Command::ResetLockout)),
        vec![Action::LockoutCleared]
    );
    let used = snap.usage.iter().find(|u| u.valve == V1).map(|u| u.used_s);
    assert_eq!(used, Some(600));
}

#[test]
fn restore_closes_and_charges_valves_that_were_open() {
    let mut cfg = Config::new(
        vec![V1],
        Supply::Mains {
            has_master_valve: true,
        },
    );
    cfg.has_flow_meter = false;
    cfg.max_daily_s = 20 * MINUTE;
    cfg.max_run_s = 20 * MINUTE;
    let mut h = Heartwood::new(cfg.clone());
    h.handle(Ts(0), open(V1, 10 * MINUTE));
    let snap = h.snapshot(Ts(60));
    // Crash; restart 3 minutes after the valve opened.
    let (mut r, acts) = Heartwood::restore(cfg, &snap, Ts(180));
    assert_eq!(
        acts,
        vec![
            Action::CloseValve {
                valve: V1,
                reason: CloseReason::Restart,
                ran_s: 180
            },
            Action::SupplyOff
        ]
    );
    assert!(r.open_valves().is_empty());
    // 3 of the 20 minutes are used: a 20-minute request is clamped to 17.
    let a = r.handle(Ts(200), open(V1, 20 * MINUTE));
    assert!(
        a.contains(&Action::OpenValve {
            valve: V1,
            until: Ts(200 + 17 * MINUTE)
        }),
        "{a:?}"
    );
}

#[test]
fn lost_state_starts_locked_out() {
    let (mut h, acts) = Heartwood::start_locked(Config::new(vec![V1], Supply::Pump));
    assert_eq!(acts, vec![Action::Alarm(Alarm::StateLost)]);
    assert_eq!(
        h.handle(Ts(0), open(V1, 60)),
        vec![Action::Rejected {
            valve: Some(V1),
            reason: RejectReason::Lockout
        }]
    );
    assert_eq!(
        h.handle(Ts(1), Event::Command(Command::ResetLockout)),
        vec![Action::LockoutCleared]
    );
}

fn guarded() -> Heartwood {
    let mut cfg = Config::new(
        vec![V1],
        Supply::Mains {
            has_master_valve: true,
        },
    );
    cfg.has_flow_meter = false;
    cfg.guards = vec![G1, G2];
    Heartwood::new(cfg)
}

#[test]
fn guards_have_a_start_grace_period() {
    let mut h = guarded();
    // Never heard from yet, but just started: watering allowed.
    assert!(h
        .handle(Ts(0), open(V1, 60))
        .iter()
        .any(|a| matches!(a, Action::OpenValve { .. })));
}

#[test]
fn one_live_guard_is_enough_but_none_blocks_watering() {
    let mut h = guarded();
    let timeout = h.config().guard_timeout_s;
    h.handle(Ts(0), Event::GuardHeartbeat { sensor: G1 });
    h.handle(Ts(0), Event::GuardHeartbeat { sensor: G2 });
    // G2 keeps reporting; G1 goes silent.
    h.handle(Ts(timeout - 60), Event::GuardHeartbeat { sensor: G2 });
    let a = h.handle(Ts(timeout + 1), Event::Tick);
    assert_eq!(a, vec![Action::Alarm(Alarm::GuardOffline { sensor: G1 })]);
    assert!(
        h.handle(Ts(timeout + 2), Event::Tick).is_empty(),
        "alarm raised once"
    );
    let a = h.handle(Ts(timeout + 10), open(V1, 60));
    assert!(
        a.iter().any(|x| matches!(x, Action::OpenValve { .. })),
        "G2 still online"
    );
    h.handle(Ts(timeout + 70), Event::EngineHeartbeat);

    // Now G2 goes silent too: new watering is refused.
    let later = Ts(2 * timeout);
    let a = h.handle(later, Event::EngineHeartbeat);
    assert!(a.contains(&Action::Alarm(Alarm::GuardOffline { sensor: G2 })));
    assert_eq!(
        h.handle(later + 1, open(V1, 60)),
        vec![Action::Rejected {
            valve: Some(V1),
            reason: RejectReason::LeakSensingOffline
        }]
    );
    // A leak event counts as a sign of life.
    h.handle(
        later + 2,
        Event::Leak {
            sensor: G1,
            wet: false,
        },
    );
    assert!(h
        .handle(later + 3, open(V1, 60))
        .iter()
        .any(|x| matches!(x, Action::OpenValve { .. })));
}

#[test]
fn unreachable_stem_closes_valve_and_blocks_until_back() {
    let mut h = mains();
    h.handle(Ts(0), open(V1, 600));
    let a = h.handle(
        Ts(30),
        Event::ValveLink {
            valve: V1,
            reachable: false,
        },
    );
    assert_eq!(
        a,
        vec![
            Action::Alarm(Alarm::StemUnreachable { valve: V1 }),
            Action::CloseValve {
                valve: V1,
                reason: CloseReason::Unreachable,
                ran_s: 30
            },
            Action::SupplyOff
        ]
    );
    assert!(h
        .handle(
            Ts(31),
            Event::ValveLink {
                valve: V1,
                reachable: false
            }
        )
        .is_empty());
    assert_eq!(
        h.handle(Ts(40), open(V1, 60)),
        vec![Action::Rejected {
            valve: Some(V1),
            reason: RejectReason::ValveUnreachable
        }]
    );
    // Other valves still work.
    assert!(h
        .handle(Ts(41), open(V2, 60))
        .iter()
        .any(|x| matches!(x, Action::OpenValve { .. })));
    h.handle(Ts(101), Event::EngineHeartbeat);
    h.handle(
        Ts(110),
        Event::ValveLink {
            valve: V1,
            reachable: true,
        },
    );
    assert!(h
        .handle(Ts(120), open(V1, 60))
        .iter()
        .any(|x| matches!(x, Action::OpenValve { .. })));
}

// ---- randomized invariant testing ----------------------------------------------

/// Small deterministic PRNG (xorshift64*) so tests need no external crates.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// An independent model of the world, rebuilt only from Heartwood's actions.
#[derive(Default)]
struct Model {
    open: BTreeMap<ValveId, Ts>,
    supply_on: bool,
    locked: bool,
    wet: BTreeSet<SensorId>,
    tank: Option<(f32, Ts)>,
    air: Option<(f32, Ts)>,
    /// Seconds used per (valve, local day).
    used: BTreeMap<(ValveId, i64), Secs>,
    opened_day: BTreeMap<ValveId, i64>,
    /// When the last open valve closed (supply may stay on briefly to verify).
    all_closed_at: Option<Ts>,
    /// Guards: when last heard from, and when Heartwood (re)started.
    guard_seen: BTreeMap<SensorId, Ts>,
    started_at: Option<Ts>,
    unreachable: BTreeSet<ValveId>,
}

fn random_event(rng: &mut Rng, valves: &[ValveId], any_open: bool) -> Event {
    let v = valves[rng.below(valves.len() as u64) as usize];
    match rng.below(100) {
        0..=18 => Event::Tick,
        19..=24 => Event::GuardHeartbeat {
            sensor: SensorId(50 + rng.below(2) as u16),
        },
        25..=46 => open(v, rng.below(40 * MINUTE)),
        47..=50 => Event::Command(Command::CloseValve { valve: v }),
        51 => Event::Command(Command::CloseAll),
        52..=57 => Event::Command(Command::ResetLockout),
        58..=74 => Event::EngineHeartbeat,
        75 => Event::Leak {
            sensor: SensorId(rng.below(2) as u16),
            wet: true,
        },
        76..=81 => Event::Leak {
            sensor: SensorId(rng.below(2) as u16),
            wet: false,
        },
        82..=88 => {
            // Mostly realistic flow (water only when a valve is open), with
            // occasional faults: stuck valves (flow while closed) and dry lines.
            let fault = rng.below(100) < 8;
            let lpm = match (any_open, fault) {
                (true, false) | (false, true) => [2.0, 3.5, 5.0][rng.below(3) as usize],
                (false, false) => [0.0, 0.05][rng.below(2) as usize],
                (true, true) => 0.0,
            };
            Event::Flow { lpm }
        }
        89..=91 => Event::TankLevel {
            pct: (rng.below(100) as f32).max(5.0),
        },
        92..=96 => Event::AirTemp {
            // Mostly mild, sometimes freezing.
            c: if rng.below(10) == 0 {
                rng.below(8) as f32 - 5.0
            } else {
                5.0 + rng.below(25) as f32
            },
        },
        97..=98 => Event::GuardHeartbeat {
            sensor: SensorId(50 + rng.below(2) as u16),
        },
        _ => Event::ValveLink {
            valve: v,
            reachable: rng.below(3) > 0,
        },
    }
}

#[derive(Default, Debug)]
struct Coverage {
    opens: u32,
    closes: u32,
    lockouts: u32,
    restarts: u32,
}

fn check_invariants(cfg: &Config, seed: u64, steps: usize) -> Coverage {
    let mut rng = Rng(seed);
    let mut h = Heartwood::new(cfg.clone());
    let mut m = Model::default();
    let mut now = Ts(0);
    let (mut opens, mut lockouts, mut closes, mut restarts) = (0u32, 0u32, 0u32, 0u32);

    for step in 0..steps {
        // Mostly short steps (sensors report every few minutes), sometimes long gaps.
        now = now
            + if rng.below(10) == 0 {
                rng.below(60 * MINUTE)
            } else {
                rng.below(3 * MINUTE)
            };
        m.started_at.get_or_insert(now);

        // Occasionally crash and restart Heartwood from its snapshot.
        if rng.below(100) == 0 {
            let snap = h.snapshot(now);
            let restart_at = now + rng.below(5 * MINUTE);
            let (restored, acts) = Heartwood::restore(cfg.clone(), &snap, restart_at);
            h = restored;
            now = restart_at;
            restarts += 1;
            m.guard_seen.clear();
            m.started_at = Some(now);
            m.unreachable.clear();
            let ctx = format!("seed {seed} step {step} restart at {now}");
            for a in acts {
                match a {
                    Action::CloseValve {
                        valve,
                        ran_s,
                        reason,
                    } => {
                        assert_eq!(reason, CloseReason::Restart, "{ctx}");
                        let since = m
                            .open
                            .remove(&valve)
                            .expect("restart closed a valve that was not open");
                        assert!(ran_s <= now.since(since), "restart ran_s overstated: {ctx}");
                        let d = m.opened_day[&valve];
                        *m.used.entry((valve, d)).or_default() += ran_s;
                        m.all_closed_at = Some(now);
                    }
                    Action::SupplyOff => m.supply_on = false,
                    other => panic!("unexpected restart action {other:?}: {ctx}"),
                }
            }
            assert!(m.open.is_empty(), "valve still open after restart: {ctx}");
            assert!(!m.supply_on, "supply on after restart: {ctx}");
            assert_eq!(
                h.lockout().is_some(),
                m.locked,
                "lockout lost in restart: {ctx}"
            );
        }

        let ev = random_event(&mut rng, &cfg.valves, !m.open.is_empty());
        match ev {
            Event::GuardHeartbeat { sensor } | Event::Leak { sensor, .. } => {
                m.guard_seen.insert(sensor, now);
            }
            _ => {}
        }
        if let Event::ValveLink { valve, reachable } = ev {
            if reachable {
                m.unreachable.remove(&valve);
            } else {
                m.unreachable.insert(valve);
            }
        }
        match ev {
            Event::Leak { sensor, wet: true } => {
                m.wet.insert(sensor);
            }
            Event::Leak { sensor, wet: false } => {
                m.wet.remove(&sensor);
            }
            Event::TankLevel { pct } => m.tank = Some((pct, now)),
            Event::AirTemp { c } => m.air = Some((c, now)),
            _ => {}
        }
        let ctx = format!("seed {seed} step {step} at {now} event {ev:?}");
        let day = now.local_day(cfg.utc_offset_s);

        for a in h.handle(now, ev) {
            match a {
                Action::SupplyOn => m.supply_on = true,
                Action::SupplyOff => m.supply_on = false,
                Action::OpenValve { valve, until } => {
                    assert!(m.supply_on, "valve opened before supply: {ctx}");
                    assert!(!m.locked, "valve opened during lockout: {ctx}");
                    assert!(
                        m.wet.is_empty(),
                        "valve opened while leak sensor wet: {ctx}"
                    );
                    assert!(
                        until.since(now) <= cfg.max_run_s,
                        "run longer than max: {ctx}"
                    );
                    if let Some(g) = cfg.frost_guard_c {
                        let ok = m
                            .air
                            .is_some_and(|(t, at)| t >= g && now.since(at) <= AIR_TEMP_STALE_S);
                        assert!(ok, "opened in frost or without a fresh temperature: {ctx}");
                    }
                    if cfg.supply == Supply::Pump {
                        let (pct, at) = m.tank.expect("pump opened with no tank reading");
                        assert!(pct >= cfg.tank_min_pct, "pump with low tank: {ctx}");
                        assert!(
                            now.since(at) <= cfg.tank_stale_s,
                            "pump with stale tank: {ctx}"
                        );
                    }
                    assert!(
                        !m.unreachable.contains(&valve),
                        "opened unreachable valve: {ctx}"
                    );
                    if !cfg.guards.is_empty() {
                        let offline = |g: &SensorId| {
                            let last = m.guard_seen.get(g).copied().or(m.started_at);
                            last.map_or(true, |t| now.since(t) > cfg.guard_timeout_s)
                        };
                        assert!(
                            !cfg.guards.iter().all(offline),
                            "opened with all Guards offline: {ctx}"
                        );
                    }
                    assert!(m.open.insert(valve, now).is_none(), "double open: {ctx}");
                    opens += 1;
                    m.opened_day.insert(valve, day);
                }
                Action::CloseValve { valve, ran_s, .. } => {
                    let since = m
                        .open
                        .remove(&valve)
                        .expect("closed a valve that was not open");
                    assert!(ran_s <= now.since(since), "ran_s overstated: {ctx}");
                    let d = m.opened_day[&valve];
                    *m.used.entry((valve, d)).or_default() += ran_s;
                    if m.open.is_empty() {
                        m.all_closed_at = Some(now);
                    }
                    closes += 1;
                }
                Action::Alarm(al) if al.locks_out() => {
                    m.locked = true;
                    lockouts += 1;
                }
                Action::LockoutCleared => {
                    assert!(m.wet.is_empty(), "lockout cleared while wet: {ctx}");
                    m.locked = false;
                }
                Action::Alarm(_) | Action::Rejected { .. } => {}
            }
        }

        // State invariants after every event.
        assert!(m.open.len() <= cfg.max_concurrent, "too many open: {ctx}");
        if m.supply_on && m.open.is_empty() {
            let closed_at = m.all_closed_at.expect("supply on but nothing ever opened");
            assert!(
                now.since(closed_at) < cfg.close_verify_s,
                "supply left on past close verification: {ctx}"
            );
        }
        if !m.wet.is_empty() || m.locked {
            assert!(m.open.is_empty(), "valve open during leak/lockout: {ctx}");
            assert!(!m.supply_on, "supply on during leak/lockout: {ctx}");
        }
        for (v, since) in &m.open {
            assert!(
                now.since(*since) <= cfg.max_run_s,
                "valve {v} open too long: {ctx}"
            );
            let d = m.opened_day[v];
            let total = m.used.get(&(*v, d)).copied().unwrap_or(0) + now.since(*since);
            assert!(
                total <= cfg.max_daily_s,
                "daily budget exceeded for {v}: {ctx}"
            );
        }
        for ((v, d), used) in &m.used {
            assert!(
                *used <= cfg.max_daily_s,
                "daily budget exceeded for {v} on day {d}: {ctx}"
            );
        }
        // Model and supervisor agree.
        assert_eq!(
            h.open_valves(),
            m.open.keys().copied().collect::<Vec<_>>(),
            "{ctx}"
        );
        assert_eq!(h.supply_on(), m.supply_on, "{ctx}");
        for v in &m.unreachable {
            assert!(
                !m.open.contains_key(v),
                "unreachable valve {v} still open: {ctx}"
            );
        }
    }
    // Each run must do real work; totals per config are checked by the caller.
    assert!(
        opens > 10 && restarts > 10,
        "weak run: {opens} opens, {restarts} restarts"
    );
    Coverage {
        opens,
        closes,
        lockouts,
        restarts,
    }
}

fn configs() -> Vec<Config> {
    let valves = vec![ValveId(1), ValveId(2), ValveId(3)];
    let mut a = Config::new(
        valves.clone(),
        Supply::Mains {
            has_master_valve: true,
        },
    );
    a.max_concurrent = 2;
    a.expected_lpm = [(ValveId(1), 0.07), (ValveId(2), 2.0), (ValveId(3), 4.0)]
        .into_iter()
        .collect();
    a.guards = vec![SensorId(50), SensorId(51)];
    let mut b = Config::new(valves.clone(), Supply::Pump);
    b.guards = vec![SensorId(50)];
    b.frost_guard_c = Some(2.0);
    b.utc_offset_s = 9 * 3600;
    let mut c = Config::new(
        valves,
        Supply::Mains {
            has_master_valve: false,
        },
    );
    c.has_flow_meter = false;
    c.max_daily_s = 20 * MINUTE;
    vec![a, b, c]
}

#[test]
fn invariants_hold_under_random_events() {
    for (i, cfg) in configs().iter().enumerate() {
        let mut total = Coverage::default();
        for seed in 1..=40u64 {
            let c = check_invariants(cfg, seed * 7919 + i as u64, 5_000);
            total.opens += c.opens;
            total.closes += c.closes;
            total.lockouts += c.lockouts;
            total.restarts += c.restarts;
        }
        // 40 runs per config: make sure the interesting paths were exercised.
        assert!(
            total.opens > 1_000
                && total.closes > 1_000
                && total.lockouts > 200
                && total.restarts > 1_000,
            "config {i}: weak coverage {total:?}"
        );
    }
}
