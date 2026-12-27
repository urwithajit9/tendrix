//! Which notifications go to a phone, and until when (P3-T10, PRD-017).
//!
//! Quiet hours are the hub's (HUB-025): it holds routine notifications and
//! sends one summary in the morning, so what arrives here may go out. What
//! only Canopy can see is a hub that was offline: its notifications come
//! late, and "the basil is dry" from yesterday, at 03:00, is what quiet
//! hours exist to prevent.

use time::{Duration, OffsetDateTime};

/// Long enough for somebody to see it after a hub outage. This is also how far
/// into quiet hours a notification from just before them can arrive.
const ROUTINE: Duration = Duration::hours(4);

/// Long enough for a night with the phone switched off.
const SAFETY: Duration = Duration::hours(24);

/// When to stop trying to deliver this, or `None` to not send it at all.
///
/// Safety is counted from arrival rather than from when it happened: a leak
/// the hub could not report for a day is still a leak, and a hub whose clock
/// is wrong must not lose its alarm.
#[must_use]
pub fn worth_sending_until(
    kind: &str,
    at: OffsetDateTime,
    now: OffsetDateTime,
) -> Option<OffsetDateTime> {
    if kind == "safety_alarm" {
        return Some(now + SAFETY);
    }
    let until = at.min(now) + ROUTINE;
    (until > now).then_some(until)
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn old_news_is_not_sent_but_an_old_leak_is() {
        let now = OffsetDateTime::from_unix_timestamp(1_800_000_000).expect("a time");
        let ago = |h| now - Duration::hours(h);

        assert_eq!(
            worth_sending_until("zone_dry", now, now),
            Some(now + ROUTINE)
        );
        assert_eq!(
            worth_sending_until("zone_dry", ago(3), now),
            Some(now + Duration::hours(1))
        );
        assert_eq!(worth_sending_until("zone_dry", ago(4), now), None);
        assert_eq!(
            worth_sending_until("safety_alarm", ago(48), now),
            Some(now + SAFETY)
        );
        // A clock running ahead does not buy a routine message more time.
        assert_eq!(
            worth_sending_until("zone_dry", now + Duration::days(9), now),
            Some(now + ROUTINE)
        );
    }
}
