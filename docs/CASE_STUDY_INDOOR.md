# Case study — Mr YJJ's indoor garden, two rooms, two zones

A walkthrough of Tendrix as the finished product: what Mr YJJ buys, how he
installs it, what happens on the wire at each step, and what the system does
on an ordinary Tuesday and on a bad one.

> **This describes the finished product, not today's code.** The mobile app
> is Phase 4, BLE provisioning is P2-T14, and the hub↔cloud sync (Pollen) is
> P3-T08. Where a step is not built yet this document says so in a footnote
> rather than pretending. See `docs/plan/` for what is actually done.

---

## 1. What he has

Mr YJJ grows herbs and leafy greens indoors in two rooms of his flat:

| | Room A — study | Room B — spare bedroom |
|---|---|---|
| Plants | 6 pots: basil, mint, parsley | 5 pots: lettuce, rocket |
| Light | South window + a grow lamp | North window only |
| Floor | Engineered wood | Carpet |
| Water | 10 L reservoir under the desk | 10 L reservoir in the wardrobe |

Eleven pots, two rooms, two watering groups. He is out three days a week and
away for a fortnight each summer.

## 2. Which tier — and why it is not the obvious one

| | Sprout (Solo Stem) | Garden (Grove Hub) |
|---|---|---|
| Scale | 1–8 pots, 1–2 zones | 8–60 pots, 2–8 zones |
| Brain | The Stem itself | Grove Hub |
| Works with the internet down | Yes | Yes |

Eleven pots and two zones sits on the boundary, and on pot count alone
Sprout looks close enough. **It is the rooms, not the pots, that decide.**

A Solo Stem is one box with one pump. Two rooms means either running tube
between them through a doorway — which is a trip hazard and the first thing
to be unplugged by a vacuum cleaner — or carrying water from one reservoir
to the other, which is the chore the whole system exists to remove.

So: **Garden tier**, one Grove Hub, and one Stem per room with its own
reservoir and pump. Each room is self-contained in plumbing; only
information crosses the hallway.

Two indoor-specific consequences worth stating up front:

* **Leak detection matters more indoors than out.** Outdoors a leak wastes
  water. On Mr YJJ's engineered wood floor it costs a floor. He gets a Guard
  per room, laid at the lowest point by the reservoir.
* **Weather features switch themselves off.** Zones are marked
  `outdoor: false`, so rain-skip (PRD-006) and the heat trigger (PRD-007) do
  not apply. The watering window defaults to 08:00–20:00 rather than the
  outdoor 05–09 / 18–21 (PRD-005).

## 3. What he buys

| Qty | Thing | Why |
|---|---|---|
| 1 | Grove Hub (Raspberry Pi 5 + case + PSU + NVMe) | Runs everything locally |
| 1 | Grove radio (ESP32-C6 on the hub's USB) | Talks to the battery nodes |
| 2 | Stem | One per room: pump, valve, tank level |
| 2 | 12 V diaphragm pump + 10 L reservoir | One per room |
| 2 | Root (soil moisture) | One per zone |
| 1 | Leaf (air temp / humidity / light) | Room A, where the lamp is |
| 2 | Guard (leak rope) | One per room, by the reservoir |
| — | 4 mm microtube, pressure-compensating emitters, stakes | 11 pots |

Roots, Leafs and Guards are battery nodes. Stems and the hub are mains-powered.

### What that costs

Parts prices from `docs/PROTOTYPE_HARDWARE.md` (Seoul, 2026-09-27,
₩1,360 = US$1). **These are prototype parts in quantity one or two** — dev
boards and breakouts, no PCB, no case, no assembly. See
`docs/MARKET_AND_COST.md` for what the same thing would cost built properly
and how it compares to what else is on the market.

| Group | Qty | Comfortable | Lean |
|---|---|---|---|
| Grove Hub — Pi 5 8 GB, NVMe HAT + SSD, microSD, PSU, cooler, case, RTC | 1 | ₩384,000 | ₩262,000 |
| Grove radio — ESP32-C6 + cable | 1 | ₩18,500 | ₩18,500 |
| Stem — ESP32-C6, 2× driver, current sense, watchdog, 12 V PSU, case | 2 | ₩122,600 | ₩107,000 |
| Root — ESP32-C6, probe, cells, potting | 2 | ₩86,700 | ₩86,700 |
| Leaf — ESP32-C6, SHT45, VEML7700, cells | 1 | ₩73,500 | ₩59,000 |
| Guard — ESP32-C6, 1 m leak rope, cells | 2 | ₩74,000 | ₩74,000 |
| Water — pump, 10 L tank, level sensor, NC valve, float switch | 2 rooms | ₩152,000 | ₩112,000 |
| Plumbing — 20 m microtube, 20 emitters, stakes, barbs, filter | — | ₩55,000 | ₩55,000 |
| Consumables — epoxy, coating, headers, wire | — | ₩35,000 | ₩25,000 |
| **Total** | | **₩1,001,000 (~$736)** | **₩799,000 (~$588)** |

Running costs: hub ~5 W ≈ ₩430/month · AA lithium cells once a year
≈ ₩27,000 · Canopy on a VPS ≈ ₩10,000/month, **or nothing if he runs
hub-only**.

Three things that only become obvious once the numbers are written down:

* **No pressure regulator or mains filter.** The ₩40,000 line in the
  prototype list is for mains-pressure outdoor runs. A 12 V diaphragm pump
  at ~1 bar feeding eleven emitters needs a ₩5,000 inline filter and
  nothing else. The largest single indoor saving.
* **He gets no flow checks, and the spec expects that.** Eleven pots at
  1–2 L/h is about 0.2–0.37 L/min. `PROTOTYPE_HARDWARE.md` §5 concludes
  nothing under roughly ₩50,000 resolves that, and HW-053 already says
  zones below the meter's minimum run without flow checks. The meter that
  *would* work is ₩180,000 **per room**.
* **So buy the level sensor, not the float switch.** With no flow meter,
  the reservoir level *is* the flow measurement: the pump runs, the level
  drops, and if it does not, something is wrong. A float switch only says
  "empty", which is too late to catch a stuck valve. This is the one line
  where the lean column is the wrong answer.

### Is this the right tier for him after all?

Honest answer: **possibly not, and it is worth saying so.** Two Solo Stems
— one per room, no hub — would cost roughly ₩560,000 in prototype parts and
perhaps $260–320 at retail, against $730–830 for this build. What he would
lose is one site in the app, the local REST API, and a shared Leaf.

`docs/MARKET_AND_COST.md` §2 sets that out. It is an open product question,
not something this document should pretend to have settled.

---

## 4. The shape of the thing

```
  ROOM A (study)                              ROOM B (spare bedroom)
  ┌────────────────────────────┐              ┌────────────────────────────┐
  │  Root A   Leaf A   Guard A │              │  Root B          Guard B   │
  │   (bat)    (bat)    (bat)  │              │   (bat)           (bat)    │
  │     └────────┼────────┘    │              │     └───────┬───────┘      │
  │              ╎ ESP-NOW     │              │             ╎ ESP-NOW      │
  │   ┌──────────┴──────────┐  │              │  ┌──────────┴──────────┐   │
  │   │  Stem A  (mains)    │  │              │  │  Stem B  (mains)    │   │
  │   │  pump + valve +     │  │              │  │  pump + valve +     │   │
  │   │  tank level         │  │              │  │  tank level         │   │
  │   └──────────┬──────────┘  │              │  └──────────┬──────────┘   │
  │      tube to 6 pots        │              │     tube to 5 pots         │
  └──────────────┼─────────────┘              └──────────────┼─────────────┘
                 ╎ ESP-NOW                                   ╎ ESP-NOW
                 └──────────────────┬──────────────────────┘
                                    ╎
                         ┌──────────┴───────────┐
                         │   Grove radio (USB)  │
                         ├──────────────────────┤
                         │      GROVE HUB       │
                         │  Vein · Heartwood ·  │
                         │  Cambium · Rings ·   │
                         │  hub-api · Pollen    │
                         └─────┬──────────┬─────┘
                       Wi-Fi   │          │  LAN, :8443, mDNS
                               │          └──────────────► phone / Home Assistant
                               │                            (works with the
                               │                             internet down)
                      ┌────────┴────────┐
                      │  Internet       │
                      └────────┬────────┘
                               │ mTLS :8883
                    ┌──────────┴───────────┐
                    │       CANOPY         │
                    │  EMQX · Postgres +   │
                    │  TimescaleDB ·       │
                    │  canopy-api · ingest │
                    │  · workers · Caddy   │
                    └──────────────────────┘
```

**The important line in that picture is the one between the hub and the
internet.** Everything that decides whether a valve opens lives above it.
Canopy is for history, remote access and notifications; pull the router out
of the wall and Mr YJJ's plants are still watered (PRD-021).

![Mr YJJ's two rooms](images/yjj-two-rooms.svg)

---

## 5. Installation, step by step

### Day 0 — plumbing, before any electronics

1. Reservoir on the floor in each room, pump inside it.
2. 4 mm microtube from the pump along the pots, a pressure-compensating
   emitter per pot (1 L/h for herbs, 2 L/h for the lettuce).
3. Guard's leak rope laid on the floor around the reservoir — the lowest
   point, where water would actually go.
4. Root probe pushed into a representative pot per room: *middle of the
   group, not the wettest or the driest*, about two thirds of root depth.
5. Fill the reservoirs. Do not power anything yet.

### Step 1 — Account

Mr YJJ installs the app and registers with email and password.

```
POST /v1/auth/register    { email, password }      → 202
  ↳ Canopy mails a verification link (24 h, single use)
POST /v1/auth/verify      { token }                → 204
POST /v1/auth/login       { email, password }      → 200
      { access_token (JWT EdDSA, 15 min),
        refresh_token  (opaque, 30 days, rotates on every use) }
```

The refresh token rotates on each use, and if one is ever presented twice
Canopy revokes that whole login — the honest interpretation of "two parties
hold this token and I cannot tell which is the thief".

### Step 2 — Site

He creates the site "Flat" with his location (used for weather, which these
zones will ignore, and for the local-time calendar that daily budgets and
quiet hours are counted against).

```
POST /v1/sites  { name: "Flat", lat, lon, tz: "Asia/Seoul", topology: "hub" }
  → 201, and he is its owner
```

### Step 3 — The Grove Hub joins the Wi-Fi and gets an identity

This is the one genuinely intricate step, and it happens once.

```mermaid
sequenceDiagram
    participant A as App (Mr YJJ)
    participant H as Grove Hub
    participant C as Canopy
    participant E as EMQX

    A->>A: scan QR on the hub<br/>tendrix://p/<device_id>/<setup_code>
    A->>C: POST /v1/sites/{id}/claim-tokens
    C-->>A: claim token (single use, 30 min)
    A->>H: BLE connect
    A->>H: SPAKE2 using setup_code → session key
    Note over A,H: the code is only on the label,<br/>so the neighbour cannot do this
    A->>H: Wi-Fi SSID + password + claim token (encrypted)
    H->>H: join Wi-Fi, generate a key pair
    H->>C: POST /v1/devices/enroll { CSR, claim token, kind: "hub" }
    Note over C: verifies the CSR is signed by its own key,<br/>spends the claim token, issues from the<br/>Tendrix device CA
    C-->>H: certificate + chain + Canopy's command-signing public key
    H->>H: pin that public key
    H->>E: connect, mTLS
    E->>C: may this certificate connect? may it use this topic?
    C-->>E: allow — canopy/<site>/… and nowhere else
    H-->>A: online
```

Three things that step buys:

* The hub's private key **never leaves the hub**. Canopy signs a request, it
  does not hand out keys.
* The claim token is single-use and 30 minutes, so a token photographed over
  his shoulder is worth nothing by dinner.
* The hub pins Canopy's **command-signing key**. From now on it will ignore
  any "water now" that is not signed by that exact key — including one from
  somebody who has broken into the broker.

### Step 4 — The battery nodes

For each Root, Leaf, Guard and Stem: **hold the button for five seconds**.
The LED pulses; the device enters a two-minute pairing window and the Grove
radio adopts it over ESP-NOW, keying the link so later frames are encrypted.
The hub registers it with Canopy on Mr YJJ's behalf — he never types a claim
token for a sensor.

He names them as he goes: *Root — herbs*, *Guard — study floor*, and so on.

> Holding the same button for **fifteen** seconds is a factory reset, which
> erases the key and the pairing. The gap between five and fifteen is
> deliberately large, and the app shows what a release would do while the
> button is held.

### Step 5 — Zones

```
Zone 1 "Herbs"    room A   Root A    Stem A valve 1   profile: basil
Zone 2 "Greens"   room B   Root B    Stem B valve 1   profile: lettuce
```

For each: pick the plant from the Almanac, assign the Root and the Stem
valve, say how many emitters and of what rate (this sets `expected_lpm`, the
figure stuck-valve detection compares against), mark it **indoor**, and leave
the mode at the default — **Ask**.

He does not set moisture thresholds. The Almanac profile does that.

### Step 6 — Prove it works before trusting it

A 30-second test run per zone, from the app. He watches:

* the pump runs and the tube pressurises,
* water reaches the furthest emitter,
* the Root's reading moves within a few minutes,
* nothing drips where it should not.

Then he deliberately touches a wet cloth to Guard A's rope. **Everything
closes within two seconds**, the app shows a leak alarm, and the site goes
into lockout. He confirms he has checked, clears it, and now knows the
safety path works rather than hoping.

Elapsed time: about half an hour, most of it plumbing.

---

## 6. An ordinary Tuesday

```mermaid
flowchart TD
    A["Root reports moisture<br/>every 10 min"] --> B{"Below the profile's<br/>low end?"}
    B -- no --> Z["Nothing. Zone card green."]
    B -- yes --> C{"Inside the window?<br/>indoor default 08:00–20:00"}
    C -- no --> D{"Critically dry?<br/>≥10 points below"}
    D -- no --> Z2["Wait for the window"]
    D -- yes --> E
    C -- yes --> E{"Daily budget left?<br/>default 30 min"}
    E -- no --> F["Notify: budget reached"]
    E -- yes --> G{"Zone mode"}
    G -- Watch --> H["Notify only:<br/>'Herbs are dry'"]
    G -- Ask --> I["Notify + Approve button"]
    G -- Auto --> J["Water"]
    I -- approved --> J
    J --> K["Cycle and soak:<br/>pulse 60 s, soak 10 min,<br/>repeat until target"]
    K --> L["Heartwood opens the valve<br/>on a 90 s lease"]
    L --> M["Stem closes on its own<br/>if the lease is not renewed"]
```

Mr YJJ starts in **Ask**: for a fortnight the app proposes and he taps
approve, and he can see whether he agrees with its judgement. When he does,
he switches the herbs to **Auto** and leaves the greens in Ask because
lettuce bolts if he gets it wrong.

**Cycle and soak** is why the pots do not flood: 60 seconds of water, ten
minutes for it to spread, measure again, repeat if still dry. Pouring the
whole allowance in one go runs most of it out of the drainage holes.

### The lease, which is the single most important safety idea

Heartwood does not tell a Stem "open the valve". It says **"you may hold
valve 1 open for the next 90 seconds"**, and renews that every 30 seconds
while watering should continue.

So if the hub crashes, loses power, or the radio link breaks mid-cycle, the
Stem closes the valve by itself within 90 seconds. **Nothing has to notice
the failure for the garden to be safe.** The failure mode of the whole
system is "stops watering", never "keeps watering".

---

## 7. A bad Tuesday

| What happens | What Tendrix does |
|---|---|
| **Guard's rope gets wet** | Every valve closed and the supply off **within 2 seconds**. Site locked out. Alarm notification, which ignores quiet hours. Nothing waters again until Mr YJJ confirms he has looked. |
| **Reservoir runs dry** | Tank level low → notification; watering suspended for that room. The other room is unaffected. |
| **A valve sticks open** | Flow continues after the valve was told to close; measured flow disagrees with `expected_lpm` → fault raised, supply off, lockout. |
| **Stem stops answering** | Lease is not renewed → the Stem closes on its own. The hub marks it offline after 180 s and notifies. |
| **Wi-Fi router dies** | Nothing changes indoors. Watering, safety and the local app all keep working; the hub queues telemetry and uploads it when the link returns. |
| **Hub loses power mid-cycle** | Valves close when the lease lapses. On boot Heartwood reloads its persisted state and starts from "everything closed". |
| **He is away for a fortnight** | Away mode: the app reports daily, and the budget and lockout rules are unchanged. He can approve or water remotely through Canopy — each command signed by the key the hub pinned at enrolment, with an expiry, so a replayed command does nothing. |

Quiet hours (22:00–07:00) hold back routine notifications. **Safety alarms
are always delivered** — a leak at 3 a.m. is exactly when he needs to know.

---

## 8. What is stored, and where

| | On the hub | In Canopy |
|---|---|---|
| Raw readings | ~1 year, SQLite (Rings) | 90 days, TimescaleDB |
| Hourly averages | yes | kept while the site exists |
| Events (watering, alarms) | yes | kept while the site exists |
| Credentials | per-service broker tokens, 0600 | argon2id password hash; tokens only as SHA-256 |

Deleting the site in Canopy deletes its data — that cascades in the schema
rather than waiting for a cleanup job, so it cannot be half-done.

---

## 9. What this would cost him in attention

* **Week 1:** approve a few proposals, check the emitters are even.
* **Steady state:** glance at two green cards. Refill two reservoirs every
  10–14 days — the only recurring physical chore.
* **Monthly:** a report of water used per zone.
* **Yearly:** replace Root/Leaf/Guard batteries (AA lithium, ~1 year).

---

## Footnotes — what is actually built today

| Step | State |
|---|---|
| Account, site, zones, history, commands over REST | ✅ built (P3-T01…T06) |
| Device CA, claim tokens, enrolment, mTLS, per-site ACL | ✅ built (P3-T04) |
| Telemetry ingest into TimescaleDB | ✅ built (P3-T05) |
| Hub: safety, rules, history, local API, packaging | ✅ built (Phase 1) |
| Signed commands reaching the hub | ⬜ P3-T07 |
| Hub ↔ Canopy sync (Pollen) | ⬜ P3-T08 |
| Notifications, weather | ⬜ P3-T09, P3-T10 |
| Firmware on real boards | 🔄 Phase 2 — logic done, hardware needed |
| BLE provisioning (step 3's QR/SPAKE2) | ⬜ P2-T14 |
| Mobile app | ⬜ Phase 4 |
