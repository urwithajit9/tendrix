//! What a person is told became of their command (CLD-031, APP-021).

use tendrix_genome::v1;
use tendrix_seed::msg::{Action, Command, RejectReason};

/// Whether `actions`, which Heartwood took on `command`, carried it out.
///
/// `None` says nothing, and Pollen then reports `no_answer`: better than
/// telling somebody their plants are being watered when no valve opened.
#[must_use]
pub fn verdict(command: &Command, actions: &[Action]) -> Option<Result<(), RejectReason>> {
    if let Some(reason) = actions.iter().find_map(|a| match a {
        Action::Rejected { reason, .. } => Some(*reason),
        _ => None,
    }) {
        return Some(Err(reason));
    }
    match command {
        Command::OpenValve { valve, .. } => actions
            .iter()
            .any(|a| matches!(a, Action::OpenValve { valve: v, .. } if v == valve))
            .then_some(Ok(())),
        _ => Some(Ok(())),
    }
}

/// The wire's own name for a refusal, short and in lower case: `daily_limit`.
#[must_use]
pub fn reason(reject: RejectReason) -> String {
    let name = v1::RejectReason::from(reject).as_str_name();
    name.strip_prefix("REJECT_REASON_")
        .unwrap_or(name)
        .to_ascii_lowercase()
}
