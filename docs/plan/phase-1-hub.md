# Phase 1 — Grove Hub services

**Goal:** all hub services run as separate processes over a local MQTT broker,
driven by simulated devices, with the safety core in charge.

**Duration:** ~6 weeks (weeks 1–6). **Milestone:** M1.

**Exit criteria**
- [ ] `make e2e` starts Vein, Heartwood, Cambium, Rings, hub-api and devsim, and passes:
      normal watering cycle, leak shut-off < 2 s, stuck valve lockout, hub restart mid-run
- [ ] Every service restarts cleanly (kill -9 at random during e2e) without breaking any SAF requirement
- [ ] Runs on a Raspberry Pi 5 within NFR-001 (memory/CPU) and NFR-002 (boot)
- [ ] `docs/plan/traceability.md` updated for SAF-001, 010, 026, 031

---

### P1-T01 — Add serde and proptest; port invariant tests ✅
- **Spec:** 10 §10.1 · **Depends on:** — · **Size:** M · 🤖
- **Do:**
  - Add `serde` (derive) behind a `serde` feature to `seed` (all public types) and `heartwood` (`Config`, persisted state).
  - Add `proptest` as a dev-dependency; rewrite `invariants_hold_under_random_events` as a proptest strategy (keep the in-house PRNG test as a fast smoke test).
  - Add `cargo-deny` config (`deny.toml`): licences allowlist (MIT, Apache-2.0, BSD, ISC, Unicode, Zlib), advisories.
- **Result:** first task done under DEC-022, so the 12 round-trip tests were
  written and run before the derives existed. `serde` is an optional,
  non-default feature on `seed`, `heartwood` and `cambium`, and works with
  `--no-default-features` (`no_std + alloc`) as the firmware needs.
  `PlantProfile.key`/`.name` changed from `&'static str` to
  `Cow<'static, str>`: the built-in table stays borrowed in a `const`, but a
  user-edited profile can now be read back from the database or the API
  (PRD-016, spec 07 §7.3), which `&'static str` made impossible. The id types
  are `#[serde(transparent)]`, which is what lets `Config.expected_lpm` keep its
  `ValveId` map keys through JSON — SAF-025 scales every flow threshold from
  that map. The invariant test split into a generator and a checker: `run_script`
  holds the assertions and no randomness, while `random_script` (PRNG, 600,000
  events) and a proptest strategy both feed it. Tests: 63 by default, 75 with
  `--all-features`. CI gained `--all-features` test and clippy steps and a
  `deny` job.
- **Done when:**
  - [x] Proptest finds and shrinks a deliberately injected bug (verify locally, then revert)
  - [x] `cargo deny check` passes in CI

### P1-T02 — Stale-sensor fallback (DEC-011) ✅
- **Spec:** PRD-010, HUB-024, SAF-031 · **Depends on:** — · **Size:** M · 🤖
- **Do:**
  - In `seed::decide`, when the reading is stale **and** mode is Auto: water `pulse_s` at most once per watering window, only if `watered_on(day) < max_daily_s / 2`; return `Decision::Water { fallback: true, .. }` plus the `SensorStale` alert.
  - No fallback in Watch/Ask, or when no reading was ever received (`NoReading`).
  - Cambium: include `fallback` in `TickOutput.decisions`; notification text "watering on a safe schedule until the sensor is back".
  - Terrarium: new scenario `sensor-outage-heatwave` (basil sensor offline 96 h from day 4 06:00).
- **Result:** fallback pulses are ≥ 6 h apart (`FALLBACK_MIN_INTERVAL_S`), only inside windows, skip for rain, and are recorded only once Heartwood opens the valve (a `Busy` rejection retries). Auto zones get one combined "watering on a safe schedule" notification, repeated at most daily. Simulation: without fallback, basil is too dry for 17 h (96 h outage) to 60 h (144 h); with it, 0 h at a cost of 1–3 L drainage (`cargo run -p tendrix-terrarium --example fallback_compare`). Mutation check: removing the cap fails 5 tests.
- **Done when:**
  - [x] Unit tests: fallback once per window; cap at 50 %; not in Watch/Ask; not without any past reading
  - [x] Terrarium scenario: basil 0 h dry stress; fallback water ≤ 50 % of budget per day
  - [x] All existing tests still pass

### P1-T03 — Heartwood additions for the service ✅
- **Spec:** HUB-007, HUB-009, HUB-012, SAF-010, SAF-026 · **Depends on:** P1-T01 · **Size:** L · 🤖
- **Do:**
  - `Alarm::StemUnreachable { valve }`, `Alarm::StateLost`, `RejectReason::LeakSensingOffline`.
  - `Event::GuardOnline { sensor, online }`; track Guards; reject opens when all are offline.
  - `Heartwood::snapshot() -> SafetySnapshot` and `Heartwood::restore(cfg, snapshot)`: lockout, faults, per-valve daily usage, supply state. No valve is ever restored as open.
  - `Heartwood::start_locked(cfg, Alarm::StateLost)` for corrupt state.
  - Extend invariant tests: random snapshot/restore mid-sequence must preserve lockout and budgets.
- **Done when:**
  - [x] Invariants hold with restarts injected
  - [x] Unit tests for each new variant
- **Result:** `SafetySnapshot` also carries wet leak sensors (found by the invariant test: without them a lockout could be cleared after a restart while a sensor was still wet). With a frost guard, an unknown or > 1 h old air temperature now blocks new watering (also found by the invariant test: after a restart the frost guard was blind). `Event::ValveLink` handles unreachable Stems. Serialization of the snapshot waits for serde (P1-T01); the struct is plain data. Invariant test now injects ~1,900 restarts per config across 40 seeds; mutation checks on restore and Guard logic each fail ≥ 2 tests.

### P1-T04 — `no_std + alloc` core ✅
- **Spec:** DEC-012, FW-060, FW-063 · **Depends on:** P1-T01 · **Size:** M · 🤖
- **Do:**
  - `#![cfg_attr(not(feature = "std"), no_std)]` in seed, heartwood, cambium; `extern crate alloc`; `std` feature on by default.
  - Replace `std::collections` with `alloc::collections`, `String`/`Vec` from alloc; `format!` via `alloc::format!`.
  - Floats: avoid `f32` methods missing in core (`abs` is fine; check `max`, `clamp`) or use `libm`.
  - CI job: `cargo build -p tendrix-seed -p tendrix-heartwood -p tendrix-cambium --no-default-features --target riscv32imac-unknown-none-elf`.
- **Done when:**
  - [x] no_std build passes in CI for the RISC-V target — job `no-std-riscv`, and confirmed locally after installing the target
  - [x] Size report (`cargo bloat` or `size`) recorded in DEVELOPMENT.md
- **Result:** all three core crates build for `riscv32imac-unknown-none-elf` with
  `--no-default-features`, and with `--features serde`. Total `.text` is 48.4 KiB
  (50.5 KiB with serde) and — the more useful number — `.data` and `.bss` are
  **zero**: the crates hold no static state, so FW-063's 128 KB RAM budget is set
  by what the firmware allocates, not by the libraries. See DEVELOPMENT.md
  finding 18 for the per-crate table and the caveat that this is a pre-link upper
  bound; the authoritative figure needs a linked image (P2-T11).

### P1-T05 — Genome codegen ✅
- **Spec:** PRO-001…006 · **Depends on:** — · **Size:** L · 🤖
- **Do:**
  - Extend `genome/tendrix/v1/hub.proto` with PRO-006 messages; add `buf.yaml`, run `buf lint`.
  - `crates/genome`: `prost-build` (use `protoc-bin-vendored`) → `tendrix_genome::v1`.
  - `From`/`TryFrom` conversions between Genome types and `seed` domain types (seed stays proto-free).
  - Round-trip tests for every conversion.
- **Result:** all eight PRO-006 messages added, plus `SafetyState` (the 6.2 topic
  table needs it for retained `hub/safety/state`, and adding it now saves P1-T08
  a schema change and a retag) and `PlantProfile` (spec 6.7 `down/config` syncs
  profiles). `crates/genome` generates `tendrix_genome::v1` with `prost-build`
  and `protoc-bin-vendored`, so no machine needs a `protoc` installed.
  Conversions are asymmetric on purpose: outbound `From` is infallible, inbound
  `TryFrom` returns `DecodeError` for a missing submessage, an `UNSPECIFIED` or
  unknown enum value, an empty `oneof`, or an id that does not fit `u16`. That
  last one matters: ids are `uint32` on the wire, so truncating would open the
  wrong valve rather than failing. `Alarm.locks_out` is written on the wire for
  consumers that do not know every variant but is **recomputed** on receipt, so a
  sender cannot talk a hub out of a lockout. Mutation checks: silent id
  truncation fails 1 test, an unknown `CloseReason` defaulting to `Completed`
  fails 3, and dropping the DEC-011 `fallback` flag fails 2. Tests: 83 by
  default, 95 with `--all-features`.
- **Not converted here:** `Notification` and `CambiumCommand` have no `seed`
  equivalent (they are Cambium-level types) → P1-T09. `ValveCommand`/`ValveAck`/
  `SafetyState`/`DeviceInfo`/`Heartbeat` are driver- and service-level → P1-T08.
  The `.proto` definitions for all of them are in place, so neither task needs a
  schema change.
- **Done when:**
  - [x] Every `seed::msg` type round-trips through Genome losslessly (property test)
  - [x] `buf lint` passes; `buf breaking` wired in CI against `main`

### P1-T06 — `hub-common` ✅
- **Spec:** 02 §2.5, HUB paths · **Depends on:** P1-T05 · **Size:** M · 🤖
- **Do:** config loading (`serde` + `toml`, with validation errors that name the field), MQTT client wrapper over `rumqttc` (typed publish/subscribe of Genome messages, reconnect with backoff), `tracing` setup (journald + stdout), `sd_notify` ready/watchdog, graceful shutdown on SIGTERM, a `Clock` trait (real and fake).
- **Result:** `crates/hub-common` with `config`, `topics`, `bus`, `clock`,
  `telemetry`, `watchdog` and `shutdown`. 47 tests.
  - `config` loads spec 05 §5.1's example verbatim and returns a
    `HeartwoodSetup`: the `heartwood::Config` plus the valve wiring
    (valve → Stem output) the driver needs for HUB-005/006, which is not part of
    `Config`. Omitted limits keep the library defaults. Validation rejects a
    daily budget below one run, zero limits, duplicate valve ids, two valves on
    one Stem output, a master sharing a zone output, a pump or master site with
    no supply output, and a site id that would alter an MQTT topic — each naming
    the field.
  - `topics` builds every topic in spec 06 §6.2 in one place, because Vein's
    ACLs (PRO-030…033) are written against these exact strings. Parsing refuses
    another site's topics and a zone number that does not fit a `ZoneId`.
  - `bus` publishes and subscribes in domain types, restores subscriptions after
    a reconnect (clean sessions lose them) and backs off on failure.
- **Two things worth reading in DEVELOPMENT.md:** finding 19 (a subscribe that
  returns before the broker confirms loses messages — a 50 % flaky test that was
  an API defect, not a test defect) and finding 20 (`cargo deny` rejected the
  TLS stack `rumqttc`/`rumqttd` pull in by default; `hub-common` needs no TLS,
  and DEC-008's rumqttd choice for Vein now has a security dimension).
- **Done when:**
  - [x] Unit tests for config validation and topic building
  - [x] Integration test: two clients exchange a Genome message through an embedded broker

### P1-T07 — Vein (broker) ✅
- **Spec:** HUB-030…032, PRO-030…033 · **Depends on:** P1-T06 · **Size:** L · 🤖
- **Do:** `rumqttd` embedded; localhost listener with token auth for services; TLS listener with client certs for devices; ACL enforcement per PRO-030…033 (implement as an auth/ACL hook; if `rumqttd` can't enforce per-topic ACLs, fall back to Mosquitto + `acl_file` per DEC-008 and document).
- **The fallback was taken → DEC-023.** rumqttd 0.20 has `external_auth`
  (connect-time only) and `validate-tenant-prefix` (namespacing), and no
  publish/subscribe authorization hook at all, so it cannot express PRO-030.
  Vein is Mosquitto, configured and supervised by `tendrix-vein`.
- **Built so far (37 tests passing):**
  - `acl`: the rules from spec 06 §6.2 as data, a decision procedure, and the two
    rendered ACL files. Separate files per listener on purpose — a `pattern` rule
    applies to every client on its listener, so sharing one file would let a
    service inherit the device patterns.
  - `broker`: `mosquitto.conf` with `per_listener_settings`, a loopback service
    listener with token auth, a mutual-TLS device listener with
    `use_identity_as_username` (this is what makes `%u` mean the certificate's
    common name, and without it PRO-031 is unenforceable), capacity limits for
    HUB-032, and service credentials in Mosquitto's PBKDF2 `$7$` format —
    generated in-process so a hub needs no `mosquitto_passwd`.
  - `main`: renders config, persists credentials across restarts, supervises the
    broker, SIGTERM first so queued QoS 1 messages flush.
  - Mutation check: giving Cambium `dev/+/cmd` fails 3 tests.
- **The first real broker run found three things the model tests could not**
  (DEVELOPMENT.md findings 22–24): AppArmor confines Mosquitto to
  `/etc/mosquitto/**` so the deployed paths moved there; `max_connections` before
  the first `listener` configures the *default* listener and opened port 1883
  uninvited; and reserving ephemeral ports one at a time returns the same port
  twice. The ACL rules themselves were right the whole time — everything around
  them was wrong, which is the argument for this box being an integration test.
- `the_model_agrees_with_the_broker_on_every_case` compares `Acl::allows` with
  Mosquitto across 84 principal/topic pairs, so the fast model tests stay tied to
  what is actually enforced. 44 tests in the crate.
- **Prerequisite:** `sudo apt install mosquitto mosquitto-clients`. The
  enforcement tests fail with that instruction rather than skipping — they are
  the SAF-001 traceability entry.
- **Done when:**
  - [x] Tests: Cambium's client cannot publish to `dev/x/cmd`; a device cannot publish to another device's topics; anonymous rejected
  - [x] Load test: 200 clients, 50 msg/s for 10 min, reconnect storm; no QoS 1 loss

### P1-T08 — `heartwood-svc` ✅
- **Spec:** HUB-002…013 · **Depends on:** P1-T03, P1-T06, P1-T07 · **Size:** XL · 🤖
- **Do:** event loop (MQTT → `Event`s, 1 s tick), publish `Action`s then drive Stems with leases (open → lease 90 s, renew every 30 s), ACK tracking with retries → `StemUnreachable`, supply mapping, snapshot persistence (write temp + fsync + rename on every change), restore on start, SIGHUP reload rules, `hub/safety/state` retained publish, buzzer/LED via a `LocalAlarm` trait (no-op on laptops).
- **Result:** `crates/heartwood-svc`, 26 tests. Split so the hard parts are
  testable without a broker:
  - `driver` (HUB-005…007, PRO-020…023) is pure — `poll(now)` returns the
    commands to send and the events to feed back — so lease renewal, ACK
    retries and sequence numbering are tested at any speed. 90 s lease renewed
    every 30 s, which is PRO-023's "two missed renewals tolerated" expressed as
    arithmetic, and a test asserts that relationship rather than the constants
    alone. A retry reuses the same `seq`: a new number would let the Stem apply
    the command twice (PRO-021).
  - `state` (HUB-012, SAF-010) writes temp → fsync → rename, and syncs the
    directory so the rename itself is durable. **An unreadable state file starts
    the hub locked out**, not fresh: that is exactly the moment you cannot tell
    whether there was a leak. Mutation check: making it forgiving fails 2 tests.
  - `service` publishes every `Action` to `hub/action` *before* driving the
    hardware (HUB-003). If publishing fails it drives anyway — refusing to close
    a valve because the broker is unhappy is the wrong side to fail on.
  - Integration tests run a real broker with a fake Stem, so a command published
    to the wrong topic cannot pass.
- **HUB-010 (SIGHUP config reload): done later, as predicted.** It was
  deferred here because doing it properly means waiting until every valve is
  closed, which is easier to get right once `cambium-svc` exists to generate
  real traffic. It landed after P1-T16a: `crates/heartwood-svc/src/reload.rs`,
  13 unit tests on the decision plus an end-to-end case in
  `crates/devsim/tests/hub.rs` that defers a reload while a valve is really
  open — the only way to exercise rule 3.
- **Done when:**
  - [x] Integration tests with a fake Stem: lease renewals, missed ACKs, restart mid-run (no valve open after restart; budgets preserved)
  - [x] Corrupt state file ⇒ starts locked out with `StateLost`

### P1-T09 — `cambium-svc` ✅
- **Spec:** HUB-020…027 · **Depends on:** P1-T02, P1-T06 · **Size:** L · 🤖
- **Do:** 60 s tick + tick on new soil reading; `cambium.db` (SQLite via `sqlx`) for zones/state/approvals; `hub/cambium/cmd` handling (config, mode, approve, water now, hold/resume, away); quiet hours with summary; weather staleness (6 h); retained `hub/zone/<id>/state`; heartbeat every 10 s.
- **Result:** `crates/cambium-svc`, 38 tests.
  - `quiet` (HUB-025) is pure, so a whole night is a microsecond test. **A
    safety alarm is never held** — the feature exists so a dry basil does not
    wake someone at 03:00, and the moment it also swallows a leak alarm it has
    turned a courtesy into a hazard. Mutation check: making alarms holdable
    fails 2 tests.
  - `commands` (HUB-023) converts `CambiumCommand` off the wire and validates
    it — the Genome conversions P1-T05 deliberately left here. A manual run
    outside PRD-011's 1–15 minutes is refused rather than clamped, so the
    person is told.
  - `store` (HUB-026) keeps zones, state and approvals. Approvals expire after
    12 h *whether or not* the hub restarted; hold and away survive a restart,
    because a person who put the site on hold before leaving should not come
    home to a hub that resumed because it rebooted.
  - **"Water now" is a request, not an action.** It becomes an `OpenValve` for
    Heartwood with `source: User`, so every limit applies to a person as to
    automation (SAF-033). A test pins that, because Vein stops Cambium reaching
    a Stem but nothing stops Cambium *trying*.
- **A real bug the Done-when test caught:** see DEVELOPMENT.md finding 30. The
  quiet-hours summary would never have been delivered in production.
- **Genome gained `Notification.Summary`**, because HUB-025 says *one* summary
  and publishing the held notifications individually would mean a burst of
  pushes at 07:00 — the thing quiet hours exist to prevent.
- **Done when:**
  - [x] Integration tests for each `CambiumCommand`
  - [x] Quiet-hours test: 3 non-safety notifications at night → 1 summary at 07:00; safety alarm delivered immediately

### P1-T10 — `devsim`: simulated devices for the real hub ✅
- **Spec:** 10 §10.1 · **Depends on:** P1-T06, **P1-T08, P1-T09** · **Size:** L · 🤖
- **Dependency corrected (P1-T11 review):** the listed dependency was P1-T06
  alone, but both Done-when boxes measure a *running hub* — "hub + devsim
  reproduces `balcony-summer`" and "each fault endpoint triggers the expected
  alarm end-to-end" — which needs `heartwood-svc` and `cambium-svc`. devsim can
  be built earlier; it cannot be finished earlier.
- **Do:** binary that runs a Terrarium `World` in (optionally accelerated) real time and speaks MQTT like real devices: Root/Leaf/Guard telemetry, a fake Stem that honours leases, ACKs and flow, tank level. Fault injection via a small HTTP control API (`POST /faults/leak`, `/faults/stuck-valve`, `/faults/stem-offline`). Time acceleration ×60 for tests.
- **Built:** `crates/devsim` runs a Terrarium `World` and speaks MQTT as real
  devices do — Root soil, Guard leak, flow and tank telemetry, and a Stem that
  **honours leases properly**. A simulated valve that stayed open until told
  otherwise would never exercise the hub's lease renewal, and a bug there would
  surface only on real hardware, which is the class of bug this exists to catch.
  Fault injection over a small loopback HTTP API (`/faults/leak`,
  `/faults/stuck-valve`, `/faults/stem-offline`, `/repair`, `/status`).
- **4 of 6 end-to-end tests pass** against a real broker with Heartwood and
  Cambium unmodified: an injected leak locks the hub out (SAF-020), an offline
  Stem has its valve closed by the lease (HUB-007), a healthy garden raises no
  lockout and spills nothing, and watering never starts with no live Guard
  (SAF-026).
- **Harness ordering fixed** (findings 32–33). The world may only step when
  three things hold: every valve command has been applied, nothing is still
  crossing the broker, and no command is waiting for an acknowledgement —
  Heartwood's ACK timeout is 3 s and the clock jumps a minute per step, so
  anything outstanding looks like a silent Stem. Waiting on conditions instead
  of timeouts also made the suite dramatically faster.
  Spurious alarms went from a storm to **zero**; watering from 5 % of
  Terrarium's to **80 %**; the stuck-valve test now passes.
- **The volume criterion was changed deliberately (DEC-024).** The ±10 % match
  assumed an equivalence between an in-process simulator and a hub behind a
  message bus, and that does not hold: a decision reaches Heartwood a tick
  later, and with `max_concurrent = 1` that changes which zone wins a watering
  window. Ruled out by experiment, not assumed — running devsim at Terrarium's
  per-minute rate gives byte-identical totals, so it is not stale readings
  (finding 34). The hub keeps every zone out of dry stress, exactly matching
  Terrarium, on 80 % of the water. The box now measures that directly: per-zone
  plant health, no more water, no more drainage, no lockout, no latched faults,
  and a floor so a collapse in watering cannot pass as success.
- **6 of 6 pass.**
- **Done when:**
  - [x] Each fault endpoint triggers the expected alarm end-to-end — leak locks out (SAF-020), stem-offline closed by the lease (HUB-007), stuck valve caught (SAF-023)
  - [x] Running hub + devsim keeps the garden as well as Terrarium on no more water (DEC-024, replacing the ±10 % volume match)

### P1-T11 — Rings (history) ✅
- **Spec:** HUB-040…044 · **Depends on:** P1-T06 · **Size:** L · 🤖
- **Do:** subscribe and store; hourly aggregation job; retention job; query functions used by hub-api; upload cursors for Pollen.
- **Result:** `crates/rings`, SQLite via `sqlx`, 21 tests. The schema follows
  spec 05 §5.4, with `WITHOUT ROWID` on both reading tables — the primary key
  *is* the row, which drops the implicit rowid and a second index, and is most
  of why the storage budget is met so easily.
  - **Measured (HUB-044):** 1,051,200 readings over a simulated year for 20
    zones → **5.3 MiB**, against a 2 GB budget. A 30-day hourly query takes
    **1.2 ms** against a 100 ms budget (HUB-042).
  - Retention (HUB-041) deletes a raw reading **only once its hour has an
    aggregate row**. If the hourly job has not run, the raw rows stay and the
    disk grows — the better failure, since the alternative silently destroys
    history that was never summarised.
  - Re-recording the same `(sensor, kind, at)` replaces rather than appends, so
    a device retrying an unacknowledged report (FW-003) cannot skew an average.
  - Aggregation recomputes an hour from its raw rows, so running it twice —
    which a restarting hub will do — is harmless.
  - `ReadingKind` codes are fixed on disk and tested as such: a stored database
    outlives any one build, and renumbering would reinterpret a year of history.
- **Deliberately not here:** the MQTT subscriber loop. Rings' storage and query
  logic is testable on its own, and the wiring belongs with the other services
  in P1-T15; building it now would mean a service with nothing to subscribe to.
  **Landed with P1-T15** as `rings::subscriber` and the `tendrix-rings` binary.
- **Done when:**
  - [x] 1 simulated year for 20 zones at 10-min readings: DB < 2 GB, hourly query < 100 ms — 5.3 MiB, 1.2 ms

### P1-T12 — hub-api (local REST) ✅
- **Spec:** HUB-060…063 · **Depends on:** P1-T09, P1-T11 · **Size:** L · 🤖
- **Do:** `axum` over HTTPS (self-signed cert generated at first boot), mDNS advertisement, bearer tokens (pairing token table), endpoints mirroring 07 §7.4 under `/local/v1`, OpenAPI via `utoipa`.
- **Done when:**
  - [x] Contract tests shared with Canopy's API (same JSON shapes) — `crates/hub-api/src/dto.rs` is the shared module; 16 contract tests in `crates/hub-api/tests/api.rs`
  - [x] Water-now via API opens the fake Stem's valve within 1 s in e2e — `crates/devsim/tests/hub.rs`
- **Result:** `crates/hub-api`, 25 tests. The router and its state are in the
  library and TLS, mDNS and MQTT in the binary, so the contract tests drive real
  handlers with no sockets. Auth is a layer over a sub-router rather than a
  check per handler (a route on the wrong router is caught by the test that
  walks every path); tokens are stored as hashes, compared with `subtle`, and
  revocable one at a time. The OpenAPI document and the axum routes come from
  the same `#[utoipa::path]` registrations (`utoipa-axum`), so they cannot
  disagree. Closed a gap left by P1-T09: `hub/cambium/cmd` was subscribed but
  never decoded in the library — now `service::command_from`, used by both
  Cambium's binary and the e2e test (finding 35).

### P1-T13 — Trowel CLI (hub-side basics) ✅
- **Spec:** HUB-070…073 · **Depends on:** P1-T08, P1-T12 · **Size:** M · 🤖
- **Do:** `status`, `pair`, `flow-test <zone>` (writes `expected_lpm`), `logs`, `bundle` (redacted).
- **Done when:**
  - [x] `flow-test` against devsim sets expected flow within ±5 % — `crates/devsim/tests/hub.rs`
  - [x] `bundle` output contains no secrets (test with planted secrets) — six planted shapes, `crates/trowel/tests/bundle.rs`
- **Result:** `crates/trowel`, 25 tests. Runs on the hub as the service user
  and reads its files directly, because `pair` is what creates the first API
  token. Actuates nothing: `flow-test` asks Cambium for a run and Heartwood
  judges it (SAF-033), and the new `Service::Trowel` principal may write
  `hub/cambium/cmd` and read what `status` reports — not `hub/cmd`, since
  clearing a lockout needs the app's checklist (SAF-021).
  `bundle` is allowlist-first and redaction-second: files that are entirely
  secret are excluded rather than cleaned, and the databases are left out as
  personal data (SEC-020). `flow-test` excludes the fill period, uses the
  median, and reports *inconclusive* rather than writing a wrong
  `expected_lpm` — which scales Heartwood's flow thresholds (SAF-025).
  Also made the SAF-001 ACL tests enumerate from `Service::all()` instead of
  hand-written lists (finding 42), and fixed an `ETXTBSY` race in the Vein
  broker fixture that adding a principal woke up (finding 41).

### P1-T14 — New Terrarium scenarios ✅
- **Spec:** 10 §10.2 · **Depends on:** P1-T02, P1-T03 · **Size:** M · 🤖
- **Do:** `hub-restart`, `stem-unreachable`, `forecast-wrong` (library-level, using snapshot/restore and a lease model in `World`).
- **Done when:**
  - [x] All three scenarios have regression tests in `crates/terrarium/tests`
- **Result:** `World` now models Stem leases (outputs off 90 s after the link is lost). `hub-restart`: crash mid-run and during a leak lockout; lockout kept, no watering until repaired. `stem-unreachable`: valve physically closed within the lease; watering resumes when the Stem returns. `forecast-wrong` **found a design flaw**: repeated wrong rain forecasts left plants 79 h too dry. Fixed in Seed with `RAIN_SKIP_MAX_DEFICIT` (3 points): waiting for rain is allowed only while moisture is at most 3 points below the low end (now 0.1 h, and real-rain scenarios unchanged). Noted: one `StemUnreachable` notification per valve — grouping is a Cambium follow-up.

### P1-T15 — End-to-end harness and packaging ✅
- **Spec:** 02 §2.5, SEC-006 · **Depends on:** P1-T07…T12 · **Size:** L · 🤖
- **Do:** `Makefile` targets `dev`, `e2e`; e2e test in Rust or Python driving devsim faults and asserting on `hub/action`; systemd units with sandboxing; `.deb` packaging (`cargo-deb`) for Raspberry Pi OS (aarch64); cross-compilation in CI (`cross` or `cargo zigbuild`).
- **Done when:**
  - [x] `make e2e` green in CI — a new `e2e` job; SAF-001 against a real broker, a whole hub against devsim, then the chaos test
  - [x] Chaos test: random `kill -9` of services during e2e; no SAF violation — `crates/devsim/tests/chaos.rs`
- **Result:** One `.deb` (`crates/hub-package`) with every service, its unit and
  its user; `make dev`, `make e2e`, `make deb`, `make deb-arm64`. Also the Rings
  service binary, which P1-T11 deferred here.
  The units are checked by `crates/hub-common/tests/units.rs` against spec 02
  §2.5 and SEC-006 — each service its own user, the full sandbox, and write
  access to *only* its own state directory.
  **`make dev` found four faults that made the packaged hub unstartable**
  (finding 43): Vein wrote its broker config where AppArmor forbids it; a fresh
  hub's broker could not start because the device listener named a certificate
  authority that does not exist until P3-T04; no service could authenticate
  because nothing gave it a token; and `trowel status` answered about whichever
  broker happened to be on 1883. Every one was covered by a test that supplied
  something the deployment does not.
  The chaos test needed two rewrites before it tested anything (finding 44): the
  first opened no valve at all and passed, and the second never left Heartwood
  dead long enough for a Stem lease to matter — a Devsim mutated to ignore
  leases outright still passed it.

### P1-T16a — Prove the package installs and runs ✅ (on a dev machine) / ⬜ (on a Pi) 👤
- **Spec:** 02 §2.5, SEC-006, HUB-060, HUB-072 · **Depends on:** P1-T15 · **Size:** S · 👤 needs any arm64 Pi
- **Do:** run `sudo scripts/hub-smoke-test.sh --deb <package>` on a Raspberry Pi
  running 64-bit Raspberry Pi OS, and attach the report it writes.
- **Why it is separate from T16b:** this asks "does the package produce a
  working hub?", which is architecture-portable — every fault that made the
  first package unstartable (finding 43) was of that kind, and none was
  Pi-5-specific. So it can be done on **a Pi 4 that is already to hand**,
  today, rather than waiting on hardware. It is also the first time the
  aarch64 cross-build is run anywhere but CI.
- **Deliberately not here:** any measurement. NFR-001's budget is specified on
  a CM5 with 4 GB (HW-040) and NFR-002's boot time is dominated by eMMC/NVMe,
  so numbers from another board would be filed against hardware that will
  never ship. The script prints a few for sanity and marks them as such.
- **Done when:**
  - [x] The script passes with no failures — 51 checks, amd64 development machine
  - [ ] The same, on a Raspberry Pi running 64-bit Raspberry Pi OS, with the arm64 package from CI
- **Result so far:** five bugs in five rounds, every one of which would have
  made a packaged hub unstartable and none of which any test in the workspace
  could see (finding 46). The architecture gate compares the machine against
  the *package*, so the whole thing was rehearsed on amd64 before any
  hardware was involved — which is where all five were found.
  Still open: the arm64 run. The cross-build has only ever happened in CI.

### P1-T16b — Measure on the target hardware 👤 ⬜
- **Spec:** NFR-001, NFR-002 · **Depends on:** P1-T16a · **Size:** S · 👤 needs a Pi 5 (HW-040's pilot) or a CM5
- **Do:** install the `.deb`, run devsim on a laptop pointing at the Pi, measure RAM/CPU over 24 h and cold boot to "irrigation safe".
- **Note the platform.** HW-040 makes a Grove Hub a CM5 (4 GB, eMMC) on a
  Tendrix carrier, with a Pi 5 + NVMe as the pilot. A Pi 4 is a different
  SoC (BCM2711/A72, no RP1), has no RTC (HW-042) and boots from SD, so its
  numbers answer a different question — see the private prototype-parts notes.
- **Done when:**
  - [ ] Numbers recorded in `docs/DEVELOPMENT.md`; within NFR limits or an issue opened
  - [ ] The board, storage and OS they were measured on are recorded beside them
