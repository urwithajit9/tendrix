//! The Prometheus exposition behind `/metrics` (CLD-006).
//!
//! Deliberately hand-written rather than pulled from a metrics crate. At
//! P3-T01 there is nothing to measure yet — the services are empty — and
//! choosing a metrics library is a decision worth making when there are real
//! counters to hang on it, with the services that need them in front of us.
//! What matters now is that the endpoint exists and is correct, so that
//! adding a counter later is one line rather than a new dependency and a
//! round of `cargo deny`.
//!
//! Correctness here means the text format: every sample preceded by `# HELP`
//! and `# TYPE`, and no name emitted twice. Prometheus rejects a scrape with
//! a duplicated sample outright, so one careless registration silently takes
//! out every metric the service has.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// A monotonically increasing count.
#[derive(Clone, Debug)]
pub struct Counter(Arc<AtomicU64>);

impl Counter {
    /// Add one.
    pub fn incr(&self) {
        self.add(1);
    }

    /// Add `n`.
    pub fn add(&self, n: u64) {
        self.0.fetch_add(n, Ordering::Relaxed);
    }

    /// The current value.
    #[must_use]
    pub fn get(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

#[derive(Debug)]
struct Inner {
    service: &'static str,
    version: &'static str,
    started: Instant,
    counters: Mutex<BTreeMap<&'static str, (&'static str, Arc<AtomicU64>)>>,
}

/// One service's metrics. Cheap to clone; every clone is the same registry.
#[derive(Clone, Debug)]
pub struct Metrics {
    inner: Arc<Inner>,
}

impl Metrics {
    #[must_use]
    pub fn new(service: &'static str, version: &'static str) -> Self {
        Self {
            inner: Arc::new(Inner {
                service,
                version,
                started: Instant::now(),
                counters: Mutex::new(BTreeMap::new()),
            }),
        }
    }

    /// Register a counter, or return the one already registered under `name`.
    ///
    /// Registering twice is a mistake rather than an error: the caller is a
    /// service setting up at boot, and handing back the same counter is both
    /// what it meant and the only answer that keeps the exposition valid.
    #[must_use]
    pub fn counter(&self, name: &'static str, help: &'static str) -> Counter {
        let mut counters = match self.inner.counters.lock() {
            Ok(c) => c,
            // A poisoned mutex means another thread panicked while holding it.
            // The counts may be stale; serving metrics still beats taking the
            // service down over a number nobody is paged on.
            Err(poisoned) => poisoned.into_inner(),
        };
        let entry = counters
            .entry(name)
            .or_insert_with(|| (help, Arc::new(AtomicU64::new(0))));
        Counter(Arc::clone(&entry.1))
    }

    /// The whole exposition, in the Prometheus text format (version 0.0.4).
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::new();

        out.push_str("# HELP canopy_build_info Which Canopy service this is, and its version.\n");
        out.push_str("# TYPE canopy_build_info gauge\n");
        out.push_str(&format!(
            "canopy_build_info{{service=\"{}\",version=\"{}\"}} 1\n",
            self.inner.service, self.inner.version
        ));

        out.push_str("# HELP canopy_uptime_seconds Seconds since this process started.\n");
        out.push_str("# TYPE canopy_uptime_seconds gauge\n");
        out.push_str(&format!(
            "canopy_uptime_seconds {}\n",
            self.inner.started.elapsed().as_secs()
        ));

        let counters = match self.inner.counters.lock() {
            Ok(c) => c,
            Err(poisoned) => poisoned.into_inner(),
        };
        for (name, (help, value)) in counters.iter() {
            out.push_str(&format!("# HELP {name} {help}\n"));
            out.push_str(&format!("# TYPE {name} counter\n"));
            out.push_str(&format!("{name} {}\n", value.load(Ordering::Relaxed)));
        }
        out
    }
}
