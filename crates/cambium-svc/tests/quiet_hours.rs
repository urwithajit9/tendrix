//! Quiet hours (P1-T09 Done-when, HUB-025, PRD-017).
//!
//! The rule that makes this worth care: **a safety alarm is never held.** The
//! whole feature exists so a dry basil does not wake someone at 03:00, and the
//! moment it also swallows a leak alarm it has turned a courtesy into a hazard.
//! Every test below that holds something is paired with one that must not.

// Test-harness helpers: `allow-expect-in-tests` and friends only cover `#[test]`
// functions, not the helpers they call.
#![allow(clippy::expect_used, clippy::panic)]

use tendrix_cambium::Notification;
use tendrix_cambium_svc::quiet::{Delivery, NotificationQueue, QuietHours};
use tendrix_seed::msg::Alarm;
use tendrix_seed::time::{Ts, HOUR};
use tendrix_seed::{SensorId, ZoneId};

/// 09:00 on an arbitrary day, in a site at UTC+0.
fn morning() -> Ts {
    Ts(9 * HOUR)
}
/// 23:00 the same day — inside the default quiet window.
fn night() -> Ts {
    Ts(23 * HOUR)
}
/// 07:00 the next day, when quiet hours end.
fn dawn() -> Ts {
    Ts(24 * HOUR + 7 * HOUR)
}

fn queue() -> NotificationQueue {
    NotificationQueue::new(QuietHours::default_hours(), 0)
}

fn dry(zone: u16) -> Notification {
    Notification::ZoneDry {
        zone: ZoneId(zone),
        pct: 22.0,
    }
}

fn leak() -> Notification {
    Notification::Safety(Alarm::Leak {
        sensor: SensorId(1),
    })
}

// ---------------------------------------------------------------------------
// PRD-017 — quiet hours default to 22:00–07:00
// ---------------------------------------------------------------------------

#[test]
fn the_default_window_is_the_one_the_spec_gives() {
    let q = QuietHours::default_hours();
    assert_eq!(q.start_hour, 22, "PRD-017");
    assert_eq!(q.end_hour, 7, "PRD-017");
    // It wraps past midnight, which is the case an hour comparison gets wrong.
    for hour in [22, 23, 0, 3, 6] {
        assert!(q.contains(hour), "{hour}:00 should be quiet");
    }
    for hour in [7, 8, 12, 21] {
        assert!(!q.contains(hour), "{hour}:00 should not be quiet");
    }
}

// ---------------------------------------------------------------------------
// The Done-when: three held, one summary, safety straight through
// ---------------------------------------------------------------------------

#[test]
fn three_night_notifications_become_one_summary_at_seven() {
    let mut q = queue();

    for zone in 1..=3 {
        let out = q.offer(night(), dry(zone));
        assert!(
            out.is_empty(),
            "a routine notification was delivered during quiet hours: {out:?}"
        );
    }

    // Nothing is released before the window ends.
    assert!(
        q.poll(Ts(24 * HOUR + 6 * HOUR)).is_empty(),
        "the summary came early"
    );

    let out = q.poll(dawn());
    assert_eq!(out.len(), 1, "expected exactly one summary, got {out:?}");
    match &out[0] {
        Delivery::Summary(held) => {
            assert_eq!(held.len(), 3, "the summary lost notifications");
        }
        other => panic!("expected a summary, got {other:?}"),
    }

    // And it is not sent twice.
    assert!(
        q.poll(Ts(dawn().0 + HOUR)).is_empty(),
        "the summary was delivered again"
    );
}

/// The one that matters. A leak at 03:00 is exactly when someone needs waking.
#[test]
fn a_safety_alarm_is_delivered_during_quiet_hours() {
    let mut q = queue();
    let out = q.offer(night(), leak());
    assert_eq!(out.len(), 1, "a leak alarm was held until morning");
    assert!(
        matches!(&out[0], Delivery::Now(Notification::Safety(_))),
        "expected the alarm itself, got {out:?}"
    );
}

/// Every safety alarm, not just leaks — including the ones that do not lock out.
#[test]
fn no_safety_alarm_is_ever_held() {
    for alarm in [
        Alarm::Leak {
            sensor: SensorId(1),
        },
        Alarm::UnexpectedFlow { lpm: 3.5 },
        Alarm::NoFlow {
            valve: tendrix_seed::ValveId(1),
        },
        Alarm::TankLow { pct: 5.0 },
        Alarm::EngineSilent,
        Alarm::Frost { temp_c: -1.0 },
        Alarm::StemUnreachable {
            valve: tendrix_seed::ValveId(1),
        },
        Alarm::GuardOffline {
            sensor: SensorId(50),
        },
        Alarm::StateLost,
    ] {
        let mut q = queue();
        let out = q.offer(night(), Notification::Safety(alarm));
        assert_eq!(out.len(), 1, "{alarm:?} was held");
        assert!(matches!(&out[0], Delivery::Now(_)), "{alarm:?}");
    }
}

#[test]
fn outside_quiet_hours_everything_goes_straight_through() {
    let mut q = queue();
    let out = q.offer(morning(), dry(1));
    assert_eq!(out.len(), 1);
    assert!(matches!(&out[0], Delivery::Now(_)));
    assert!(
        q.poll(morning()).is_empty(),
        "nothing should be queued in daytime"
    );
}

/// Quiet hours are local, so a site's UTC offset decides when they start. Seoul
/// is UTC+9: 23:00 local is 14:00 UTC, which a naive implementation treats as
/// daytime.
#[test]
fn the_window_follows_the_sites_local_time() {
    let seoul = 9 * 3600;
    let mut q = NotificationQueue::new(QuietHours::default_hours(), seoul);
    // 14:00 UTC is 23:00 in Seoul — quiet.
    let out = q.offer(Ts(14 * HOUR), dry(1));
    assert!(out.is_empty(), "23:00 local should be quiet: {out:?}");

    // 03:00 UTC is 12:00 in Seoul — not quiet.
    let mut q = NotificationQueue::new(QuietHours::default_hours(), seoul);
    let out = q.offer(Ts(3 * HOUR), dry(1));
    assert_eq!(out.len(), 1, "12:00 local should not be quiet");
}

/// Holding an unbounded list would let a noisy night exhaust memory, and a
/// summary of two hundred items is not a summary.
#[test]
fn the_held_list_is_bounded() {
    let mut q = queue();
    for n in 0..500 {
        let _ = q.offer(night(), dry(n % 50));
    }
    let out = q.poll(dawn());
    match &out[0] {
        Delivery::Summary(held) => assert!(
            held.len() <= NotificationQueue::MAX_HELD,
            "held {} notifications, cap is {}",
            held.len(),
            NotificationQueue::MAX_HELD
        ),
        other => panic!("expected a summary, got {other:?}"),
    }
}

/// A hub that starts during the night must still release at 07:00, rather than
/// waiting for a transition it never observed.
#[test]
fn a_queue_that_starts_mid_night_still_releases_at_dawn() {
    let mut q = queue();
    let _ = q.offer(Ts(24 * HOUR + 2 * HOUR), dry(1)); // 02:00
    assert!(q.poll(Ts(24 * HOUR + 3 * HOUR)).is_empty());
    let out = q.poll(dawn());
    assert_eq!(out.len(), 1, "nothing was released at 07:00");
}

/// Nothing held means nothing sent: an empty summary each morning is noise.
#[test]
fn a_quiet_night_produces_no_summary() {
    let mut q = queue();
    assert!(q.poll(dawn()).is_empty());
}

/// A site can turn quiet hours off entirely.
#[test]
fn quiet_hours_can_be_disabled() {
    let mut q = NotificationQueue::new(QuietHours::none(), 0);
    let out = q.offer(night(), dry(1));
    assert_eq!(out.len(), 1, "quiet hours were disabled but still held");
}
