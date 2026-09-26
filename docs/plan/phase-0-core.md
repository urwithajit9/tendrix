# Phase 0 — Core logic ✅

**Goal:** the hardware-independent logic that decides when to water and keeps
water safe, verified in simulation before any device exists.

**Result:** 4 crates, 43 tests, clippy clean. See `docs/DEVELOPMENT.md` for the
findings that changed the design.

| ID | Task | Spec | Status |
|---|---|---|---|
| P0-T01 | Cargo workspace, strict lints, CI workflow | — | ✅ |
| P0-T02 | Seed: types, Almanac (11 profiles), zones, modes | PRD-003, PRD-016 | ✅ |
| P0-T03 | Seed: watering decision (cycle & soak, windows, rain skip, heat boost, critical override, daily budget) | PRD-004…009 | ✅ |
| P0-T04 | Heartwood: safety state machine, guarantees 1–11 | SAF-002…005, 009, 020…025, 030, 032, 033 | ✅ |
| P0-T05 | Heartwood: randomized invariant tests (600k events per run, mutation-checked) | 10 §10.1 | ✅ |
| P0-T06 | Cambium: rules engine, notification dedupe, reply timeout | HUB-020 | ✅ |
| P0-T07 | Terrarium: soil/weather/plumbing model, faults, fixed-timer baseline, 3 scenarios, regression tests | 10 §10.2 | ✅ |
| P0-T08 | Genome draft `hub.proto` | PRO-001 | ✅ draft |

## Known gaps carried into Phase 1

* No external crates yet (the build sandbox had no crates.io access): no
  serde, no proptest, no protobuf codegen. → P1-T01, P1-T05
* `seed::msg` types are hand-written; they become the domain layer once Genome
  codegen exists. → P1-T05
* Crates use `std`; Solo mode needs `no_std + alloc`. → P1-T04
* Stale-sensor fallback not implemented. → P1-T02
* Daily budget is charged to the day a run started (runs across midnight count
  toward the earlier day). Acceptable; documented.
