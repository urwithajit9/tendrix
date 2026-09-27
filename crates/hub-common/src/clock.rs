//! Time, injected rather than read.
//!
//! The core crates take `now` as a parameter (DEC-004) so every decision is
//! reproducible. The services have to get that value from somewhere, and in a
//! test it must be possible to control it — a test that waits for real time to
//! pass is slow and flaky.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use tendrix_seed::time::{Secs, Ts};

/// A source of the current time.
pub trait Clock: Send + Sync + 'static {
    fn now(&self) -> Ts;
}

/// The wall clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Ts {
        // Before the epoch is not a time this system can be in; treat it as 0
        // rather than panicking inside a hub service.
        Ts(SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()))
    }
}

/// A clock the test moves by hand.
#[derive(Debug, Clone, Default)]
pub struct FakeClock(Arc<AtomicU64>);

impl FakeClock {
    #[must_use]
    pub fn new(at: Ts) -> Self {
        Self(Arc::new(AtomicU64::new(at.0)))
    }

    pub fn set(&self, at: Ts) {
        self.0.store(at.0, Ordering::SeqCst);
    }

    pub fn advance(&self, by: Secs) {
        self.0.fetch_add(by, Ordering::SeqCst);
    }
}

impl Clock for FakeClock {
    fn now(&self) -> Ts {
        Ts(self.0.load(Ordering::SeqCst))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tendrix_seed::time::MINUTE;

    #[test]
    fn the_system_clock_is_after_2020() {
        // 2020-01-01. A clock reading before this means the host has no time set,
        // which matters: HW-042 gives the hub an RTC for exactly this reason.
        assert!(SystemClock.now().0 > 1_577_836_800);
    }

    #[test]
    fn a_fake_clock_only_moves_when_told() {
        let c = FakeClock::new(Ts(1_000));
        assert_eq!(c.now(), Ts(1_000));
        assert_eq!(c.now(), Ts(1_000), "reading the time must not advance it");
        c.advance(5 * MINUTE);
        assert_eq!(c.now(), Ts(1_300));
        c.set(Ts(42));
        assert_eq!(c.now(), Ts(42));
    }

    #[test]
    fn clones_of_a_fake_clock_share_one_time() {
        let a = FakeClock::new(Ts(0));
        let b = a.clone();
        a.advance(60);
        assert_eq!(b.now(), Ts(60), "a handed-out clone must see the same time");
    }
}
