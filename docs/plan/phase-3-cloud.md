# Phase 3 — Canopy (self-hosted cloud) and Pollen

**Goal:** a self-hosted Canopy on one VPS that devices connect to over mTLS, with
accounts, remote control, weather and push notifications; Pollen syncs the hub.

**Duration:** ~7 weeks (weeks 4–10). **Milestone:** M3.

**Exit criteria**
- [ ] `docker compose up` on a fresh VPS brings up EMQX, PostgreSQL/TimescaleDB, canopy-api, ingest, workers, Caddy
- [ ] A hub (with devsim) enrols, uploads telemetry, and executes a remote "water now" with the result visible in the API < 5 s
- [ ] Hub offline for 24 h, then back: all telemetry arrives, in order, no duplicates
- [ ] Nightly backup restores into a clean database (tested)

---

### P3-T01 — Compose stack and local dev ✅
- **Spec:** CLD-001, CLD-006, CLD-008 · **Depends on:** — · **Size:** M · 🤖
- **Do:** `infra/canopy/docker-compose.yml` (emqx, postgres+timescaledb, canopy-api, canopy-ingest, canopy-workers, caddy), `.env.example`, `make dev` with a seeded demo site, healthchecks.
- **Done when:** [x] `make canopy-dev` works from a clean clone; [x] all containers healthy
- **Notes:**
  - The plan and CLD-008 originally said `make dev`; that target already runs
    a *hub* locally in this repository, so the Canopy one is `make canopy-dev`
    (and `make canopy-check` runs `scripts/canopy-smoke-test.sh`, 21 checks
    against the running stack).
  - `.env.example` leaves every secret blank so a deployment that forgets one
    fails rather than sharing a password with every other Canopy;
    `scripts/canopy-env.sh` generates them for local work.
  - **The seeded demo site in CLD-008 is not here**: there is no schema until
    P3-T02 and no hub-side sync until P3-T08, so it lands with P3-T02.
  - The three Rust services serve `/healthz` and `/metrics` and nothing else
    yet — `canopy-api`'s API is P3-T06, ingest is P3-T05, the workers are
    P3-T09/T10. Caddy answers a placeholder rather than proxying to a
    listener that does not exist.
  - Found on the way: the workspace MSRV had been wrong since before Phase 3
    (finding 50) and two containers were misconfigured in ways the compose
    file could not show (finding 51). CI gained an `msrv` job and a `canopy`
    job.

### P3-T02 — Database schema and migrations ⬜
- **Also:** the CLD-008 demo seed, deferred from P3-T01 (there was no schema to seed).
- **Spec:** 07 §7.3, CLD-007, CLD-020 · **Depends on:** P3-T01 · **Size:** M · 🤖
- **Done when:** [ ] migrations create hypertables and the hourly continuous aggregate; [ ] retention policy jobs set; [ ] `sqlx` offline query data committed

### P3-T03 — Accounts and auth ⬜
- **Spec:** CLD-010…013 · **Depends on:** P3-T02 · **Size:** L · 🤖
- **Do:** register, verify email (SMTP via env config; log-only in dev), login, refresh rotation, logout, password reset, rate limits.
- **Done when:** [ ] tests for token rotation and reuse detection; [ ] rate limit test

### P3-T04 — Device CA and enrolment ⬜
- **Spec:** CLD-002, PRO-051, PRO-052 · **Depends on:** P3-T02 · **Size:** L · 🤖
- **Do:** offline root + online intermediate (`rcgen`), claim tokens, `POST /devices/enroll` (CSR → cert), EMQX configured for mTLS with per-site ACL (via EMQX HTTP auth/ACL hook to canopy-api or file-based ACL with CN = device ID).
- **Done when:** [ ] a device cert can only publish/subscribe under its own `canopy/<site_id>/`; [ ] expired/used claim tokens rejected

### P3-T05 — canopy-ingest ⬜
- **Spec:** 07 §7.1 · **Depends on:** P1-T05, P3-T02 · **Size:** M · 🤖
- **Done when:** [ ] 1,000 msg/s sustained into TimescaleDB on the reference VPS; [ ] malformed messages rejected and counted

### P3-T06 — REST API ⬜
- **Spec:** 07 §7.4, CLD-030…033 · **Depends on:** P3-T03 · **Size:** XL · 🤖
- **Done when:** [ ] every endpoint in 07 §7.4 with role checks and tests; [ ] OpenAPI published; [ ] audit events written

### P3-T07 — Signed commands and downlink ⬜
- **Spec:** CLD-003, SEC-005, HUB-053 · **Depends on:** P3-T06 · **Size:** M · 🤖
- **Done when:** [ ] hub rejects unsigned, tampered and expired commands (tests); [ ] command results linked back to `command` rows

### P3-T08 — Pollen (hub side) ⬜
- **Spec:** HUB-050…055 · **Depends on:** P1-T11, P3-T04, P3-T07 · **Size:** L · 🤖
- **Done when:** [ ] 24 h offline replay test passes (ordered, no duplicates, rate-limited); [ ] Pollen cannot publish to `dev/+/cmd` (ACL test)

### P3-T09 — Weather worker ⬜
- **Spec:** CLD-004, HUB-027 · **Depends on:** P3-T06 · **Size:** S · 🤖
- **Done when:** [ ] outlook per site published to `down/weather` hourly; [ ] Open-Meteo outage ⇒ last value kept with its timestamp

### P3-T10 — Push notifications 👤🤖 ⬜
- **Spec:** CLD-005, PRD-017 · **Depends on:** P3-T06 · **Size:** M
- **Do:** 🤖 FCM + APNs sender, token registration, quiet-hours aware; 👤 create Firebase project and Apple developer keys.
- **Done when:** [ ] test push reaches an Android and an iOS device

### P3-T11 — Backups and monitoring ⬜
- **Spec:** 07 §7.1 · **Depends on:** P3-T01 · **Size:** M · 🤖
- **Done when:** [ ] daily off-site backup + automated restore test; [ ] Prometheus + Grafana (optional compose profile) with a basic dashboard

### P3-T12 — Deploy to a VPS 👤 ⬜
- **Depends on:** P3-T01…T11 · **Size:** S · 👤 VPS + domain + DNS
- **Done when:** [ ] `https://api.<domain>/v1/openapi.json` reachable; [ ] a hub enrols against it
