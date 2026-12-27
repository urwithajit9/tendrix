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

### P6-T03 — Fuzzing 🔄
- **Spec:** SEC-010 · **Depends on:** P1-T05, P2-T05, P2-T10 · **Size:** M · 🤖
- **Done when:** [ ] fuzz targets for Genome decoders, ESP-NOW frames, COBS; nightly job; no crashes in 24 h
- **Progress (13 Dec):** `fuzz/` has `genome` (decoders and Seed conversions) and `downlink` (Canopy commands and weather). 90 s each: 17 M and 0.3 M runs, no crash. It led to DEC-030. `fuzz.yml` runs each for an hour by hand; its nightly schedule is commented out, as in `ci.yml`. Open then: ESP-NOW frames, COBS (P2-T10), the 24 h run.
- **Progress (27 Dec):** `radio` (COBS and the frames in it; it found finding 66) here, and `air` (ESP-NOW frames and valve commands) in `tendrix-firmware/fuzz`. About a minute each after the fix: 1.7 M and 12 M runs, no crash. Open: the nightly schedule and the 24 h run.

### P6-T04 — Security review 👤 ⬜
- **Spec:** 10 §10.4 · **Depends on:** P3, P2-T14 · **Size:** L · 👤 external reviewer
- **Done when:** [ ] no open high/critical findings

### P6-T05 — Traceability complete ⬜
- **Spec:** 10 §10.4 · **Depends on:** all · **Size:** M · 🤖
- **Done when:** [ ] every SAF requirement in `traceability.md` has a passing test link

### P6-T06 — Performance measurements 👤🤖 ⬜
- **Spec:** NFR-001…007 · **Size:** M
- **Done when:** [ ] all NFRs measured on target hardware and recorded

### P6-T07 — Supply-chain hygiene ✅
- **Spec:** SEC-007, SEC-009 · **Size:** S · 🤖
- **Done when:** [x] SBOMs generated per release; [x] `SECURITY.md` published
- **Progress (9 Dec):** `SECURITY.md` (private reporting through GitHub security advisories, supported versions, scope, Heartwood as the only path to a valve). A `sbom` job in `ci.yml` builds a CycloneDX SBOM of the workspace on every CI run and uploads it beside the `.deb`.
- **Progress (12 Dec):** `release.yml` runs on a `core-v*` tag: it checks the tag against the workspace version, then publishes a GitHub release with the SBOM attached. `core-v0.2.0` was the first to run it, and its release carries the SBOM.

### P6-T09 — Per-tenant device CA and command key ✅
- **Spec:** CLD-002, CLD-003 · **Depends on:** P3-T04 · **Size:** M · 🤖
- **Why now and not later:** one intermediate signs every device Canopy has
  ever enrolled, and one Ed25519 key signs every command. Self-hosted that
  is fine — the fleet is one garden. Hosted (see the private market notes
  §3) it is a single key whose compromise reaches every customer, and the
  command key is **pinned by each hub at enrolment**, so rotating it means
  visiting every hub in the field. Doing this before there is a fleet costs
  a migration; after, it costs a recall.
- **Do:** issue a per-tenant intermediate and a per-tenant command key at
  site creation; hand the right command key to each device at enrolment;
  write the rotation procedure down.
- **Done when:** [x] two sites cannot verify each other's commands (test);
  [x] a documented, tested rotation that does not require touching a hub
- **Notes (9 Dec):**
  - Tenant = site. The per-site command key and site CA (pathlen 0) live under
    `/canopy-ca/sites/<id>/`; the root is now pathlen 2, the intermediate pathlen 1.
  - Box 1: `canopy-workers/tests/site_keys.rs::two_sites_cannot_verify_each_others_commands`
    (Canopy's real signing path against Pollen's real `Downlink`), and
    `enrol_api::two_sites_hand_their_hubs_different_command_keys`.
  - Box 2: `docs/operations/command-key-rotation.md`;
    `canopy-api rotate-command-key <site>` sends a `RotateCommandKey` to Pollen,
    signed with the key the hub pins now. Canopy switches on the hub's ok, or on
    a `signature` refusal (the hub moved and its ok was lost). Tests:
    `site_keys::a_rotation_moves_a_hub_to_a_new_key_without_touching_it`,
    `tests/rotation.rs` (7, real Postgres), `pollen/tests/downlink.rs` (+6),
    `pollen-svc/tests/pin.rs` (4).
  - Migration: legacy sites keep the shared key until rotated; a pathlen-0
    intermediate keeps issuing devices directly, and canopy-api warns.
  - `make canopy-check` 75/75: EMQX accepts the leaf → site CA → intermediate →
    root chain. Its first run found the site chain's PEM joined without a
    newline; `ca::a_stored_site_authoritys_chain_is_well_formed_pem` now covers it.
  - Changed on purpose: `the_intermediate_is_a_constrained_authority` now expects
    pathlen 1; the no-delegation property moved to `a_site_authority_cannot_delegate`.
  - Open: Genome gained `TARGET_POLLEN` and `RotateCommandKey`, so a core tag is
    needed; Solo Stem firmware does not handle `TARGET_POLLEN`; no rotation round
    trip through EMQX in `canopy-check`; owner questions on re-issuing old
    intermediates, auto-migration and multi-device rotation.

### P6-T08 — User documentation 🔄
- **Size:** M · 🤖
- **Done when:** [ ] setup guides (Sprout, Garden), troubleshooting, safety notes (backflow, trays, leak sensors)
- **Progress (13 Dec):** first version of all of them in `docs/user/`. Open: nobody has followed a guide yet; the app steps are written from the spec.
