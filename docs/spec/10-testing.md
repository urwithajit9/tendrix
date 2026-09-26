# 10 — Testing & acceptance

## 10.0 Test-first (DEC-022)

Test cases are written **before** the implementation, from the requirement IDs in
this specification. The requirement is the thing under test; the code is what
gets changed until the test passes. When a test and the implementation disagree,
the specification decides — either the code is fixed, or the requirement is
changed deliberately and the change is recorded. Tests are never weakened,
ignored or rewritten to describe what the code already does.

## 10.1 Test levels

| Level | Where | Tools | Runs |
|---|---|---|---|
| Unit | Every crate | `cargo test` / `cargo nextest` | Every push |
| Invariant / property | `heartwood`, `seed` | In-house PRNG today → `proptest` (P1) | Every push |
| Simulation | `crates/terrarium` | Scenario regression tests | Every push |
| Service integration | Hub services + Vein in-process | `tokio` tests with an embedded broker; fake Stem and fake devices | Every push |
| Fuzz | Genome decoders, frame parsers | `cargo fuzz` | Nightly |
| Firmware on target | ESP32-C6 dev boards | `probe-rs`, `embedded-test`, `defmt` | Nightly on a lab runner |
| Hardware-in-the-loop | **Nursery** rig | Python `pytest` driving a real hub, Stem, valve, flow meter, soil probe in a tray | Nightly + before release |
| Cloud | `canopy-*` | `sqlx` test databases, API contract tests from OpenAPI | Every push |
| App | Flutter / React | Widget tests, integration tests against a local Canopy + simulated hub | Every push |
| Field pilot | Real homes | Telemetry review, weekly check-ins | Phase 5 |

## 10.2 Terrarium scenarios

| Scenario | Checks | Status |
|---|---|---|
| `balcony-summer` | No dry/waterlogged hours, ≥ 20 % less water than the timer, no notifications | ✅ |
| `indoor-20-plants` | Same, plus no pump dry-run | ✅ |
| `faults` | Leak, sensor dropout and stuck valve all reported; spill < 3 L | ✅ |
| `sensor-outage-heatwave` | Stale-sensor fallback keeps basil out of dry stress during a 96 h outage across a heatwave, within 50 % budget; without fallback basil is dry ≥ 1 h | ✅ |
| `hub-restart` | Hub restarts mid-watering and during a lockout; no valve exceeds its limits; lockout kept; no watering until repaired | ✅ |
| `stem-unreachable` | Stem drops off Wi-Fi mid-run; lease closes the valve within 90 s; alarm raised; watering resumes | ✅ |
| `solo-sprout` | Sprout topology with Solo Stem, 2 zones, tank | ⬜ (P2) |
| `forecast-wrong` | Rain forecast every day of a heatwave that never comes; ≤ 1 h dry stress in total | ✅ |

## 10.3 Nursery (hardware-in-the-loop)

Rig: Grove Hub (or Pi 5), Stem-6, 2 × 12 V NC valves, master valve, low-flow
meter, pump + 10 L tank with level sensor, 2 Root probes in pots of potting mix,
1 Guard on a tray, a relay to simulate a stuck valve (bypass line), and a
controllable water spill onto the Guard pad.

| Test | Pass criteria |
|---|---|
| Normal cycle | Pot moisture rises into the target band; flow within ±20 % of expected |
| Leak | Spill → all valves closed and supply off within 2 s; lockout shown in app |
| Stuck valve | Bypass open after close → `UnexpectedFlow` lockout within 90 s |
| Hub power cut mid-run | Valve closes within the lease (≤ 90 s); state restored after boot |
| Stem firmware hang (debug command) | Hardware watchdog resets; outputs off within 2 s |
| Tank empty | Pump never runs dry > 5 s |

## 10.4 Release acceptance (v1)

| Gate | Criteria |
|---|---|
| Code | All tests green; clippy `-D warnings`; no `cargo deny` advisories |
| Safety | Every SAF requirement has a named passing test (traceability table in `docs/plan/traceability.md`) |
| Performance | NFR-001…007 measured on target hardware and recorded |
| Pilot | ≥ 10 Garden and ≥ 5 Sprout homes for 4 weeks: zero water-damage incidents, ≥ 95 % sensor uptime, no plant loss attributable to Tendrix, setup ≤ 30 min without help in ≥ 80 % of homes |
| Security | External review of provisioning, Vein ACLs and cloud auth; no open high/critical findings |
