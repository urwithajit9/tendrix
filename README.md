# Tendrix

Smart care for every garden, from windowsill to rooftop.

This repository is the Tendrix monorepo. Development has started with the
**hardware-independent core**: the logic that decides when to water and keeps
water from ever running unsafely. It is pure Rust with no external
dependencies, fully tested, and exercised end-to-end in a garden simulator.

## What's here (v0.1)

| Crate | Codename | What it does |
|---|---|---|
| `crates/seed` | **Seed** | Shared domain logic: plant profiles (Almanac), zones, modes (Watch / Ask / Auto), and the watering decision (cycle-and-soak, heat boost, rain skip, windows, daily budget). Pure functions, no I/O. |
| `crates/heartwood` | **Heartwood** | Safety supervisor with final say over every valve and the water supply: run-time and daily limits, leak lockout, stuck-valve detection, no-flow, pump dry-run protection, frost guard, engine watchdog. |
| `crates/cambium` | **Cambium** | Rules engine: runs Seed's decision per zone, sends commands to Heartwood, keeps zone state in sync, deduplicates notifications. |
| `crates/terrarium` | **Terrarium** | Garden simulator: soil water balance, weather, plumbing and injected faults. Runs Cambium + Heartwood against a fixed irrigation timer. |
| `genome/` | **Genome** | Protobuf message contracts (draft v1). |

```
 sensors ──► Cambium ──(Command)──► Heartwood ──(Action)──► valves / supply
   (Seed decides)          ▲             │
                           └─(Action)────┘  notifications ──► person
```

## Quick start

Requires Rust 1.80+.

```sh
cargo test --workspace                      # 43 tests, incl. randomized safety invariants
cargo run --release -p tendrix-terrarium    # runs all scenarios, writes terrarium-out/
cargo run --release -p tendrix-terrarium -- --list
cargo run --release -p tendrix-terrarium -- faults --out /tmp/t
```

## Terrarium results (current build)

Values are *Tendrix / fixed daily timer* on identical virtual gardens.

| Scenario | Water used (L) | Water drained as waste (L) | Hours too dry | Spilled by faults (L) |
|---|---|---|---|---|
| Balcony, 12 pots, 14 summer days incl. heatwave | 44 / 135 | 0 / 70 | 0 / 0 | — |
| Indoor, 20 pots, 5 zones, pump + 15 L tank | 18 / 34 | 0 / 2.7 | 0 / 0 | — |
| Faults: burst fitting, sensor dropout, stuck valve | 40.5 / 100 | 0 / 40.5 | 0 / 0 | 1.5 / 22.5 |

The timer baseline is a generous but typical schedule, and most of the saving
comes from not overwatering, so a leaner timer would narrow the gap. The soil
model is a simple water balance for testing control logic, not a prediction
for a real garden.

## Design rules

* **Pure core.** Seed, Cambium and Heartwood never read clocks or touch
  hardware. `now` is always passed in, so every behaviour is reproducible.
* **Heartwood has the last word.** Nothing opens a valve except through
  Heartwood, and its guarantees are checked by randomized invariant tests
  over 600,000 events per run.
* **No external crates in the core (yet).** serde/prost are added behind
  features when Genome is frozen; proptest can replace the in-house PRNG.
* Strict lints: `unsafe` forbidden; `unwrap`, `expect`, `panic` and slice
  indexing warned outside tests. CI runs fmt, clippy `-D warnings`, tests and
  all Terrarium scenarios.

## Documentation

| Where | What |
|---|---|
| [`docs/spec/`](docs/spec/README.md) | Technical specification (requirement IDs) |
| [`docs/plan/`](docs/plan/README.md) | Development phases and tasks |
| [`docs/DECISIONS.md`](docs/DECISIONS.md) | Decision log |
| [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md) | Findings so far |
| [`docs/background/`](docs/background/README.md) | Proposal, feasibility, stack decision, naming |
| [`CLAUDE.md`](CLAUDE.md) | How to continue development (people and Claude) |
