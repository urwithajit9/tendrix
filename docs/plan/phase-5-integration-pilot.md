# Phase 5 — Integration, Nursery and home pilot

**Goal:** prove the whole system on real hardware, first on the Nursery rig,
then in real homes.

**Duration:** ~9 weeks (weeks 14–22). **Milestones:** M5, M6.

**Exit criteria** (release acceptance, spec 10 §10.4)
- [ ] Nursery HIL suite green nightly for 7 consecutive days
- [ ] Pilot: ≥ 10 Garden and ≥ 5 Sprout homes for 4 weeks, zero water-damage incidents, ≥ 95 % sensor uptime, no plant loss attributable to Tendrix, ≥ 80 % set up in ≤ 30 min without help

---

### P5-T01 — Build the Nursery rig 👤 ⬜
- **Spec:** 10 §10.3 · **Depends on:** P2-T09, P2-T12 · **Size:** L · 👤
- **Do:** assemble per 10 §10.3 on a tray with drainage; add USB-controlled relays for fault injection (bypass line, spill pump, power cut to hub and Stem).
- **Done when:** [ ] rig photos + wiring diagram in `tendrix-lab/nursery/README.md`

### P5-T02 — HIL test suite ⬜
- **Spec:** 10 §10.3 · **Depends on:** P5-T01 · **Size:** L · 🤖 (+ 👤 lab runner)
- **Do:** `nursery/` Python package in a new `tendrix-lab` repository (DEC-021): `pytest` fixtures for the hub (MQTT), relays and a reference scale; tests for every row in 10 §10.3; nightly GitHub Actions job on a self-hosted runner attached to the rig.
- **Done when:** [ ] all HIL tests implemented and green

### P5-T03 — Almanac to 30+ profiles 👤🤖 🔄 (drafted; the review is 👤)
- **Spec:** PRD-016 · **Depends on:** — · **Size:** M
- **Do:** 🤖 draft profiles with sources; 👤 horticulture review; per-profile notes (substrate assumptions).
- **Done when:** [ ] ≥ 30 profiles validated; [x] sources listed in `crates/seed/ALMANAC.md`
- **Progress (24 Dec):** 40 profiles, each with a source; a test fails for one without. The sources give watering in words, so every VWC range is our translation and waits for the review. Also fixed: Canopy's `GET /v1/almanac` read a table that only the demo data filled, so a real Canopy offered no plants; it now serves Seed's own table. The demo's zone 3 used `fern`, which no hub knows; it is `boston_fern`.

### P5-T04 — OTA end-to-end ⬜
- **Spec:** FW-005, FW-006, SEC-004 · **Depends on:** P2-T04, P3-T06 · **Size:** L · 🤖
- **Do:** firmware release channel in Canopy, hub-relayed updates to nodes, staged rollout (5 % → 50 % → 100 %), automatic halt on health regression.
- **Done when:** [ ] fleet of bench devices updated and rolled back automatically on a bad build

### P5-T05 — Pilot kits 👤 ⬜
- **Depends on:** P2-T13 · **Size:** L · 👤
- **Do:** assemble 12 Garden and 6 Sprout kits from prototype boards; burn-in 48 h each; installation guide.

### P5-T06 — Pilot operations dashboard 🔄
- **Depends on:** P3-T11 · **Size:** M · 🤖
- **Done when:** [ ] per-site uptime, alarms, battery and command latency visible to the team
- **Progress (13 Dec):** Grafana dashboard "Pilot sites" (`make canopy-monitoring`) shows all four, reading the database through a login limited to the columns it needs. Checked in Grafana 12.2 with sample data. Open: battery covers only devices that talk to Canopy themselves; sensors behind a hub need a wire change (DEVELOPMENT.md finding 60). An existing `.env` needs `GRAFANA_DB_PASSWORD`.

### P5-T07 — Run the pilot 👤 ⬜
- **Depends on:** P5-T02, P5-T05, P4 · **Size:** 4 weeks · 👤
- **Do:** install, weekly check-ins, incident log, setup-time measurement.

### P5-T08 — Fix pilot findings ⬜
- **Depends on:** P5-T07 · **Size:** L · 🤖
- **Done when:** [ ] every pilot issue triaged; all safety issues fixed with regression tests (Terrarium or HIL)
