//! Rate limiting on the auth endpoints (CLD-013).
//!
//! Ten attempts a minute, counted per client address *and* separately per
//! account. Both halves matter: per address alone lets a thousand hosts take
//! turns at one account, and per account alone lets one host work through a
//! list of addresses.
//!
//! In memory, in one process. Canopy is one `canopy-api` container on one
//! VPS (DEC-015), so a shared store would be a dependency bought for a
//! second instance that does not exist. The cost is that a restart forgets
//! the counters, which is worth knowing and not worth fixing yet — it is
//! written down here so that the day there are two containers, this is the
//! thing that has to change.
//!
//! `now` is a parameter rather than read from the clock, so the tests can
//! step a minute forward without sleeping.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use time::OffsetDateTime;

/// CLD-013: ten a minute.
pub const LIMIT: usize = 10;
pub const WINDOW: time::Duration = time::Duration::minutes(1);

/// How often stale keys are swept out. A limiter that remembered every
/// address it ever saw would be a slow memory leak with an attacker's hand
/// on the tap.
const SWEEP_EVERY: time::Duration = time::Duration::minutes(5);

#[derive(Debug)]
struct State {
    hits: HashMap<String, Vec<OffsetDateTime>>,
    last_sweep: Option<OffsetDateTime>,
}

#[derive(Debug)]
pub struct RateLimiter {
    limit: usize,
    window: time::Duration,
    state: Mutex<State>,
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new(LIMIT, WINDOW)
    }
}

impl RateLimiter {
    #[must_use]
    pub fn new(limit: usize, window: time::Duration) -> Self {
        Self {
            limit,
            window,
            state: Mutex::new(State {
                hits: HashMap::new(),
                last_sweep: None,
            }),
        }
    }

    /// Record an attempt against `key`.
    ///
    /// # Errors
    /// How long to wait, if `key` is over the limit. Nothing is recorded in
    /// that case, so being refused does not extend the lockout.
    pub fn check(&self, key: &str, now: OffsetDateTime) -> Result<(), Duration> {
        let mut state = match self.state.lock() {
            Ok(s) => s,
            Err(poisoned) => poisoned.into_inner(),
        };

        let cutoff = now - self.window;
        if state
            .last_sweep
            .is_none_or(|last| now - last >= SWEEP_EVERY)
        {
            state.hits.retain(|_, times| {
                times.retain(|t| *t > cutoff);
                !times.is_empty()
            });
            state.last_sweep = Some(now);
        }

        let times = state.hits.entry(key.to_owned()).or_default();
        times.retain(|t| *t > cutoff);

        if times.len() >= self.limit {
            // The oldest attempt in the window is the one whose expiry frees
            // a slot.
            let wait = times
                .first()
                .map_or(self.window, |oldest| *oldest + self.window - now);
            let seconds = wait.whole_seconds().max(1).unsigned_abs();
            return Err(Duration::from_secs(seconds));
        }
        times.push(now);
        Ok(())
    }

    /// How many keys are being remembered. For the test that says the
    /// limiter forgets.
    #[must_use]
    pub fn tracked(&self) -> usize {
        match self.state.lock() {
            Ok(s) => s.hits.len(),
            Err(poisoned) => poisoned.into_inner().hits.len(),
        }
    }
}
