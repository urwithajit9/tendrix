# Decision log

Decisions that shape Tendrix. Add new entries at the end; never renumber.
To change a decision, add a new entry that supersedes the old one.

| ID | Date | Decision | Status |
|---|---|---|---|
| DEC-001 | 2026-09-26 | Rust is the primary language (firmware, hub, cloud, shared core) | Accepted |
| DEC-002 | 2026-09-26 | Python only for ML training, data work, HIL test orchestration and the Home Assistant integration | Accepted |
| DEC-003 | 2026-09-26 | Flutter for the mobile app and React/TypeScript for the Console, both sharing Rust core logic | Accepted |
| DEC-004 | 2026-09-26 | Pure core: Seed, Heartwood and Cambium never read clocks or do I/O | Accepted |
| DEC-005 | 2026-09-26 | Heartwood is the only path to actuators and runs as its own process | Accepted |
| DEC-006 | 2026-09-26 | Cycle-and-soak watering to target, instead of flow-calibrated volumes | Accepted |
| DEC-007 | 2026-09-26 | No external crates in the Sprint 0 core (sandbox limitation); add serde/proptest/prost in Phase 1 | Temporary |
| DEC-008 | 2026-09-26 | `rumqttd` embedded broker, with Eclipse Mosquitto as the fallback if ACL or load needs aren't met | Accepted |
| DEC-009 | 2026-09-26 | Product name **Tendrix** (pending formal trademark search) | Accepted, pending search |
| DEC-010 | 2026-09-26 | v1 tiers: **Sprout + Garden**; Terrace as a pilot only; Pro later | Accepted (owner) |
| DEC-011 | 2026-09-26 | Stale sensor in Auto mode ⇒ capped fallback: one pulse per window, ≤ 50 % of the daily budget, plus a notification | Accepted (owner) |
| DEC-012 | 2026-09-26 | Sprout runs the same core crates on the Stem (`no_std + alloc`), no separate firmware logic | Accepted |
| DEC-013 | 2026-09-26 | Battery nodes use encrypted ESP-NOW to a mains-powered coordinator (Grove radio or Solo Stem); mains devices use Wi-Fi | Accepted |
| DEC-014 | 2026-09-26 | Development focus: **no certification or region-specific work** for now; spec stays region-neutral | Accepted (owner) |
| DEC-015 | 2026-09-26 | Canopy is **self-hosted**: EMQX + Rust services + PostgreSQL/TimescaleDB + Caddy on a VPS via Docker Compose; private device CA; Open-Meteo for weather | Accepted (owner) |
| DEC-016 | — | `esp-hal` bare-metal radio vs `esp-idf-svc` fallback | Open — decided by P2-T02/T03 spikes |
| DEC-017 | 2026-09-26 | Close verification: master stays open ≤ 60 s after a normal close to confirm flow stops (detects stuck valves) | Accepted |
| DEC-018 | 2026-09-26 | Flow alarm thresholds scale with each zone's expected flow; zones below the meter minimum skip flow checks | Accepted |
| DEC-019 | 2026-09-26 | Commits and PRs carry no AI co-author or attribution lines; author is `urwithajit9 <urwithajit9@gmail.com>` | Accepted (owner) |
| DEC-021 | 2026-09-26 | Repositories split **by language/toolchain**: `tendrix` (Rust: core, hub, cloud, simulator, Genome, docs), `tendrix-firmware` (embedded Rust), `tendrix-app` (Flutter), `tendrix-console` (React/TS), `tendrix-ha` (Python); later `tendrix-lab` (Python HIL/ML). Shared crates and Genome are consumed by git tag `core-vX.Y.Z`. All private for now | Accepted (owner) |
| DEC-020 | 2026-09-26 | Rain skip is bounded: wait for forecast rain only while moisture is ≤ 3 points below the low end (`RAIN_SKIP_MAX_DEFICIT`). Found in Terrarium `forecast-wrong` (79 h dry → 0.1 h) | Accepted |

## Interactive session record — 2026-09-26

The owner answered four open questions. Options offered, with the
recommendation marked, and the answer given:

1. **Which tiers in v1?**
   Options: *Sprout + Garden (recommended)* · Sprout + Garden + Terrace · Garden only.
   **Answer: Sprout + Garden.** → DEC-010

2. **Which market first?**
   Options: *Korea first (recommended)* · Korea + US · Global (KC, FCC, CE).
   **Answer: "Just focus on development, no certification or region-specific for now."** → DEC-014

3. **Which cloud hosts Canopy?**
   Options: *AWS Seoul (recommended)* · Naver Cloud / NHN Cloud · Self-hosted (EMQX on any VPS).
   **Answer: Self-hosted (EMQX on any VPS).** → DEC-015

4. **Stale sensor behaviour in Auto mode?**
   Options: *Capped fallback (recommended)* · Wait and notify · Normal schedule fallback.
   **Answer: Capped fallback.** → DEC-011

## Details

### DEC-011 — Stale-sensor fallback
Waiting forever risks losing plants in a heatwave if nobody reacts; a full
schedule risks overwatering. One pulse per window capped at half the daily
budget keeps plants alive for days with low overwatering risk. Only in Auto
mode, and only for zones that have reported at least once.

### DEC-015 — Self-hosted Canopy
Lowest running cost at small scale and no vendor lock-in. The cost is
operations work: backups, updates and monitoring are part of Phase 3
(P3-T11). The design keeps safety local, so a Canopy outage never affects
watering.

### DEC-017 / DEC-018 — found in simulation
See `docs/DEVELOPMENT.md` findings 1–3.
