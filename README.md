# Tendrix

Smart care for every garden, from windowsill to rooftop.

**New here?** Read [`docs/OVERVIEW.md`](docs/OVERVIEW.md) first: what Tendrix is,
how the five repositories fit together, with diagrams.

This repository is the Tendrix monorepo. Development has started with the
**hardware-independent core**: the logic that decides when to water and keeps
water from ever running unsafely. It is pure Rust with no external
dependencies, fully tested, and exercised end-to-end in a garden simulator.

## What's here (v0.1)

| Crate | Codename | What it does |
|---|---|---|
| `crates/seed` | **Seed** | Shared domain logic: plant profiles (Almanac), zones, modes (Watch / Ask / Auto), and the watering decision (cycle-and-soak, heat boost, bounded rain skip, windows, daily budget, stale-sensor fallback). Pure functions, no I/O, `no_std + alloc` capable. |
| `crates/heartwood` | **Heartwood** | Safety supervisor with final say over every valve and the water supply: run-time and daily limits, leak lockout, stuck-valve detection, no-flow, pump dry-run protection, frost guard, engine watchdog, restart safety (snapshot/restore), Guard and Stem liveness. |
| `crates/cambium` | **Cambium** | Rules engine: runs Seed's decision per zone, sends commands to Heartwood, keeps zone state in sync, deduplicates notifications. |
| `crates/terrarium` | **Terrarium** | Garden simulator: soil water balance, weather, plumbing and injected faults. Runs Cambium + Heartwood against a fixed irrigation timer. |
| `crates/genome` | **Genome** | Generated wire types (`prost`) and the validating conversions to and from Seed's domain types. |
| `crates/hub-common` | — | Shared hub-service plumbing: config loading and validation, MQTT bus, topics, logging, watchdog, shutdown, clock. |
| `crates/vein` | **Vein** | The local MQTT broker: Mosquitto's configuration, the ACLs that enforce SAF-001, and supervision. |
| `crates/rings` | **Rings** | Local history in SQLite: telemetry, actions and notifications, with hourly summaries and retention. |
| `crates/heartwood-svc` | — | The Heartwood process: leased Stem commands, ACK retries, and safety state that survives a crash. |
| `crates/cambium-svc` | — | The Cambium process: per-zone decisions, quiet hours, zones and approvals. |
| `genome/` | **Genome** | Protobuf message contracts (v1) — the source of truth for every repository. |

```
 sensors ──► Cambium ──(Command)──► Heartwood ──(Action)──► valves / supply
   (Seed decides)          ▲             │
                           └─(Action)────┘  notifications ──► person
```

## Quick start

Requires Rust 1.90+.

```sh
make check                                  # fmt, clippy and the tests
make dev                                    # a whole hub on this machine, in target/dev
make e2e                                    # the end-to-end suite, incl. the chaos test
make deb                                    # the installable package

cargo test --workspace                      # 777 tests, incl. randomized safety invariants
cargo deny check                            # licences, advisories, sources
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
| Sensor offline 96 h across a heatwave (capped fallback) | 26.7 / 66.7 | 1.3 / 25.8 | 0 / 0 | — |
| Hub crashes mid-run and during a leak lockout | 23.5 / 65.3 | 0 / 21.8 | 0 / 0 | 1.5 / 22.5 |
| Valve controller offline 2 h mid-run | 17.9 / 46.7 | 0 / 12.9 | 0 / 0 | — |
| Six days of wrong rain forecasts in a heatwave | 38.7 / 93.3 | 0 / 34.6 | 0.1 / 0 | — |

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
* **No external crates in the core by default.** `serde` is an optional feature
  (off by default, `no_std`-compatible). `prost` lives in `crates/genome`, not in
  the core crates, so the firmware keeps a dependency-free Seed.
  `proptest` is a dev-dependency only: it shrinks failures to a minimal
  reproduction, alongside the in-house PRNG sweep that covers far more ground.
* **Tests before the feature** (DEC-022). Test cases come from the spec
  requirement IDs; the implementation is written to satisfy them. A test is never
  rewritten to match what the code turned out to do.
* Strict lints: `unsafe` forbidden; `unwrap`, `expect`, `panic` and slice
  indexing warned outside tests. CI runs fmt, clippy `-D warnings`, tests (with
  and without all features), `cargo deny` and all Terrarium scenarios.

## Documentation

| Where | What |
|---|---|
| [`docs/OVERVIEW.md`](docs/OVERVIEW.md) | Start here: the project, its repositories and diagrams |
| [`docs/HARDWARE_REQUIREMENTS.md`](docs/HARDWARE_REQUIREMENTS.md) | What hardware an install needs, what it costs, and when it is worth it |
| [`docs/spec/`](docs/spec/README.md) | Technical specification (requirement IDs) |
| [`docs/plan/`](docs/plan/README.md) | Development phases and tasks |
| [`docs/DECISIONS.md`](docs/DECISIONS.md) | Decision log |
| [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md) | Findings so far |
| [`CLAUDE.md`](CLAUDE.md) | How to continue development (people and Claude) |

## Repositories

This is the main repository (Rust + all docs). The others, split by
toolchain (DEC-021): `tendrix-firmware` (ESP32-C6), `tendrix-app` (Flutter),
`tendrix-console` (React), `tendrix-ha` (Home Assistant). They use the shared
crates through the `core-vX.Y.Z` tags of this repository.

## License

* The hub, Canopy and everything not named below: GNU Affero General Public
  License 3.0 only, see [LICENSE](LICENSE).
* The shared crates (`seed`, `cambium`, `heartwood`, `genome`, `wire`,
  `command`) and the schema in `genome/`: Apache License 2.0, see
  [LICENSE-APACHE](LICENSE-APACHE).

The licenses cover the code, not the name Tendrix. Why these two: DEC-032.
