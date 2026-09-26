# CLAUDE.md — working on Tendrix

Guidance for Claude (and people) continuing development in this repository.

## What Tendrix is

Smart watering and plant monitoring for homes, balconies and small gardens,
from a few pots (Sprout) to a whole-home garden (Garden). Rust-first, with a
pure safety-critical core. Start with:

1. `docs/spec/README.md` — the specification (requirement IDs like `SAF-020`).
2. `docs/plan/README.md` — phases, milestones and task conventions.
3. `docs/DECISIONS.md` — decisions already made; don't reopen them silently.
4. `docs/DEVELOPMENT.md` — findings so far and why the design looks like it does.

## Current state

* **Phase 0 is done**: `crates/seed`, `crates/heartwood`, `crates/cambium`,
  `crates/terrarium` (62 tests).
* **Phase 1 progress:** P1-T02 ✅, P1-T03 ✅, P1-T14 ✅, P1-T04 🔄 (confirm the
  `no-std-riscv` CI job). These were done in a sandbox without crates.io, so
  nothing uses external crates yet.
* **Next (needs crates.io):** P1-T01 (serde, proptest, cargo-deny) → P1-T05
  (Genome codegen) → P1-T06 → P1-T07 → P1-T10 → P1-T08 → P1-T09 → P1-T11 →
  P1-T12 → P1-T13 → P1-T15.
* Phases 2 (firmware) and 3 (cloud) can start in parallel once P1-T05 is done.

## How to pick up a task

1. Open the phase file, pick the first `⬜` task whose dependencies are `✅`
   and which is marked 🤖 (Claude-ready). 👤 tasks need the owner.
2. Mark it `🔄` in the phase file.
3. Read the spec requirements it lists. If the spec is unclear or wrong, stop
   and ask the owner, or propose a spec change in the same PR. Don't guess on
   anything tagged `SAF-`.
4. Implement with tests. Every **Done when** box must be satisfied.
5. Run the checks below. Update the task to `✅`, tick its boxes, update
   `docs/plan/traceability.md` if safety tests changed, and note any new
   finding in `docs/DEVELOPMENT.md`.
6. One task per branch/PR where possible: `p1-t02-stale-fallback`.

## Commands

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run --release -p tendrix-terrarium            # simulator report → terrarium-out/
cargo run --release -p tendrix-terrarium -- --list
```

All four must pass before a task is done. CI (`.github/workflows/ci.yml`) runs
the same.

## Rules

### Safety (non-negotiable)
* Nothing may open a valve or start a pump except through **Heartwood**. No
  shortcuts in services, tools, tests helpers that ship, or integrations.
* Any change to Heartwood, Seed decisions or Stem firmware needs a test that
  fails without the change, and the randomized invariant test must still pass.
* Never weaken a limit (run time, daily budget, lockout rules, leases) to make
  a test or feature work. If a limit seems wrong, raise it with the owner.
* When in doubt, fail closed: valves closed, supply off, notify the person.

### Code
* Core crates (`seed`, `heartwood`, `cambium`) stay pure: no I/O, no clocks, no
  threads, no randomness; `now` is always a parameter. They must keep building
  with `--no-default-features` for `no_std + alloc` once P1-T04 lands.
* Library crates and their service binaries stay separate (`heartwood` vs `heartwood-svc`).
* Workspace lints are strict: `unsafe` forbidden; `unwrap`/`expect`/`panic`/
  slice indexing warned outside tests (Terrarium relaxes some; it never ships).
* Errors: `thiserror` in libraries, `anyhow` only in binaries.
* Logging: `tracing`. Never log secrets.
* Names follow `docs/background/Tendrix_Naming_Guide.md` (Seed, Heartwood,
  Cambium, Vein, Rings, Pollen, Graft, Trowel, Terrarium, Nursery, Canopy).
* Keep `README.md` numbers (tests, Terrarium results) accurate when they change.

### Git
* **Do not add `Co-Authored-By`, "Generated with …", or any AI attribution to
  commit messages or PR descriptions** (DEC-019).
* Commit author: `urwithajit9 <urwithajit9@gmail.com>`.
* Commit messages: imperative subject ≤ 72 chars, mention the task ID
  (e.g. `P1-T02: add capped stale-sensor fallback`), body explains why.

### Scope
* No certification or region-specific work (DEC-014).
* Canopy is self-hosted with Docker Compose (DEC-015); no cloud-vendor-specific services.
* Don't start Phase 7 items without a spec section.

## Things only the owner can do (👤)

Buying and flashing hardware, power measurements, bench and HIL tests on real
devices, PCB design, VPS/domain/DNS, Firebase and Apple developer accounts,
horticulture review of the Almanac, running the pilot. Prepare everything
around these (scripts, checklists, test code) so the owner's part is short.

## Repositories (DEC-021)

| Repository | Language | What |
|---|---|---|
| `urwithajit9/tendrix` (this one) | Rust | Core crates, hub, cloud, simulator, Genome `.proto`, infra, **all docs** |
| `urwithajit9/tendrix-firmware` | Embedded Rust | ESP32-C6 firmware (Phase 2) |
| `urwithajit9/tendrix-app` | Flutter | Mobile app (Phase 4) |
| `urwithajit9/tendrix-console` | React / TS | Web console (Phase 4) |
| `urwithajit9/tendrix-ha` | Python | Home Assistant integration (Phase 4) |

* The spec, plan and decisions live **only here**; other repositories link to them.
* Shared crates (`seed`, `heartwood`, `cambium`) and Genome `.proto` files are
  changed **only here** and released with a `core-vX.Y.Z` tag. Other
  repositories depend on a tag; they never copy and edit shared code.
* After changing shared crates or `.proto` files: bump the version, tag
  `core-vX.Y.Z`, then update the tag in the dependent repositories.

See `docs/spec/02-architecture.md` §2.6 for the layout of this repository. ✅ exists today: `crates/{seed,heartwood,cambium,terrarium}`,
`genome/tendrix/v1/hub.proto` (draft), `docs/`, CI workflow.
