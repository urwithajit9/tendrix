# 07 — Cloud (Canopy), self-hosted

Canopy runs on a single Linux VPS in v1 (4 vCPU, 8 GB RAM, 160 GB SSD is enough
for ~2,000 sites), deployed with **Docker Compose**. Everything is open source
and portable to any provider (DEC-015).

## 7.1 Services

| Service | Tech | Role |
|---|---|---|
| `emqx` | EMQX 5 (open source) | Device MQTT broker, mTLS, per-site ACLs, rule engine forwarding to ingest |
| `canopy-api` | Rust, `axum`, `sqlx` | REST API for the app and Console; auth; sends signed commands |
| `canopy-ingest` | Rust, `axum` | Receives what EMQX's rule engine forwards, validates, writes to the database |
| `canopy-workers` | Rust, `tokio` | Weather fetch, push notifications, daily summaries, retention jobs |
| `postgres` | PostgreSQL 16 + TimescaleDB | All data; hypertables for readings and events |
| `caddy` | Caddy 2 | TLS termination (Let's Encrypt) and reverse proxy for the API and Console |
| `console` | Static React build | Served by Caddy |
| `backup` | `pgbackrest` or `pg_dump` cron → off-site object storage | Daily backups, 30-day retention |

| ID | Requirement | Pri |
|---|---|---|
| CLD-001 | `infra/canopy/docker-compose.yml` brings up the full stack on a fresh VPS with one command plus an `.env` file | M |
| CLD-002 | Private **Tendrix device CA** (offline root, online intermediate in `canopy-api`, and **one site authority per site** under it — P6-T09) issues device client certificates at enrolment | M |
| CLD-003 | Canopy holds an Ed25519 command-signing key **per site**; hubs pin their site's public key at enrolment, and are moved to a new one by a rotation command signed with the key they pin, without a visit (P6-T09; `docs/operations/command-key-rotation.md`) | M |
| CLD-004 | Weather from **Open-Meteo** (no API key) per site location, cached hourly; outlook = rain next 12 h, max temperature next 24 h | M |
| CLD-005 | Push notifications via Firebase Cloud Messaging (Android) and APNs (iOS) | M |
| CLD-006 | Healthchecks for every container; `docker compose ps` shows healthy; Prometheus metrics endpoint on each Rust service | M |
| CLD-007 | Database migrations with `sqlx migrate`, run automatically on `canopy-api` start | M |
| CLD-008 | Local development: the same Compose file runs on a laptop (`make canopy-dev`) with a seeded demo site and a simulated hub (Terrarium-driven) | M |
| CLD-009 | `canopy-ingest` receives upward traffic from EMQX's rule engine over the Compose network, not as an MQTT client of its own | M |

**Why the rule engine and not an MQTT client** (CLD-009, settled in P3-T05).
The two rows above used to disagree: one said the broker forwards, the other
said `canopy-ingest` subscribes with `rumqttc`. The listener is mTLS-only, so
a client of its own would need a TLS stack, and `rumqttc`'s pins a `rustls`
old enough to carry five open advisories — two of them TLS downgrade and
CRL-validation vulnerabilities that `cargo deny` refuses. Adding a second,
older TLS stack to re-establish a connection the broker is already holding is
the worse trade. What is given up is MQTT's delivery guarantee between broker
and ingest; EMQX's HTTP action buffers and retries in its place, and a
message it abandons is counted rather than silently lost.

## 7.2 Authentication

| ID | Requirement | Pri |
|---|---|---|
| CLD-010 | Email + password accounts (argon2id), email verification, password reset | M |
| CLD-011 | Access tokens: JWT (EdDSA), 15 min; refresh tokens: opaque, rotating, 30 days, stored hashed | M |
| CLD-012 | Optional TOTP two-factor authentication | S |
| CLD-013 | Rate limiting on auth endpoints (10/min per IP and per account) | M |
| CLD-015 | No auth endpoint reveals whether an address has an account: registration, login and password reset answer identically either way | M |
| CLD-014 | OIDC / social sign-in | L |

## 7.3 Data model

As built in P3-T01/T02 — `crates/canopy-db/migrations/` is the authority and
this is its summary.

```
account(id, email, password_hash, created_at, verified_at, totp_secret?)
site(id, name, lat, lon, tz, topology['hub'|'solo'], created_at)
site_member(site_id, account_id, role['owner'|'member'|'guest'], expires_at?)
device(id, site_id, kind['hub'|'stem'|'root'|'leaf'|'guard'|'radio'],
       name, fw_version, cert_fingerprint?, last_seen, battery_mv?, rssi?)
zone(id, site_id, hub_zone_id, name, profile_key, valve_output, sensor_ids[], mode,
     outdoor, windows jsonb, pulse_s, soak_s, max_daily_s, expected_lpm,
     stale_after_s, rain_skip_mm, heat_boost_at_c, heat_boost_pct, fallback, updated_at)
plant_profile(id, key, site_id?, name, moisture_low, moisture_high, temp_min_c,
              temp_max_c, humidity_min, humidity_max)  -- a site's own; the built-ins are served from Seed
reading_kind(code, name)                             -- the hub's codes, written down
reading(time, site_id, sensor_id, kind, value)       -- hypertable, 1-day chunks
reading_hourly(bucket, site_id, sensor_id, kind, avg_value, min_value, max_value, n)
                                                     -- continuous aggregate, real-time
event(time, site_id, kind, zone_id?, account_id?, body jsonb)
                                                     -- hypertable: actions, alarms, notifications
command(id, site_id, account_id, body jsonb, created_at, sent_at, result, result_at)
push_token(account_id, platform, token, updated_at)  -- one account per token
push(id, site_id, platform, token, kind, zone?, at, next_at, expires_at)
                                                     -- waiting to be sent, one row per phone
```

Four columns and one table are not in the original sketch; each is a line
elsewhere in this specification that needs somewhere to live.

* `zone.hub_zone_id` — a hub addresses its zones by a small number
  (`seed::ZoneId`), and CLD-040's signed commands have to name the zone the
  hub will act on, not the one Canopy calls it.
* `event.account_id` — CLD-033: every write that changes a site is recorded
  with the account that made it.
* `command.created_at` — CLD-031 measures from the request; `sent_at` is when
  the command reached the broker, which is the end of the interval being
  measured, not the start.
* `plant_profile.id` — a surrogate key, because `key` is unique per site and
  separately unique among the built-ins, which no single primary key
  expresses.
* `zone.stale_after_s`, `rain_skip_mm`, `heat_boost_at_c`, `heat_boost_pct`
  and `fallback` (P3-T06) — the rest of `seed::ZoneConfig`. HUB-063 says a
  client cannot tell the hub and Canopy apart, and the shape they both serve
  is `tendrix_wire::Zone`; without these Canopy could only have served
  invented constants. The column defaults are `ZoneConfig`'s own.
* `reading_kind` — the hub stores a reading's kind as a small integer
  (`tendrix-rings`) and the two stores have to mean the same thing by it. The
  table is that agreement written down, and a test reads both.

Everything that belongs to a site is `on delete cascade` from `site`, which is
how CLD-021 is satisfied: deleting the row deletes the data, so it cannot be
half-done or forgotten by a worker.

| ID | Requirement | Pri |
|---|---|---|
| CLD-020 | Retention: raw readings 90 days; hourly aggregates and events kept while the site exists | M |
| CLD-021 | Deleting a site deletes all its data within 24 h; account export as JSON on request | M |

## 7.4 REST API (`/v1`, JSON)

Errors use RFC 9457 problem details. All endpoints except auth need a bearer
token; site access is checked against `site_member`.

| Method & path | Purpose | Roles |
|---|---|---|
| `POST /auth/register`, `/auth/login`, `/auth/refresh`, `/auth/logout` | Accounts and sessions | — |
| `POST /auth/verify`, `GET /auth/verify?token=` | Confirm an address (CLD-010) | — |
| `POST /auth/password-reset`, `/auth/password-reset/confirm` | Forgotten password (CLD-010) | — |
| `GET /auth/password-reset/confirm?token=` | The page the emailed link opens, to type the new password; does not spend the link | — |
| `GET /sites`, `POST /sites` | List / create sites | any |
| `GET /sites/{id}` | Site with zones, devices, safety state | member+ |
| `POST /sites/{id}/claim-tokens` | Claim token for provisioning | owner |
| `POST /devices/enroll` | Device CSR + claim token → certificate | device |
| `GET/POST/PATCH/DELETE /sites/{id}/zones[/{zid}]` | Zone configuration | owner (write), member+ (read) |
| `POST /sites/{id}/zones/{zid}/water` `{duration_s}` | Water now | guest+ |
| `POST /sites/{id}/zones/{zid}/approve` | Approve an Ask-mode proposal | guest+ |
| `PUT /sites/{id}/zones/{zid}/mode` `{mode}` | Watch / Ask / Auto | member+ |
| `POST /sites/{id}/hold` `{until?}`, `DELETE /sites/{id}/hold` | Hold / resume | guest+ |
| `PUT /sites/{id}/away` `{away}` | Away mode (PRD-018) | member+ |
| `POST /sites/{id}/safety/reset` `{checklist_confirmed: true}` | Clear lockout and valve faults | member+ |
| `GET /sites/{id}/readings?sensor=&from=&to=&res=raw|hour` | History | guest+ |
| `GET /sites/{id}/events?from=&to=&kind=` | Watering, alarms, notifications | guest+ |
| `GET /almanac` | Built-in plant profiles | any |
| `GET /sites/{id}/profiles`, `POST /sites/{id}/profiles` | The Almanac with the site's own profiles in place of the built-in ones; save one and send it to the hub | guest+ / owner |
| `POST /sites/{id}/members` `{email, role, expires_at?}` | Invite | owner |
| `GET /sites/{id}/members`, `DELETE /sites/{id}/members/{account}` | List / remove; the last owner cannot be removed (`409`) | owner |
| `GET /commands/{id}` | Result of a remote command | issuer |
| `PUT /push-tokens`, `DELETE /push-tokens` `{platform, token}` | Notify this phone / stop, on signing out | any |

| ID | Requirement | Pri |
|---|---|---|
| CLD-030 | OpenAPI 3.1 document generated from code (`utoipa`) and published at `/v1/openapi.json` | M |
| CLD-031 | Commands return `202` with a command ID; the result arrives via the hub's `Action`s (p95 < 5 s online) | M |
| CLD-032 | API p95 latency < 200 ms for reads at 100 requests/s on the reference VPS | S |
| CLD-033 | Every write that changes a site is recorded in `event` with the account ID (audit) | M |
