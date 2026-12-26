//! What a person is told became of their command (CLD-031, APP-021).

use tendrix_heartwood_svc::outcome::{reason, verdict};
use tendrix_seed::msg::{Action, Command, CommandSource, RejectReason};
use tendrix_seed::time::Ts;
use tendrix_seed::ValveId;

const OPEN: Command = Command::OpenValve {
    valve: ValveId(1),
    duration_s: 300,
    source: CommandSource::User,
};

fn opened(valve: u16) -> Action {
    Action::OpenValve {
        valve: ValveId(valve),
        until: Ts(1_300),
    }
}

#[test]
fn an_opened_valve_is_reported_as_done() {
    assert_eq!(verdict(&OPEN, &[Action::SupplyOn, opened(1)]), Some(Ok(())));
}

#[test]
fn a_refusal_is_reported_with_its_reason() {
    let refused = Action::Rejected {
        valve: Some(ValveId(1)),
        reason: RejectReason::DailyLimit,
    };
    assert_eq!(
        verdict(&OPEN, &[refused]),
        Some(Err(RejectReason::DailyLimit))
    );
}

/// The one mistake that matters: "done" when this valve did not open.
#[test]
fn done_is_never_claimed_for_a_valve_that_did_not_open() {
    for actions in [vec![], vec![Action::SupplyOn], vec![opened(2)]] {
        assert_ne!(verdict(&OPEN, &actions), Some(Ok(())), "{actions:?}");
    }
}

/// Clearing a blocked valve's fault, or a lockout that is already gone,
/// succeeds without a single action.
#[test]
fn a_reset_with_nothing_to_announce_is_done() {
    assert_eq!(verdict(&Command::ResetLockout, &[]), Some(Ok(())));
    assert_eq!(
        verdict(&Command::ResetLockout, &[Action::LockoutCleared]),
        Some(Ok(()))
    );
}

/// SAF-021: a wet Guard refuses the reset, and the person has to hear it.
#[test]
fn a_reset_refused_by_a_wet_guard_is_not_done() {
    let refused = Action::Rejected {
        valve: None,
        reason: RejectReason::Lockout,
    };
    assert_eq!(
        verdict(&Command::ResetLockout, &[refused]),
        Some(Err(RejectReason::Lockout))
    );
}

#[test]
fn a_reason_is_the_wire_name_in_lower_case() {
    assert_eq!(reason(RejectReason::DailyLimit), "daily_limit");
    assert_eq!(
        reason(RejectReason::LeakSensingOffline),
        "leak_sensing_offline"
    );
}
