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
| DEC-007 | 2026-09-26 | No external crates in the Sprint 0 core (sandbox limitation); add serde/proptest/prost in Phase 1 | Partly discharged: serde + proptest + cargo-deny landed in P1-T01; prost waits for P1-T05 |
| DEC-008 | 2026-09-26 | `rumqttd` embedded broker, with Eclipse Mosquitto as the fallback if ACL or load needs aren't met | Superseded by DEC-023: the fallback was taken |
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
| DEC-019 | 2026-09-26 | Commits and PRs carry no AI co-author or attribution lines; the author is the owner's GitHub account, with its private `noreply` email | Accepted (owner) |
| DEC-020 | 2026-09-26 | Rain skip is bounded: wait for forecast rain only while moisture is ≤ 3 points below the low end (`RAIN_SKIP_MAX_DEFICIT`). Found in Terrarium `forecast-wrong` (79 h dry → 0.1 h) | Accepted |
| DEC-021 | 2026-09-26 | Repositories split **by language/toolchain**: `tendrix` (Rust: core, hub, cloud, simulator, Genome, docs), `tendrix-firmware` (embedded Rust), `tendrix-app` (Flutter), `tendrix-console` (React/TS), `tendrix-ha` (Python); later `tendrix-lab` (Python HIL/ML). Shared crates and Genome are consumed by git tag `core-vX.Y.Z`. All private for now | Accepted (owner) |
| DEC-022 | 2026-09-27 | **Tests are written before the feature.** Every feature starts from test cases derived from the spec requirements and decisions; the implementation is then written to satisfy them. Tests are not rewritten to match what the code turned out to do | Accepted (owner) |
| DEC-023 | 2026-09-28 | **Vein is Eclipse Mosquitto**, configured and supervised by `tendrix-vein`, not an embedded `rumqttd`. Exercises the fallback DEC-008 already allowed for: rumqttd has no publish/subscribe authorization hook, so it cannot enforce PRO-030…032, and SAF-001 depends on that enforcement | Accepted |
| DEC-024 | 2026-10-14 | **P1-T10's hub-vs-simulator criterion is plant health and a water ceiling**, not a ±10 % match on water volume. The volume match assumed an equivalence between an in-process simulator and a hub behind a message bus that does not hold | Accepted (owner) |
| DEC-025 | 2026-10-14 | **The REST wire types are defined once, in `tendrix-wire`, and both the hub and Canopy depend on them rather than redefining the shapes.** HUB-062 requires the hub and the cloud to be indistinguishable to a client; two definitions of the same JSON would drift, and the app would be the thing that found out. *(Amended 2026-10-16, P3-T06: the types were in `tendrix-hub-api::dto` and moved to a crate of their own; `hub-api` re-exports them as `dto`.)* | Accepted |
| DEC-026 | 2026-10-16 | **Tendrix competes on capability and local-first operation, not on price against timer kits.** A $25 programmable drip timer waters on a clock with no sensing, no feedback and no safety; Tendrix cannot beat it on price and should not try. The honest position is a grow-room controller's capability (TrolMaster, Growlink, $300–4,600) at a consumer price, with offline operation nobody in that bracket offers. For somebody who genuinely wants pots watered and no data, the right recommendation is Blumat at $93 — saying so is cheaper than a refund | Accepted |
| DEC-027 | 2026-10-16 | **Every Tendrix TLS client is built on the workspace's own `rustls` 0.23 / `tokio-rustls` 0.26, never on an MQTT crate's bundled stack.** `rumqttc` 0.24 and 0.25 both pin a `rustls` old enough to carry five open advisories, two of them a TLS downgrade and a CRL-validation failure, and `cargo deny` refuses them. Pollen therefore uses `mqtt-protocol-core`, a sans-I/O codec, over the TLS stack the hub API already uses | Accepted |
| DEC-028 | 2026-12-08 | **Site 1 is built from Wi-Fi boards on `esp-idf-svc`, not from the Phase 2 device set.** Sensor boards publish straight to Vein over mTLS, leak pads are wired to the Stem, and every board is USB-tethered to the Pi. Takes the `esp-idf-svc` fallback DEC-016 left open, for site 1 only; DEC-016 stays open for the battery devices | Accepted (owner) |
| DEC-029 | 2026-12-08 | **A Stem carries out a close whatever its `seq`; only opens must be newer than the last command (PRO-021 amended).** A close can only stop water. Refusing a stale one bought nothing and cost a valve held open until its lease ran out when the hub retried an unacked close (same `seq`) or startup closes arrived out of order. A stale close never lowers the Stem's last `seq`, so replayed opens stay refused | Accepted (owner) |
| DEC-030 | 2026-12-13 | **A command's signature also covers `target`** (signing domain `tendrix-command-v2`). The target says which service reads the command, and the same bytes mean different things to each: field 13 is `water_now` to Cambium and `reset_lockout` to Heartwood. Left unsigned, whoever controls the broker could turn a genuine "water now" into a lockout reset nobody confirmed (SAF-021, SEC-005) | **Proposed, for the owner's review** |
| DEC-031 | 2026-12-27 | **Canopy sends a setting again until the hub confirms it.** Every 5 minutes `canopy-workers` repeats the newest unconfirmed zone, mode, plant profile or Away setting. A request to act (water, approve, hold, resume, lockout reset) is never repeated. Replaces the retained `down/config` topic of spec 06 §6.7, which was never built | **Proposed, for the owner's review** |
| DEC-032 | 2026-12-27 | **AGPL-3.0 for the hub, Canopy, Console and firmware; Apache-2.0 for the app, the Home Assistant integration and the shared crates** | **Proposed, for the owner's review** |

## Interactive session record — 2026-09-26

The owner answered four open questions. Options offered, with the
recommendation marked, and the answer given:

1. **Which tiers in v1?**
   Options: *Sprout + Garden (recommended)* · Sprout + Garden + Terrace · Garden only.
   **Answer: Sprout + Garden.** → DEC-010

2. **Which market first?**
   Options: *One home market first (recommended)* · Two markets · Global (FCC, CE and others).
   **Answer: "Just focus on development, no certification or region-specific for now."** → DEC-014

3. **Which cloud hosts Canopy?**
   Options: *A large cloud provider (recommended)* · A regional cloud provider · Self-hosted (EMQX on any VPS).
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

### DEC-022 — Tests first, from the spec
Requested by the owner. The order matters: a test written after the code tends
to describe the code, not the requirement, so a wrong implementation ends up
with a passing test that locks the mistake in. Writing the test first from the
requirement ID keeps the spec as the thing being checked.

In practice, for every task:

1. Read the spec requirements the task lists (`PRD-`, `HUB-`, `SAF-`, …).
2. Write the test cases for them, named after the behaviour, and watch them
   **fail** for the right reason. A test that has never failed has proven
   nothing.
3. Write the implementation until they pass.
4. If a test and the implementation disagree, the **spec decides**. Either the
   code is wrong and gets fixed, or the spec is wrong and is changed
   deliberately — in the same PR, with the reason recorded. Never quietly
   adjust the test to whatever the code does.

Weakening or deleting a test to make a build green is the specific failure this
decision exists to prevent. For `SAF-` requirements it is not permitted at all;
`docs/plan/traceability.md` must always name a test that fails without the
behaviour.

### DEC-023 — Vein is Mosquitto, not embedded rumqttd
Supersedes the broker half of DEC-008, which already named Mosquitto as the
fallback "if ACL or load needs aren't met". The ACL need is not met.

`rumqttd` 0.20 offers exactly two security controls:

* `external_auth`, a `Fn(client_id, username, password) -> bool` invoked **once,
  at connect time**; and
* `validate-tenant-prefix`, which namespaces every topic by the client
  certificate's CN so tenants cannot see each other.

Neither can express PRO-030. Tenant prefixing isolates devices *from each other*
but says nothing about who may publish within a prefix, and the hub services
have to reach into device topics, so they cannot be separate tenants. Searching
the crate for an authorization hook finds only wire-protocol `NotAuthorized`
reason codes — there is no callback on publish or subscribe to hang a rule on.

This matters more than a normal feature gap. `docs/plan/traceability.md` maps
**SAF-001** ("no valve opens except through Heartwood") to "Vein ACL tests
(P1-T07)". The architecture's central safety claim is that Cambium, the app and
the cloud can only *ask*; the broker is what makes that true at runtime rather
than by convention. A broker that cannot refuse a publish to `dev/+/cmd` leaves
SAF-001 resting on every service being well-behaved.

Two further points against rumqttd here:

* Its certificate features (`verify-client-cert`, `validate-tenant-prefix`)
  require a TLS feature, and its `use-rustls` default pulls the `rustls-webpki`
  advisories in DEVELOPMENT.md finding 20.
* Mosquitto's `pattern` ACLs with `%c`/`%u` substitution express PRO-031
  ("devices may publish only to their own `dev/<own_id>/…`") directly, and
  `per_listener_settings` lets the service listener and the device listener carry
  different rules — which is the two-listener split HUB-030 already describes.

**The cost, stated plainly:** the hub gains an external process and a packaging
dependency, and Tendrix loses the "one static Rust binary" property for this one
service. `tendrix-vein` therefore owns the configuration rather than the
protocol: it renders `mosquitto.conf`, the ACL files and the credentials from
the site configuration, validates them, and supervises the broker.

Not chosen: EMQX (already used for Canopy, DEC-015) would blow NFR-001's 150 MB
hub budget on its Erlang VM; writing an authorizing MQTT proxy in front of
rumqttd means writing a broker.

### DEC-024 — compare the garden, not the litres
The original Done-when asked that hub + devsim reproduce Terrarium's
`balcony-summer` results within ±10 %. Measured, the hub keeps **every zone out
of dry stress, exactly matching Terrarium**, on **80 % of the water**.

The gap is not a defect and not sampling. Running devsim at the per-minute rate
Terrarium feeds its rules engine, instead of PRD-001's ten minutes, produced
byte-identical totals — so it is not stale readings. What remains is structural:
over a broker a decision reaches Heartwood a tick later than in process, and
with `max_concurrent = 1` that changes which zone wins a watering window. Two of
four zones water less; the other two match.

So the ±10 % was measuring an equivalence that cannot hold once commands take a
tick to land, and the thing it was standing in for — "the distributed hub looks
after the garden as well as the simulator" — is better measured directly:

* **per zone**, no more dry stress and no more waterlogging than Terrarium (a
  total would let one parched zone hide behind three healthy ones);
* no more water used and no more drained;
* the hub finishes with no lockout and no latched valve faults;
* and a floor at 50 % of Terrarium's water, because watering a tenth of what is
  needed would also keep a short run out of dry stress, and that must not read
  as success.

Using *less* water for the same plant health is what PRD §3 asks for, so the
criterion treats it as a pass and the floor catches a collapse.

**This does not weaken the comparison to make a test green.** It was changed
deliberately, with the measurement recorded, and the test still fails on a
regression in any direction that matters: a drier zone, a wetter one, more water,
more waste, a lockout, or a collapse in watering.

### DEC-027 — one TLS stack, chosen by us

Three times now a component has needed to speak TLS to something, and
three times the obvious crate wanted to bring its own stack.

`canopy-ingest` needed to subscribe to EMQX; `rumqttc`'s `use-rustls`
feature pulls `rustls-webpki` 0.102.8 and `rustls-pemfile`, which between
them carry five open advisories — RUSTSEC-2026-0346 and -0349 (a `Debug`
impl exposing session secrets, and an unauthenticated ServerHello able to
downgrade later connections to classical key exchange), RUSTSEC-2026-0049
and a sibling in webpki's CRL and name-constraint handling, and
RUSTSEC-2025-0134 for the unmaintained PEM parser. That became CLD-009:
the broker forwards over HTTP instead. `canopy-workers` needed to publish,
and used the broker's HTTP API for the same reason.

**Pollen cannot dodge it.** HUB-050 is explicit — MQTT over TLS 1.3 to
Canopy's EMQX with the hub's client certificate — and there is no HTTP
alternative for a device that has to hold a subscription. `rumqttc` 0.25
was checked and is no better than 0.24.

So the rule, rather than a third ad-hoc dodge: **the protocol crate
supplies the protocol and we supply the transport.**
`mqtt-protocol-core` is sans-I/O — it encodes and decodes packets and
performs no network calls — and it runs over `tokio-rustls` 0.26 and
`rustls` 0.23, which `tendrix-hub-api` already uses for its own listener
and which `cargo deny` passes.

The cost is that reconnection, keepalive and the session state machine
are ours to write and test rather than inherited. That is a real cost and
the right side of the trade: a hub holding a long-lived TLS session to
the internet is exactly the thing that should not be running a
key-exchange downgrade vulnerability, and "we did not choose the stack"
is not an answer.

Sans-I/O also makes the awkward parts testable. A reconnect storm, a
half-open socket, a server that stops reading — all of those are a few
lines of a fake transport rather than a container and a packet filter.

### DEC-026 — compete on capability, not on price

The private market notes §1 found four markets, not one, and Tendrix had
been implicitly judged against the cheapest of them.

A programmable drip timer is $13–35 and waters eleven pots. It has no soil
sensing, no feedback, no leak shutoff and no history: it waters on a clock
and keeps watering if a tube pops off. Tendrix cannot reach that price —
the hub alone is $120 of BOM — and a version that did would have to drop
the things that make it worth building.

The functional peers are grow-room controllers: TrolMaster Aqua-X at
$322–349 before sensors, Growlink's two-room kit at $4,586. Against those,
a Tendrix build is competitive on price *and* has two things none of them
has: it keeps deciding with the internet down, and its safety core is
separable and auditable.

Two consequences, which are the point of writing this down:

* **No cheap SKU that drops the sensing.** The moment a Tendrix product
  waters on a timer it is a worse timer, sold against companies that make
  millions of them.
* **Recommend the competitor when it is right.** For eleven indoor pots
  with no data requirement, Blumat at $93 is better value than Tendrix will
  ever be. Saying so in the documentation costs nothing and is cheaper than
  the support load and the refund.

### DEC-025 — one definition of the REST shapes, not two

**Amended 2026-10-16 (P3-T06).** The shapes now live in `crates/wire`
(`tendrix-wire`) rather than in `crates/hub-api/src/dto.rs`, and
`tendrix-hub-api` re-exports them as `dto` so nothing on the hub side
changed. The decision is unchanged in substance — one definition, depended
on by both — and only the file moved.

What forced it: `canopy-api` would otherwise have had to depend on the whole
hub API to reach four hundred lines of structs, dragging mDNS, a TLS
listener and the hub's MQTT client into a cloud container with no use for
any of them. The one conversion that *does* belong to the hub,
`From<rings::Point>`, is behind a `rings` feature that only `hub-api`
enables: Canopy reads its history out of PostgreSQL and has no business
acquiring the hub's SQLite store.

HUB-062 says the hub serves "the same resource model and JSON shapes as the
Canopy REST API". A client — the app, the Home Assistant integration — is
supposed to be unable to tell which it is talking to, and to switch between
them by changing a prefix.

Two implementations of that promise is one too many. If Canopy defines its own
`Zone` struct in Phase 3, the two drift the first time either side adds a
field, and nothing in either codebase notices: each has tests, each passes, and
the app discovers it on someone's balcony. So the shapes are defined once, in
`crates/hub-api/src/dto.rs`, and Canopy depends on that module.

Two consequences worth stating, because they are the cost of the decision:

* **`dto` must not depend on hub-only machinery.** It holds serde types and
  conversions from the domain types, nothing else — no database handles, no
  bus. Canopy populates the same structs from Postgres.
* **The DTOs are deliberately *not* the domain types.** `seed::Mode`
  serializes as `"Auto"` where the API promises `"auto"`, and `msg::Alarm` as
  `{"Leak":{…}}` where the app wants `{"kind":"leak",…}`. Deriving `Serialize`
  on the domain types and skipping this module would make a refactor in `seed`
  — a crate with no idea the API exists — a breaking change for every client.

The contract tests in `crates/hub-api/tests/api.rs` are what makes this
enforceable rather than aspirational: they assert the field names the spec
lists, so a rename fails here rather than in the field.

### DEC-028 — site 1 runs on Wi-Fi boards and ESP-IDF

The first real site is the owner's home, and after 2026-12-25 nobody
who can repair hardware will be there (docs/plan/site-1.md). The Phase 2
device set — battery Roots on ESP-NOW, a separate Guard, a hub radio — needs
deep sleep, a radio link and its pairing, none of which has run on a board.
Seventeen days is not enough to make all of that trustworthy, and an
untrustworthy device in a house nobody can visit is worse than no device.

So site 1 uses what is already proven elsewhere:

* **`esp-idf-svc`** for Wi-Fi, MQTT and TLS 1.3 — Espressif's own, used in
  production for years — in `tendrix-firmware/fw-idf`, outside the no_std
  workspace (another target, nightly, ESP-IDF's C).
* **The rules stay in `fw-common`, tested on the host**: the lease table,
  debounce, soil calibration, the wire format (checked against
  `tendrix-genome`'s prost types). `fw-idf` only wires them to pins.
* **The same topics** (`dev/<id>/telemetry|ack|cmd`) and the same Genome
  messages, so nothing on the hub knows these boards are different.
* **Leak pads on the Stem**, reported as Guards 50 and 51 (SAF-026), so the
  pump stops locally on wet without waiting for the hub.

DEC-016 is not decided by this: the battery devices still need the
`esp-hal` spike. If ESP-IDF proves itself here, that is evidence for the
fallback, not a decision.

### DEC-029 — a stale close still closes

PRO-021 said the Stem ignores any stale or replayed `seq`. For an open that
is the point: a delayed or replayed "open" must never water. Applied to a
close it protects nothing — the worst a replayed close can do is stop water
early, which every other rule already treats as the safe outcome — and it
had a cost that the P1-T08 restart fix made likely:

* Heartwood retries an unacknowledged command with the **same** `seq`. If
  the first close arrived and only its ack was lost, the retry was refused.
* At startup Heartwood sends a close for every output in one burst; if two
  arrive out of order, the lower `seq` was refused.

The ack still told the truth (PRO-022), and the lease still closed the
valve within 90 s, so nothing unsafe followed. But "within 90 s" is 90 s of
water that Heartwood had already decided to stop.

So a close is carried out whatever its `seq`, and **`last_seq` only ever
moves forward** — `max(last_seq, seq)` — because a stale close that moved it
back would readmit the replayed opens PRO-021 exists to refuse. Tests in
`tendrix-firmware/fw-common/tests/lease.rs`: `a_stale_close_still_closes`,
`a_repeated_close_is_not_refused`, `a_stale_close_does_not_let_old_opens_back_in`
(the last fails if `last_seq` is set rather than raised).

### DEC-030 — a signed command says who it is for

`SignedCommand.target` was outside the signature. The signing exists so that a
compromised broker cannot command a hub, and a broker can change any field the
signature does not cover. Heartwood's `Command` and Cambium's `CambiumCommand`
number their variants from 10 independently, and protobuf skips fields it does
not know, so a redirected command decodes without an error.

Heartwood still refuses to clear a lockout while a leak sensor is wet, and no
limit could be exceeded this way. What was lost is the person's confirmation.

Renumbering the variants so that they never overlap was the alternative. It
fixes this pair only, and the next message type would have to remember it.

Both halves change together: a hub with the old code refuses commands from a
new Canopy, and the reverse. No hub is deployed, so nothing needs a migration.
Tests: `a_signed_command_cannot_be_redirected_to_another_service` (Pollen) and
`changing_the_target_changes_the_signature` (`tendrix-command`).

### DEC-031 — settings are repeated, actions are not

A setting changed in Canopy went to the hub as one command. If the hub was
offline the command expired after its window, and the hub kept the old setting
while Canopy showed the new one.

Spec 06 planned a retained, signed `SiteConfigUpdate` on `down/config`. That is
a new message, a new ACL entry, new code in the hub to apply and answer it, and
a second path for something that commands already do. Repeating the command
needs none of it: the hub already checks the signature, applies the setting and
answers, and applying the same setting twice changes nothing.

The rules, each with a test in `canopy-workers/tests/settings.rs`:

* Only settings. A "water now" that arrives three days late is the one thing
  this must never cause.
* Only the newest for each zone, plant or site, or an old value would undo a
  newer one.
* Not after a refusal (`invalid`, `unknown_zone`): the hub has answered.
* Five minutes apart, which is longer than a hub remembers a command id, so the
  repeat is not refused as already seen.

What it costs: a hub that is off for a week gets each open setting up to five
minutes after it returns, not at once.

### DEC-032 — two licences

The owner asked for freedom for users and control for the owner. A public
repository without a licence gives users no right to run the code at all.

* **AGPL-3.0-only** for what makes up the product: hub, Canopy, Console,
  firmware. Anyone may use, change and self-host it, also in a business. Who
  distributes a changed version, or offers it to others over a network, must
  give those users its source.
* **Apache-2.0** for the parts meant to be built into other software: the app,
  `tendrix-ha`, and the crates `seed`, `cambium`, `heartwood`, `genome`,
  `wire` and `command`. The app links three of these, and the GPL family fits
  badly with the terms of Apple's store.

What the owner keeps: the copyright, so the same code can also be sold under
other terms, and the name, which neither licence grants. That first point holds
only for code the owner wrote. **Before merging the first outside contribution,
agree in writing that it may be relicensed**, or that part stays AGPL for the
owner too.

Not chosen: MIT or Apache for everything (a company could sell a closed
Tendrix), and the Business Source License (users could not rely on it as open
source). A version once published stays available under the licence it had.
