# Phase 6 — Hardening and release candidate

**Goal:** a v1 release candidate that meets every release gate in spec 10 §10.4.

**Duration:** ~6 weeks (weeks 20–26). **Milestone:** M7.

**Exit criteria**
- [ ] All release gates green (code, safety traceability, performance, pilot, security)
- [ ] Reproducible, signed builds for hub image, firmware and apps

---

### P6-T01 — Hub OS image ⬜
- **Spec:** SEC-004, SEC-006, HW-045 · **Depends on:** P1-T15 · **Size:** XL · 🤖
- **Do:** Yocto (`meta-raspberrypi`, `meta-rust-bin`) or `rpi-image-gen` image with read-only root, RAUC A/B updates, signed bundles, hardware watchdog.
- **Done when:** [ ] update + rollback verified on a CM5/Pi 5

### P6-T02 — Secure boot and flash encryption for ESP32-C6 👤🤖 ⬜
- **Spec:** FW-007, SEC-004 · **Depends on:** P2-T04 · **Size:** M
- **Done when:** [ ] 👤 production-mode boards reject unsigned images; key custody documented

### P6-T03 — Fuzzing ⬜
- **Spec:** SEC-010 · **Depends on:** P1-T05, P2-T05, P2-T10 · **Size:** M · 🤖
- **Done when:** [ ] fuzz targets for Genome decoders, ESP-NOW frames, COBS; nightly job; no crashes in 24 h

### P6-T04 — Security review 👤 ⬜
- **Spec:** 10 §10.4 · **Depends on:** P3, P2-T14 · **Size:** L · 👤 external reviewer
- **Done when:** [ ] no open high/critical findings

### P6-T05 — Traceability complete ⬜
- **Spec:** 10 §10.4 · **Depends on:** all · **Size:** M · 🤖
- **Done when:** [ ] every SAF requirement in `traceability.md` has a passing test link

### P6-T06 — Performance measurements 👤🤖 ⬜
- **Spec:** NFR-001…007 · **Size:** M
- **Done when:** [ ] all NFRs measured on target hardware and recorded

### P6-T07 — Supply-chain hygiene ⬜
- **Spec:** SEC-007, SEC-009 · **Size:** S · 🤖
- **Done when:** [ ] SBOMs generated per release; `SECURITY.md` published

### P6-T09 — Per-tenant device CA and command key ⬜
- **Spec:** CLD-002, CLD-003 · **Depends on:** P3-T04 · **Size:** M · 🤖
- **Why now and not later:** one intermediate signs every device Canopy has
  ever enrolled, and one Ed25519 key signs every command. Self-hosted that
  is fine — the fleet is one garden. Hosted (see `docs/MARKET_AND_COST.md`
  §3) it is a single key whose compromise reaches every customer, and the
  command key is **pinned by each hub at enrolment**, so rotating it means
  visiting every hub in the field. Doing this before there is a fleet costs
  a migration; after, it costs a recall.
- **Do:** issue a per-tenant intermediate and a per-tenant command key at
  site creation; hand the right command key to each device at enrolment;
  write the rotation procedure down.
- **Done when:** [ ] two sites cannot verify each other's commands (test);
  [ ] a documented, tested rotation that does not require touching a hub

### P6-T08 — User documentation ⬜
- **Size:** M · 🤖
- **Done when:** [ ] setup guides (Sprout, Garden), troubleshooting, safety notes (backflow, trays, leak sensors)
