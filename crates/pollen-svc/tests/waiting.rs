//! A person always gets an answer, and exactly one (CLD-031).

use tendrix_pollen_svc::waiting::{Waiting, ANSWER_WITHIN_S};

#[test]
fn a_command_is_answered_once() {
    let mut w = Waiting::default();
    w.forwarded("cmd-1", 100);
    assert!(w.answered("cmd-1"));
    assert!(!w.answered("cmd-1"), "a second answer is not passed on");
    assert!(w.overdue(100 + ANSWER_WITHIN_S).is_empty());
}

/// Cambium stopped, say: the app must not show "pending" for ever.
#[test]
fn silence_is_reported_once_the_time_is_up() {
    let mut w = Waiting::default();
    w.forwarded("early", 100);
    w.forwarded("late", 105);
    assert!(w.overdue(99 + ANSWER_WITHIN_S).is_empty());
    assert_eq!(w.overdue(100 + ANSWER_WITHIN_S), ["early"]);
    assert!(!w.answered("early"), "its answer now comes too late");
    assert!(w.answered("late"));
}

#[test]
fn an_answer_to_a_command_canopy_never_sent_is_not_passed_on() {
    assert!(!Waiting::default().answered("somebody-elses"));
}
