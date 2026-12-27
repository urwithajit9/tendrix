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

### P3-T02 — Database schema and migrations ✅
- **Also:** the CLD-008 demo seed, deferred from P3-T01 (there was no schema to seed).
- **Spec:** 07 §7.3, CLD-007, CLD-020 · **Depends on:** P3-T01 · **Size:** M · 🤖
- **Done when:** [x] migrations create hypertables and the hourly continuous aggregate; [x] retention policy jobs set; [x] `sqlx` offline query data committed
- **Notes:**
  - `crates/canopy-db` holds the schema, the migrations and the queries over
    them. `canopy-api` applies them on every start (CLD-007); the other two
    wait for the schema rather than crash-looping against tables that are not
    there yet.
  - `reading` and `event` are hypertables (1-day and 7-day chunks),
    `reading_hourly` is a real-time continuous aggregate refreshed every half
    hour, and `reading` is the **only** table with a retention policy —
    CLD-020 keeps aggregates and events while the site exists, and a test
    asserts nothing else has acquired one.
  - Spec 07 §7.3 updated to what was built: four extra columns and the
    `reading_kind` table, each justified there.
  - `/healthz` now checks the database. `scripts/canopy-smoke-test.sh` stops
    PostgreSQL and requires the container to go unhealthy, so the healthcheck
    cannot become decoration.
  - 25 new tests against a **real** PostgreSQL+TimescaleDB, one throwaway
    database each (`./scripts/canopy-test-db.sh`, and a service container in
    CI). They fail with that instruction rather than skipping.
  - `canopy-api seed-demo` creates the CLD-008 demo site — 3 zones, 7 devices,
    3 days of readings — and is idempotent, so `make canopy-dev` can run it
    every time. **CLD-008's Terrarium-driven live hub still needs Pollen
    (P3-T08); this is a still photograph.**

### P3-T03 — Accounts and auth ✅
- **Note:** the demo account's `password_hash` is `!`, which is not a PHC
  string, so it cannot be logged into. Keep it that way.
- **Spec:** CLD-010…013, CLD-015 · **Depends on:** P3-T02 · **Size:** L · 🤖
- **Do:** register, verify email (SMTP via env config; log-only in dev), login, refresh rotation, logout, password reset, rate limits.
- **Done when:** [x] tests for token rotation and reuse detection; [x] rate limit test
- **Notes:**
  - `/v1/auth/*` is live behind Caddy. 59 new tests: 16 on the storage, 21 on
    passwords/tokens/limits, 22 through the router against a real database.
  - **CLD-015 is new**, written down because it is the property most of these
    endpoints are shaped by: registration, login and password reset answer
    identically whether or not the address has an account.
  - The JWT is written out in `canopy-api/src/token.rs` rather than taken
    from a library. `jsonwebtoken`'s pure-Rust backend pulls in `rsa`, which
    carries an unresolved advisory `cargo deny` refuses — and a verifier that
    knows only EdDSA cannot be talked into `alg: none`.
  - **SMTP is not implemented.** Links are written to `canopy-api`'s log, and
    a *set* `CANOPY_SMTP_URL` makes the service refuse to start rather than
    quietly log what it was asked to send. P3-T12 gives it a real one.
  - **CLD-012 (TOTP, priority S) is not done.** It is not in this task's
    "Do" list and wants a settled login flow first.
  - A per-account rate limit is itself a way to lock one account out for a
    minute. That is the trade CLD-013 chose; the tests pin the blast radius
    to the targeted account and require the window to lift.

### P3-T04 — Device CA and enrolment ✅
- **Spec:** CLD-002, CLD-003, PRO-051, PRO-052 · **Depends on:** P3-T02 · **Size:** L · 🤖
- **Do:** offline root + online intermediate (`rcgen`), claim tokens, `POST /devices/enroll` (CSR → cert), EMQX configured for mTLS with per-site ACL (via EMQX HTTP auth/ACL hook to canopy-api or file-based ACL with CN = device ID).
- **Done when:** [x] a device cert can only publish/subscribe under its own `canopy/<site_id>/`; [x] expired/used claim tokens rejected
- **Notes:**
  - Both boxes are verified against the real broker by
    `scripts/canopy-smoke-test.sh` (48 checks): a real CSR, a real
    certificate, real mTLS, and the refusals gated on the matching positive
    case so they cannot pass vacuously.
  - **CLD-003 landed here too.** The command-signing key is created by
    `ca-init` and returned at enrolment, because that is the only moment a
    hub has to pin it. It is deliberately a different key from the JWT
    signing key and from the CA.
  - Authorisation is an EMQX HTTP hook into `canopy-api`, not a file ACL: a
    file would need regenerating on every enrolment, and a deleted device
    would keep its access. `no_match = deny`, and a database error denies.
  - `ca-init` is a separate command run once before the stack, because EMQX
    cannot start without the chain and `canopy-api` refuses to invent an
    authority on a machine that may be live. It writes `root.key` and says,
    loudly, to move it off the machine — a program cannot do that part.
  - **PRO-052 (factory reset re-claim) is firmware**, P2-T04's territory;
    nothing in Canopy needs to change for it beyond what is here.
  - A mutation check found a real bug: the wildcard rule would have denied a
    hub its own `canopy/<site>/down/#`. DEVELOPMENT.md finding 52.

### P3-T05 — canopy-ingest ✅ (one box is 👤, see below)
- **Spec:** 07 §7.1, CLD-009 · **Depends on:** P1-T05, P3-T02 · **Size:** M · 🤖
- **Done when:** [ ] 1,000 msg/s sustained into TimescaleDB **on the reference VPS**; [x] malformed messages rejected and counted
- **Notes:**
  - **The throughput box stays unticked on purpose.** It names the reference
    VPS, and no measurement taken anywhere else is evidence for it — the same
    line P1-T16a draws. Measured on a development machine: **2,265 msg/s**
    for single-reading messages and **36,865 rows/s** for 20-reading
    batches, both comfortably past the figure. `cargo test --release -p
    tendrix-canopy-ingest --test throughput -- --ignored` runs it, and CI's
    nightly job does. **P3-T12 ticks this box on the VPS.**
  - **CLD-009 is new**: ingest receives from EMQX's rule engine rather than
    subscribing itself. §7.1's two rows contradicted each other; the reason
    for the half that was chosen is written there. An MQTT client would need
    its own TLS stack and `rumqttc`'s carries five open advisories.
  - **Genome gained `TelemetryBatch` and `CloudEvent`.** `buf lint` and `buf
    breaking` pass. **The `core-v0.2.0` tag is needed before the firmware
    can use them** — 👤, a release decision (DEC-021).
  - A batch is written with one `unnest` statement, not a row at a time;
    that is most of the throughput. Resends replace rather than duplicate
    (FW-003), which the first version of the capacity test fell over: it
    reused timestamps and measured PostgreSQL discarding duplicates.
  - Refusals are `400`, never `5xx`: EMQX retries a `5xx`, and retrying a
    payload that will never decode is a loop that outlives the device.
  - `make canopy-check` is 54 checks and now drives a real `TelemetryBatch`
    from a real device certificate through the broker into TimescaleDB,
    checks the value survived, and checks a malformed message is counted and
    writes nothing.

### P3-T06 — REST API ✅
- **Spec:** 07 §7.4, CLD-030…033 · **Depends on:** P3-T03 · **Size:** XL · 🤖
- **Done when:** [x] every endpoint in 07 §7.4 with role checks and tests; [x] OpenAPI published; [x] audit events written
- **Notes:**
  - **DEC-025 amended**: the shared shapes moved from `hub-api::dto` to
    `crates/wire`, re-exported as `dto` so the hub side is unchanged.
    Otherwise `canopy-api` would have depended on the whole hub API — mDNS,
    a TLS listener, the hub's MQTT client — to reach four hundred lines of
    structs.
  - Roles follow §7.4's table exactly. `require_owner` / `require_member`,
    and a site the caller has no part in is **404, not 403** — site ids
    appear in shared links, and the reasoning of CLD-015 applies.
  - **Commands answer 202 and nothing else.** Canopy does not open valves;
    it records what was asked and a hub that may be asleep decides. P3-T07
    signs and sends them, P3-T05's `up/event` brings the result back, and
    until then a command is `pending`, which is true.
  - The OpenAPI document's path list is checked against `routes.rs` by a
    test, in both directions. It found a route missing from the document on
    its first run.
  - **Five columns added to `zone`** (migration 0005): the rest of
    `seed::ZoneConfig`. HUB-063 says a client cannot tell the hub and
    Canopy apart, and without them Canopy could only have served invented
    constants. Spec 07 §7.3 updated.
  - **Left for later, deliberately**: `Site.utc_offset_s` is 0 until P3-T09
    brings a timezone database in; `Safety` and `ZoneStateView` are the
    "nothing known" defaults until a hub has sent state (P3-T08); and
    `wire::Event.body_b64` carries base64 of **JSON** from Canopy where the
    hub puts protobuf — a real gap in HUB-063, recorded in
    DEVELOPMENT.md and needing a decision.
  - 32 new tests; `make canopy-check` is 61 checks and drives site
    creation, a zone, a water command and the audit trail through Caddy.

### P3-T07 — Signed commands and downlink ✅
- **Spec:** CLD-003, SEC-005, HUB-053 · **Depends on:** P3-T06 · **Size:** M · 🤖
- **Done when:** [x] hub rejects unsigned, tampered and expired commands (tests); [x] command results linked back to `command` rows
- **Progress (11 Dec):** box 1 ticked against a running hub. `make canopy-check`
  now starts `tendrix-vein` and `tendrix-pollen` with the identity `trowel enrol`
  wrote, and watches the hub's `hub/cmd` and `hub/cambium/cmd` as Heartwood and
  Cambium would. A real "water now" reaches Cambium's topic and Pollen's outcome
  closes the row; an unsigned, a tampered (deadline rewritten under Canopy's
  signature) and an expired (genuine, past its deadline) command reach neither
  topic, and Pollen logs `signature`, `signature` and `expired`. The forgeries
  carry a live deadline, because the verifier checks expiry first. Mutation:
  ignoring the verifier's result fails all three refusals and not the control.
  **Running it found that no command had ever reached Cambium** (DEVELOPMENT.md
  finding 57): Pollen published to the site-relative topic, Vein's ACL dropped
  it, MQTT 3.1.1 acknowledged it anyway, and Canopy showed `done`.
  `relay::command_topic` fixes it. The CI `canopy-check` job now installs
  `mosquitto` and builds the two services.
- **The first box is still not ticked, and is closer than it was.**
  P3-T08 added `tendrix-pollen::downlink`, which is hub code: it calls the
  verifier, refuses replays, decides between `hub/cambium/cmd` and
  `hub/cmd`, and has sixteen tests behind five mutation checks. What is
  still missing is the transport — nothing yet *delivers* a command to it,
  because Pollen's MQTT session is not written. A box that says "the hub
  rejects" is ticked when a running hub rejects something, not when the
  function that would is tested. It was ticked prematurely once; it stays
  clear until Pollen connects.
- **Notes:**
  - `crates/command` is the one definition of what a signature covers, used
    by both sides. `no_std + alloc` and built for `riscv32imac` in CI,
    because a Solo Stem verifies these itself — there is no hub on a
    Sprout site.
  - **It refuses a fourth thing the Done-when does not ask for**: a
    correctly signed command whose window is longer than SEC-005's sixty
    seconds. The hub applies the rule to what it is handed rather than
    reading the deadline out of the message it is validating; otherwise a
    Canopy that has been taken over can mint commands that never expire.
  - Published through **EMQX's HTTP API**, not as an MQTT client — the same
    reasoning as CLD-009, and it reuses the minimal HTTP client
    `canopy-common` already had rather than adding one.
  - Commands are **not retained**. A retained command would be delivered to
    a hub reconnecting next week, long past its deadline — refused, but
    also the first thing it saw on every restart for ever.
  - `CommandOutcome` on `up/event` closes the row out, scoped to the site
    it arrived from so a device cannot close somebody else's command by
    guessing an id. An outcome for no open command is counted.
  - **Replay inside the sixty seconds is not refused**, deliberately:
    making it once-only needs state that belongs to the hub, and the
    verifier returns the id so P3-T08 can.
  - `make canopy-check` is 64 checks and now drives the whole loop — REST
    request, signed envelope decoded off the wire, outcome published back,
    the API reporting `done`.
  - **Still needed before a hub can use this: the `core-v0.2.0` tag**
    (`SignedCommand`, `CommandOutcome`, and `tendrix-command` itself).

### P3-T08 — Pollen (hub side) ✅
- **Also, carried from P3-T07:** HUB-053's hub half — call
  `tendrix_command::Verifier` on everything arriving on `down/cmd`, and
  forward what survives to `hub/cambium/cmd` or `hub/cmd`. P3-T07's first
  Done-when box belongs to this task.
- **Also:** deduplicating commands by id within the sixty-second window.
  `tendrix-command` deliberately does not — that is hub state — and it
  returns the id so this task can. **Done**, with a memory that forgets an
  id only once its deadline is past, so forgetting cannot reopen the
  window.
- **Done so far:** `crates/pollen` with two pure decision modules, 35
  tests and 18 mutation checks between them.
  - `downlink` — verify, refuse replays, route to Cambium or Heartwood,
    and build the `CommandOutcome` to report back. 16 tests, 5 mutations.
  - `uplink` — HUB-051's batching (200 readings or sixty seconds,
    whichever first; events never wait, and never queue behind a
    backlog) and HUB-052's pacing. 19 tests, 13 mutations, including a
    twenty-four-hour replay of 17,280 readings that runs in milliseconds
    because nothing in it owns a clock.
  - **The pacer is a fixed 20 ms gap, not a token bucket.** The bucket
    was written first and the replay test refused it: a full bucket
    bursts fifty, and fifty at the end of one second plus the steady
    fifty of the next is eighty-seven inside a sliding second. Nothing
    is lost by the gap — an idle hub still sends its first alarm at
    once.
- **Session done, transport next.** `session` is the state machine over
  `mqtt-protocol-core`: CONNECT with clean start, subscribe to
  `canopy/<site>/down/cmd` at QoS 1, publish only under
  `canopy/<site>/up/…`, keepalive, and backoff from 1 s to a 60 s cap
  that resets on a session that worked. It owns no socket and no clock
  — bytes in, [`Action`]s out — so a refused certificate, a refused
  subscription and a PINGRESP that never comes are each a test rather
  than a container. 19 tests, 11 mutation checks.
- **Driver done.** `tls` builds the `ClientConfig` — Canopy's root
  pinned, the device certificate presented, PEM read without
  `rustls-pemfile` (unmaintained, RUSTSEC-2025-0134). Tested by running
  a real handshake against a `rustls` server over `tokio::io::duplex`:
  TLS 1.3 negotiated, another authority refused, a certificate the
  broker does not know refused. `link` is the loop — read, drive the
  session, publish what the uplink gives up, top up from Rings, confirm
  what reached the wire, release what did not. Generic over the stream,
  so the tests drive it with a fake broker. 17 tests, 9 mutation checks.
- **HUB-054 done.** `weather` takes the retained `WeatherOutlook` from
  `canopy/<site>/down/weather` and hands back the bytes to republish on
  `hub/weather`, verbatim. The session subscribes to both downlinks in
  one SUBSCRIBE, so a broker cannot grant commands and refuse weather
  while the hub looks healthy. What it refuses is the point: stale,
  from the future, or not newer than what is held.
  - **A defect in the chain, found here and since fixed.**
    `cambium-svc` stamped the outlook with its own receive time and
    dropped the `at` Canopy set, so HUB-027's six hours measured how
    long Cambium had held the message rather than how old the forecast
    was — and with `hub/weather` retained, every Cambium restart
    re-stamped it fresh. The timestamp now travels:
    `Incoming::weather()` returns `(outlook, Option<Ts>)`,
    `publish_weather` takes the forecast time, and the `From` that
    could only invent it is gone. An outlook with no timestamp or one
    dated more than five minutes ahead is unknown — `Ts::since`
    saturates at zero, so a future-dated forecast would never age.
- **Proved against the real broker.** `cargo run -p tendrix-pollen
  --example connect` runs Pollen's own `tls`, `session`, `link` and
  `replay` against the EMQX in `make canopy-check`, with a device
  certificate from P3-T04's CA — and verifies the server's name rather
  than passing `--insecure` like the `mosquitto_pub` checks beside it,
  because `CANOPY_MQTT_HOSTS` puts `localhost` in the certificate.
  Three checks: it connects and the backlog lands; another site's
  prefix is refused at `stage=session` by the ACL; a broker signed by
  anyone else is refused at `stage=tls`. 68 checks, 0 failed.
  - **Done:** the reading cursor. 👤 chose the `(ts, sensor, kind)` index
    over a monotonic id — on a `WITHOUT ROWID` table an id is a second
    key on every row for the life of the database. The index brought one
    thing with it: a time-ordered cursor cannot see a reading written
    *behind* it, and FW-003 produces exactly that (a device holds twelve
    unsent readings and sends them later). `reading_backfill` queues
    those on write and `pending_readings` merges them into the walk.
  - The hourly weather fetch (HUB-054).
  - Both Done-when tests.
- **Transport settled (DEC-027):** `mqtt-protocol-core` (sans-I/O) over
  the workspace's own `rustls` 0.23 / `tokio-rustls` 0.26. `rumqttc` 0.24
  and 0.25 were both checked and both fail `cargo deny` on five
  advisories. Reconnect, keepalive and session state are ours to write —
  and, being sans-I/O, testable against a fake transport.
  **Checked, not assumed:** `mqtt-protocol-core` 0.7.9 was added to the
  tree and `cargo deny check` passed — advisories, bans, licences and
  sources. It pulls no TLS stack of its own, which is the whole point.
  Now imported by `session`, so it is back in.
- **Spec:** HUB-050…055 · **Depends on:** P1-T11, P3-T04, P3-T07 · **Size:** L · 🤖
- **Done when:** [x] 24 h offline replay test passes (ordered, no duplicates, rate-limited); [x] Pollen cannot publish to `dev/+/cmd` (ACL test)
  - The first is `a_day_offline_replays_from_rings_in_order_without_duplicates`,
    which reads a real Rings on disk rather than a fixture: three
    sensors, twenty-four hours, 12,960 readings in sixty-five batches,
    and the cursor that decides what has already gone. Three sensors
    because the index exists to order *across* them. Six mutation
    checks, including one that advances the cursor when a batch is
    queued rather than when the broker takes it — the restart that
    loses a day of history.
  - The second is ticked on two tests, not one: `pollen_cannot_publish_to_every_device_at_once`
    against the model, and `pollen_cannot_publish_to_a_device_however_it_is_addressed`
    against a real Mosquitto. The broker one hand-rolls its packets,
    because no conformant client will put a `+` in a PUBLISH topic, and
    it opens with a control publish that must succeed — without it a
    malformed packet would read as a refusal and the whole test would be
    vacuous. Granting Pollen `dev/+/cmd` fails both.

### P3-T08b — The Pollen service ✅
- **Why it exists as its own task:** P3-T08 built six library modules and
  stopped at the library boundary. Spec 02 §2.5 names
  `tendrix-pollen.service` and nothing built it, so `Downlink` — the thing
  that checks a command's signature — had no caller outside its own tests,
  and `packaging/systemd/` shipped five units for six services.
- **Do:** `crates/pollen-svc` (`tendrix-pollen`), `canopy.toml`, the unit,
  the user, the packaging.
- **Shape:** two pumps facing each other, as two tasks. `Link` holds the
  mTLS session to Canopy and cannot reach the hub's broker; the relay task
  holds the hub's broker and cannot reach Canopy. Channels join them, so
  neither locks the other's state. `Link::run` had to grow those channels
  — it owns its loop, so the two could not otherwise both be driven.
- **It opens no valve.** A command is signature-checked and then published
  for Heartwood or Cambium to rule on. SAF-001 is Vein's ACL refusing this
  service any `dev/+/cmd` topic (HUB-055), and that rule is not restated in
  the process: a second copy of a safety rule is a second thing to get
  wrong.
- **`canopy.toml` carries Canopy's site id, which is not `site.toml`'s.**
  One prefixes `canopy/<site>/…` on Canopy's broker, the other
  `tendrix/<site>/…` on the hub's. One field for both would make them look
  interchangeable, and the first symptom would be a hub publishing into a
  stranger's site.
- **Pollen is the second writer to `rings.db`**, advancing the upload
  cursor once a batch has reached Canopy. WAL serialises writers, so the
  loser must wait rather than fail — a cursor update that returns
  `SQLITE_BUSY` marks a batch that *did* go out as unsent. sqlx's default
  busy timeout already covered it; it is now stated rather than inherited,
  with a test that two writers on one file do not collide.
- **The only hub service that reaches the internet**, which the unit says
  out loud and `units.rs` now lists as an exception rather than excepting
  silently.
- **Enrolment is done too.** `trowel enrol --claim-token … --api …` makes a
  key and a CSR, asks Canopy, and writes the four files Pollen needs. The
  smoke test runs the command an installer would type and then connects
  Pollen with what it wrote, so a reply that is right on the wire and
  unusable on disk fails there rather than on somebody's balcony.
  - **Canopy now returns the root** at enrolment. `certificate` and `chain`
    let a hub prove who it is; neither says who to believe. EMQX presents a
    leaf signed by the intermediate, so a hub pinning the intermediate would
    break on the rotation intermediates exist to allow. Enrolment is the one
    moment a device talks to Canopy over somebody else's PKI, so it is the
    one moment it can learn a trust anchor safely.
  - **Plain HTTP is refused except to loopback.** The call carries a claim
    token one way and a trust anchor the other, and substituting the anchor
    is not subtle: every later connection is checked against it. Loopback is
    excepted because `make canopy-dev` serves Caddy on `localhost:8080` and
    there is no path to be on — the same reasoning browsers use.
  - **A second enrolment is refused.** The old certificate stays valid at
    Canopy until it expires, so overwriting would leave an identity nobody
    can account for.
- **Spec:** HUB-050…055, spec 02 §2.5 · **Depends on:** P3-T08 · **Size:** M · 🤖

### P3-T09 — Weather worker ✅
- **Spec:** CLD-004, HUB-027 · **Depends on:** P3-T06 · **Size:** S · 🤖
- **Done when:** [x] outlook per site published to `down/weather` hourly; [x] Open-Meteo outage ⇒ last value kept with its timestamp
- **The second box is the one with teeth.** `down/weather` is retained,
  so whatever is published stays on the topic until replaced, and a hub
  stamps nothing itself — HUB-027 ages the forecast by the `at` inside
  the message. Republishing a cached outlook hourly would therefore keep
  a week-old forecast permanently young, and a "rain expected" would
  hold watering for ever. So an outage publishes **nothing**, and an
  unchanged forecast publishes nothing: the retained message keeps its
  own timestamp, which is exactly what the box asks for.
- **An answer with hours but no precipitation is refused**, not read as
  a forecast of no rain. Publishing "dry" from an answer we cannot parse
  would cancel a rain skip that should have happened.
- **The sweep runs every minute and fetches per site hourly.** The first
  version swept hourly and `make canopy-check` caught it: a site created
  just after a sweep had no outlook for most of an hour, and a hub with
  no outlook waters as though the forecast were unknown. A failed fetch
  still counts for the hour, so an Open-Meteo outage is one request per
  site per hour rather than one a minute — it has a fair-use policy and
  no API key.
- **Location at four decimal places (SEC-020)**, about a hundred metres,
  which is finer than any forecast and coarser than a house.
- Eighteen tests, eight mutation checks. `make canopy-check` is **75
  checks** and subscribes with the device certificate to prove the
  outlook reaches a hub's topic carrying the `at` HUB-027 reads.
  - **It is the only check in the file that depends on a third party**,
    so it is gated on Open-Meteo answering and that gate is reported as
    its own check. When it fails the first question should be "is their
    service up?" rather than "what did we break?". 👤 worth moving to
    the nightly job if it ever flaps.

### P3-T10 — Push notifications 👤🤖 🔄 (sender done; the keys and a real phone are 👤)
- **Spec:** CLD-005, PRD-017 · **Depends on:** P3-T06 · **Size:** M
- **Do:** 🤖 FCM + APNs sender, token registration, quiet-hours aware; 👤 create Firebase project and Apple developer keys.
- **Done when:** [ ] test push reaches an Android and an iOS device
- **Progress (23 Dec):** Canopy's half. `PUT`/`DELETE /v1/push-tokens`; a
  `push` queue with one row per phone, filled by `canopy-ingest`; and
  `canopy-workers` sends through FCM's HTTP v1 API and APNs, in a task of its
  own so that a slow push service cannot delay a command. Quiet hours stay
  the hub's (HUB-025). Canopy adds only what a hub cannot know: a routine
  notification that reaches it more than 4 hours late is not sent, a safety
  alarm always is. Tested against stand-ins for Google and Apple, signatures
  included. How to turn it on: `docs/operations/push-notifications.md`.
- **Open:** 👤 the Firebase project and the Apple key; 🤖 the app's half
  (asking permission, registering its token, the two Android channels, opening
  the right screen), which needs the Firebase project's config file and is
  part of P4-T06; then the box above.

### P3-T11 — Backups and monitoring ✅
- **Spec:** 07 §7.1 · **Depends on:** P3-T01 · **Size:** M · 🤖
- **Done when:** [x] daily off-site backup + automated restore test; [x] Prometheus + Grafana (optional compose profile) with a basic dashboard
- **Notes (9 Dec):** a `backup` compose service takes a daily `pg_dump` plus the CA directory (`root.key` excluded: it is meant to live off the machine), encrypts both with `BACKUP_PASSPHRASE`, copies them to any rclone destination (`BACKUP_OFFSITE`, vendor-neutral) and keeps 30 days; its healthcheck fails after 25 h without a backup. `make canopy-restore-test` restores the newest backup, from off-site when set, into a throwaway database and compares table and hypertable counts with the live one; it is also a phase of `make canopy-check` (77/77). The optional `monitoring` profile (`make canopy-monitoring`) runs Prometheus and Grafana, bound to 127.0.0.1, with an overview dashboard. Off-site was tested with rclone to a local directory only; the real target (S3/SFTP) is the owner's choice in P3-T12. An existing `.env` needs `BACKUP_PASSPHRASE` and `GRAFANA_ADMIN_PASSWORD` added. `openssl enc` catches corruption but not tampering (`shortcut:` in `backup.sh`, move to `age`).

### P3-T12 — Deploy to a VPS 👤 ⬜
- **Also:** SMTP delivery, deferred from P3-T03 — `canopy-api` refuses to
  start with `CANOPY_SMTP_URL` set until there is an implementation behind it.
- **Also:** P3-T05's throughput box. Run `cargo test --release -p
  tendrix-canopy-ingest --test throughput -- --ignored --nocapture` on the
  reference VPS and record the figure; that is the measurement CLD-032 asks
  for, and nowhere else counts.
- **Depends on:** P3-T01…T11 · **Size:** S · 👤 VPS + domain + DNS
- **Done when:** [ ] `https://api.<domain>/v1/openapi.json` reachable; [ ] a hub enrols against it
