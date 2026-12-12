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
  `crates/terrarium`. The workspace is at **777 tests**.
* **Phase 1 progress:** P1-T01 ✅, P1-T02 ✅, P1-T03 ✅, P1-T04 ✅, P1-T05 ✅,
  P1-T06 ✅, P1-T07 ✅, P1-T08 ✅, P1-T09 ✅, P1-T10 ✅, P1-T11 ✅, P1-T12 ✅,
  P1-T13 ✅, P1-T14 ✅, P1-T15 ✅. **SAF-001 is now enforced and verified against
  a real broker**, not just by convention (DEC-023).
* crates.io is reachable again, so DEC-007 no longer blocks anything. `serde`
  (optional feature), `proptest` (dev-dependency), `cargo-deny` and Genome
  codegen (`crates/genome`, prost) are in.
* **Next:** P1-T16a on a Pi — `scripts/hub-smoke-test.sh` passes 51/51 on an
  amd64 development machine; the arm64 package from CI has still never been
  run on hardware (👤, a Pi 4 will do). Then P1-T16b, the NFR measurements,
  which need the Pi 5 or CM5 of HW-040. Phase 1 is otherwise complete.
  **Run `make dev` or the smoke test before believing a change works on a
  hub**: five bugs that no test in the workspace could see came out of doing
  that once (DEVELOPMENT.md finding 46).
  HUB-010 (SIGHUP reload) is done. The workspace is at 0.2.0, for the
  `core-v0.2.0` tag (👤 pushes it; `release.yml` then publishes the release).
* **Phase 2 has started**, in `tendrix-firmware`. P2-T01 ✅ (five device
  images build and link for the ESP32-C6; CI has its `CORE_REPO_TOKEN`).
  P2-T04 and P2-T05 🔄: `fw-common` holds the shared logic with 85 host
  tests — button, LED, OTA deadline, identity, battery, the ESP-NOW frame,
  accept/retry, backlog, pairing. **Everything left in both needs
  hardware**: the flash/ADC/GPIO/radio bindings, OTA rollback on a board,
  and pairing between two boards.
* **Phase 3 has started** and needs no hardware at all. P3-T01 ✅ and
  P3-T02 ✅: `infra/canopy/docker-compose.yml` brings up EMQX,
  PostgreSQL+TimescaleDB, three Rust services and Caddy, all healthy
  (`make canopy-dev`, `make canopy-check` — 29 checks against the running
  stack). `crates/canopy-common` holds what the services share (config,
  `/healthz`, `/metrics`), `crates/canopy-db` holds the schema, migrations
  and queries. P3-T03 ✅ added `/v1/auth/*` — accounts, argon2id, EdDSA
  access tokens, rotating refresh tokens with replay detection, rate
  limits — behind Caddy. P3-T04 ✅ added the device CA, claim tokens,
  `POST /v1/devices/enroll` and EMQX mTLS: a device certificate can
  publish and subscribe under `canopy/<its site>/` and nowhere else,
  proved against the real broker by `make canopy-check` (48 checks).
  P3-T05 ✅ added ingest: EMQX's rule engine forwards every
  `canopy/+/up/#` message to `canopy-ingest`, which decodes the protobuf
  and writes to TimescaleDB (CLD-009 — an MQTT client of its own would
  need a TLS stack `cargo deny` refuses). `canopy-workers` still does
  nothing. P3-T06 ✅ served spec 07 §7.4: sites, zones, members,
  profiles, history, the six commands and the OpenAPI document, with
  §7.4's roles. The shared wire shapes moved to `crates/wire`
  (DEC-025 amended). P3-T07 🔄 did the cloud half: `crates/command`
  signs and verifies, `canopy-workers` publishes to `down/cmd` through
  EMQX's HTTP API, and a `CommandOutcome` on `up/event` closes the row
  out. **P3-T07 ✅ (11 Dec):** `make canopy-check` runs the real
  `tendrix-pollen` and Vein, and the running hub refuses unsigned, tampered
  and expired commands (DEVELOPMENT.md finding 57: until then, no command
  had ever reached Cambium).
  P3-T08 🔄 started Pollen, which now has both pure decision halves:
  `downlink` verifies a command, refuses replays and routes to Cambium
  or Heartwood; `uplink` batches telemetry (HUB-051) and paces the
  replay (HUB-052). Its second Done-when box is ticked — Pollen cannot
  publish to `dev/+/cmd`, proved against a real Mosquitto; and
  `replay` wires Rings to the uplink, so the 24 h offline replay box is
  ticked against a real database rather than a fixture. Rings gained a
  `(ts, sensor, kind)` index, a reading cursor and `reading_backfill`
  — a time-ordered cursor cannot see a reading written behind it, and
  FW-003 produces exactly that. **The transport is settled (DEC-027)**
  — `mqtt-protocol-core` over the workspace's own rustls, because
  `rumqttc` 0.24 and 0.25 both fail `cargo deny`. `session` is the
  state machine over it: clean-start CONNECT, subscribe to
  `canopy/<site>/down/cmd`, publish only under `canopy/<site>/up/…`,
  keepalive, and backoff capped at 60 s that resets on a session that
  worked. It owns no socket and no clock. `tls` pins Canopy's root and
  presents the device certificate, proved by a real TLS 1.3 handshake
  against a `rustls` server over a duplex; `link` is the loop that
  joins session, uplink, replay and socket, driven in tests by a fake
  broker. `weather` does HUB-054: the retained outlook from
  `down/weather`, passed through verbatim for `hub/weather`, with the
  stale, future-dated and not-newer ones refused. **P3-T08 is done**:
  `make canopy-check` (68 checks) now runs Pollen's own TLS, session
  and uplink against the real EMQX with a P3-T04 device certificate,
  verifying the server's name rather than passing `--insecure`.
  **P3-T08b** then built the service that was missing: `crates/pollen-svc`
  (`tendrix-pollen`), `canopy.toml`, the unit, the user, the packaging.
  Two pumps facing each other as two tasks, joined by channels — `Link`
  holds Canopy's broker, the relay task holds the hub's, and neither
  locks the other's state. It opens no valve: a command is
  signature-checked and published for Heartwood or Cambium, and SAF-001
  stays Vein's ACL. Pollen is **the second writer to `rings.db`** (the
  upload cursor) and **the only hub service that reaches the internet**,
  both stated in the unit. **`trowel enrol`** joins a hub to Canopy:
  key, CSR, one POST, and the four files Pollen needs. Canopy now
  returns the **root** at enrolment — a hub pinning the intermediate
  would break on the rotation intermediates exist to allow — and that
  call is the only place in Tendrix that trusts the public PKI, which
  is why plain HTTP is refused anywhere but loopback. A second
  enrolment is refused rather than overwriting a working identity.
  `make canopy-check` is **75 checks** and runs the whole path: enrol,
  then connect with what enrolment wrote.
  P3-T09 ✅ added the weather sweep to `canopy-workers`: Open-Meteo per
  site, retained on `canopy/<site>/down/weather`. **An outage publishes
  nothing and an unchanged forecast publishes nothing** — the retained
  message keeps its own `at`, which is what HUB-027 ages it by, so a
  republished cache would be a forecast that never goes stale. The
  sweep runs every minute and fetches per site hourly, because an
  hourly sweep left a newly created site with no outlook for most of an
  hour. **The outlook check is the only one in `canopy-check` that
  depends on a third party**, so it is gated on Open-Meteo answering.
* **HUB-027 now ages the forecast, not the message.** It used to time
  from when Cambium received the outlook, so a retained `hub/weather`
  was re-stamped fresh on every restart and a week-old forecast read as
  current. `Incoming::weather()` returns `(outlook, Option<Ts>)` and
  `publish_weather` takes the forecast time as an argument;
  `From<WeatherOutlook> for v1::WeatherOutlook` is **gone**, because it
  could only invent that field and used to fill in `at: 0`. An outlook
  with no timestamp, or one dated more than five minutes ahead, is
  unknown. **Whatever publishes Pollen's outlooks to `hub/weather` must
  use `publish_raw` with the bytes Pollen hands over** — `publish_weather`
  re-encodes from the domain type and would drop any field this build
  does not know.
* **`wire::Event.body_b64` is a known gap in HUB-063**: the hub puts
  protobuf in it, Canopy puts base64 of JSON. A client cannot decode
  both the same way. It needs a decision, not a patch.
* **Two things are waiting on you, not on code.** Genome gained
  `TelemetryBatch` and `CloudEvent` in P3-T05, so the `core-v0.2.0`
  tag is needed before the firmware can use them (DEC-021).
  And P3-T05's throughput box names the *reference VPS*: measured here
  at 2,265 msg/s, but only P3-T12 can tick it.
* **`canopy-api ca-init` runs once before the stack**, and writes
  `root.key`, which an owner is told to move off the machine. EMQX cannot
  start without the chain, and canopy-api refuses to invent an authority
  on a machine that may be live.
* Two things in Canopy are deliberately absent and will bite if forgotten:
  **SMTP** (links go to `canopy-api`'s log; a set `CANOPY_SMTP_URL` refuses
  to start — P3-T12) and **TOTP** (CLD-012, priority S).
* **CI's nightly schedule is paused** (2026-12-07, to save Actions
  minutes); `workflow_dispatch` runs the whole workflow, `nightly` job
  included, from the Actions tab. Uncomment `schedule:` in `ci.yml` to
  resume. **Tests must not guess `target/` paths**: newer Cargo moved test
  executables to `target/<profile>/build/<pkg>/<hash>/` — use
  `CARGO_BIN_EXE_<name>` for a package's own binary (DEVELOPMENT.md
  finding 54).
* **MSRV is 1.90**, and CI's `msrv` job now checks it. It said 1.80 until
  P3-T01 and had been untrue for months, because every job used `stable`
  (DEVELOPMENT.md finding 50).

## Before you write code

[`docs/notes/`](docs/notes/README.md) holds the cross-cutting lessons, kept
apart from `DEVELOPMENT.md` because they are meant to be read first rather
than consulted after something breaks: verification gaps between here and CI,
checks that cannot fail, how to read a surviving mutation, and retained state
and time.

The standing decisions most often re-litigated by accident:

1. **One TLS stack, ours** (DEC-027). `mqtt-protocol-core` over the
   workspace's `rustls` 0.23; never an MQTT crate's bundled stack, and never
   `rustls-pemfile`. `rumqttc` 0.24 and 0.25 both fail `cargo deny`.
2. **Rings is the only source of readings for the uplink.** A parallel live
   path would send every reading twice, because nothing would advance the
   upload cursor past what it had sent.
3. **The upload cursor moves after the broker takes the batch, never before**,
   and a retained message keeps its own timestamp — HUB-027 ages a forecast by
   the `at` inside it, so republishing a cache makes it permanently young.
4. **Pollen opens no valve.** SAF-001 is Vein's ACL refusing it `dev/+/cmd`;
   that rule is deliberately not restated in the service.
5. **`cmd | grep -q` is unsound under `set -o pipefail`** and silently inverts
   the SEC-008 secret checks. `scripts/canopy-smoke-test.sh` has a `contains()`
   helper; do not reintroduce the pipe.

A session handoff may also exist in `.claude-handoff/` — **untracked and local
to this machine**, so it is there after a session, not after a fresh clone.

## How to pick up a task

1. Open the phase file, pick the first `⬜` task whose dependencies are `✅`
   and which is marked 🤖 (Claude-ready). 👤 tasks need the owner.
2. Mark it `🔄` in the phase file.
3. Read the spec requirements it lists. If the spec is unclear or wrong, stop
   and ask the owner, or propose a spec change in the same PR. Don't guess on
   anything tagged `SAF-`.
4. **Write the tests first** (DEC-022), from those requirements, and run them:
   they must fail for the right reason before you write any implementation.
5. Implement until they pass. Every **Done when** box must be satisfied.
6. Run the checks below. Update the task to `✅`, tick its boxes, update
   `docs/plan/traceability.md` if safety tests changed, and note any new
   finding in `docs/DEVELOPMENT.md`.
7. One task per branch/PR where possible: `p1-t02-stale-fallback`.

## Commands

`make help` lists everything below; `make check` is fmt, clippy and tests,
and `make dev` runs a whole hub on this machine (which is how P1-T15 found
four faults that no unit test could — DEVELOPMENT.md finding 43).

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
cargo test --workspace --all-features               # feature-gated tests (serde)
eval "$(./scripts/canopy-test-db.sh)"               # the canopy-db tests need a real one
cargo deny check                                    # licences, advisories, sources
cargo run --release -p tendrix-terrarium            # simulator report → terrarium-out/
cargo run --release -p tendrix-terrarium -- --list
(cd genome && buf lint)                             # wire contracts (PRO-005)
make canopy-check                                   # the cloud stack, really started
```

`make canopy-check` needs Docker. Like the hub's `make dev`, it is the only
thing that answers "does the deployment work?" — the compose file's own tests
(`crates/canopy-common/tests/compose.rs`) all passed on a stack with two
containers misconfigured (finding 51).

The `canopy-db` tests need a real PostgreSQL with TimescaleDB and **fail with
that instruction rather than skipping**, for the same reason the Vein tests
need a real broker: hypertables, continuous aggregates and retention jobs are
behaviour of the server. `cargo sqlx prepare` updates `.sqlx/` after changing
a `query!`, and CI builds with `SQLX_OFFLINE=true` so a stale cache fails.

One-time setup: the Vein enforcement tests run a real broker, so they need

```sh
sudo apt install mosquitto mosquitto-clients
```

They fail with that instruction rather than skipping — they are the traceability
entry for SAF-001, and a test that passes when its dependency is absent proves
nothing.

All of them must pass before a task is done. `--all-features` is not optional:
a test file behind `#![cfg(feature = "…")]` compiles to an empty binary and
reports success when its feature is off (DEVELOPMENT.md finding 14). CI (`.github/workflows/ci.yml`) runs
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

### Tests (DEC-022)
* **Tests come before the feature.** Derive them from the spec requirement IDs
  the task lists, not from the code you are about to write. Run them and watch
  them fail first — a test that has never failed has proven nothing.
* **Tests encode the requirement, not the implementation.** When a test and the
  code disagree, the spec decides: fix the code, or change the spec on purpose
  in the same PR and say why. Never adjust a test to match whatever the code
  turned out to do.
* Never weaken, `#[ignore]` or delete a test to get a green build. If a test
  looks wrong, raise it with the owner. For `SAF-` requirements this is not
  negotiable: `docs/plan/traceability.md` must always name a test that fails
  without the behaviour.
* Name tests after the behaviour they pin down
  (`fallback_never_exceeds_half_the_daily_budget`), not after the function.
* Prove the test has teeth: for safety and decision logic, check that reverting
  the behaviour breaks it (the "mutation check" noted in the phase files).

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

See `docs/spec/02-architecture.md` §2.6 for the layout of this repository.
✅ exists today: `crates/{seed,heartwood,cambium,genome,hub-common,vein,rings,heartwood-svc,cambium-svc,hub-api,trowel,hub-package,devsim,terrarium}`,
`crates/{wire,command,pollen,canopy-common,canopy-db,canopy-api,canopy-ingest,canopy-workers}`,
`Makefile`, `packaging/{systemd,config,maintainer}`, `infra/canopy/`, `scripts/`,
`genome/tendrix/v1/hub.proto` + `buf.yaml`, `deny.toml`, `docs/`, CI workflow.
