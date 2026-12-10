# Hardware requirements and cost — is it worth it for a small indoor garden?

This document answers two questions for someone new to Tendrix:

1. **What hardware does a Tendrix install need?**
2. **What does it cost, and is that reasonable for a small indoor garden?**

It is a summary. The detail lives in:

| Document | What it adds |
|---|---|
| [`spec/03-hardware.md`](spec/03-hardware.md) | The requirements (`HW-0xx`) and target costs at volume |
| [`PROTOTYPE_HARDWARE.md`](PROTOTYPE_HARDWARE.md) | Exact parts, with alternatives and shop links, for the prototype bench |
| [`CASE_STUDY_INDOOR.md`](CASE_STUDY_INDOOR.md) | A two-room, 11-pot indoor install, itemised |
| [`MARKET_AND_COST.md`](MARKET_AND_COST.md) | Volume BOM, competitors, and the "the hub is the problem" finding |
| [`HARDWARE_MANUFACTURING.md`](HARDWARE_MANUFACTURING.md) | How boards get made, and what each production stage costs |

**About the prices.** All prices below come from those documents: Seoul
quotes, 27 Sep 2026, at ₩1,360 = US$1, for prototype parts bought one or
two at a time (dev boards and breakout boards, no custom PCB, no case).
They have not been re-quoted for India or anywhere else; re-quote them
before buying.

---

## 1. The devices

```mermaid
flowchart LR
    subgraph battery["Battery nodes (ESP-NOW radio)"]
        root["Root<br/>soil moisture<br/>2×AA, ~12 months"]
        leaf["Leaf<br/>air temp, humidity, light<br/>optional"]
        guard["Guard<br/>leak pad or rope + beeper<br/>2×AAA, ~24 months"]
    end
    subgraph mains["Mains powered"]
        stem["Stem<br/>valves + pump driver<br/>12 V adapter"]
        hub["Grove Hub<br/>Raspberry Pi<br/>Garden tier only"]
    end
    water[("Pump + tank,<br/>or tap + valves;<br/>drip tube, emitters")]
    root --> stem
    guard --> stem
    leaf -.-> stem
    root -.Garden tier.-> hub
    stem --> water
    hub <-.Garden tier.-> stem
```

| Device | Job | Needed? | Built from (prototype) | Spec |
|---|---|---|---|---|
| **Root** | Soil moisture (and temperature) in one pot or a group of similar pots | **Yes**, one per zone at least | ESP32-C6 board, capacitive probe, lithium AA cells, epoxy | HW-001…008 |
| **Guard** | Detects water on the floor; shuts everything off and beeps | **Yes indoors**: a leak costs a floor, not just water | ESP32-C6 board, leak rope or pad, cells | HW-020…024 |
| **Stem** | Drives valves and pump; closes them itself if the lease is not renewed | **Yes** | ESP32-C6 board, MOSFET drivers, current sense, external watchdog, 12 V adapter | HW-030…038 |
| **Leaf** | Air temperature, humidity, light | Optional indoors (weather features are off indoors) | ESP32-C6 board, SHT45, VEML7700 | HW-010…012 |
| **Grove Hub** | Runs everything locally, keeps history, local API, Home Assistant | **Garden tier only** | Raspberry Pi 5 + storage + PSU + case + RTC | HW-040…045 |
| **Grove radio** | Hub's link to the battery nodes | With the hub only | ESP32-C6 on USB | HW-041 |
| **Water hardware** | Indoors: 12 V diaphragm pump, 10 L tank, level sensor, NC valve | **Yes** | Bought, not built | HW-054…056 |
| **Plumbing** | 4 mm microtube, pressure-compensating emitters, stakes, inline filter | **Yes** | Bought | HW-056 |

What an **indoor** site can leave out, and the case study confirms it:

* **Pressure regulator, backflow preventer, master valve:** only for mains
  water. A 12 V pump from a tank needs an inline filter and nothing else.
* **Flow meter:** indoor drip flows (~0.2–0.4 L/min) are below what any
  cheap meter can measure. The **tank level sensor stands in for it**: the
  pump runs, the level should drop. Buy the level sensor, not just a float
  switch (CASE_STUDY_INDOOR §3).
* **Leaf:** rain-skip and heat-boost are off for indoor zones.

---

## 2. Two ways to build it

```mermaid
flowchart TD
    q1{"How many rooms<br/>with plants?"}
    q1 -- "one" --> q2{"Need one view of the<br/>whole home, history,<br/>Home Assistant?"}
    q1 -- "two or more" --> q3{"Willing to have one<br/>app 'site' per room?"}
    q2 -- "no" --> solo["Sprout Solo:<br/>Stem runs the logic,<br/>no hub"]
    q2 -- "yes" --> garden["Garden:<br/>Grove Hub + Stem per room"]
    q3 -- "yes" --> solos["One Sprout Solo per room"]
    q3 -- "no" --> garden
```

| | **Sprout Solo** | **Garden** |
|---|---|---|
| Brain | The Stem itself | Grove Hub (Raspberry Pi) |
| Works with no internet | Yes | Yes |
| History, local REST API, Home Assistant | No | Yes |
| Several rooms in one site | No (one site per Stem) | Yes |
| Software status | **Not built yet** (P2-T11 ⬜, needs boards) | **Built**, runs today against simulated devices |

---

## 3. What a small indoor garden costs

### One room, about 10 pots, two zones

Built from the per-item prices in CASE_STUDY_INDOOR §3, halved where that
case study buys for two rooms:

| Item | Comfortable | Lean |
|---|---|---|
| Stem (ESP32-C6, drivers, current sense, watchdog, 12 V PSU, case) | ₩61,300 | ₩53,500 |
| 2 × Root | ₩86,700 | ₩86,700 |
| 1 × Guard | ₩37,000 | ₩37,000 |
| Water: pump, 10 L tank, level sensor, NC valve | ₩76,000 | ₩56,000 |
| Plumbing: microtube, emitters, stakes, filter | ₩55,000 | ₩55,000 |
| Consumables: epoxy, coating, wire | ₩35,000 | ₩25,000 |
| **Sprout Solo total** | **₩351,000 (~$258)** | **₩313,200 (~$230)** |
| + Grove Hub (Pi 5, storage, PSU, cooler, case, RTC) | ₩384,000 | ₩262,000 |
| + Grove radio | ₩18,500 | ₩18,500 |
| **Garden total** | **₩753,500 (~$554)** | **₩593,700 (~$437)** |

**The hub is half the cost of a one-room Garden install.** For a single
room it buys history, the local API and Home Assistant, and nothing that
waters the plants better.

The two-room case study (11 pots, Garden tier) comes to ₩799,000–1,001,000
(~$588–736) in prototype parts.

### What it would cost as a product

From [`MARKET_AND_COST.md`](MARKET_AND_COST.md) §2 and spec 03 §3.8:

| | Hardware cost at ~1,000 units | Likely retail |
|---|---|---|
| Sprout Tank kit (Stem-2, 2 Root, Guard, pump, 10 L tank, drip kit) | ≤ $65 (target) | ~$139 |
| Two-room Sprout (two Solo Stems) | — | $260–320 |
| Two-room Garden (the case study) | ~$333 | $730–830 |
| Garden, 5 zones / 20 pots | ≤ $330 (target) | ~$690 |

Running cost: hub ~5 W (≈ ₩430/month), lithium cells about once a year
(≈ ₩27,000 for the case study's nodes), and Canopy on a VPS ≈ ₩10,000/month
**or nothing** if you use the hub without the cloud.

### What else is on the market

| Option | Price | What you get |
|---|---|---|
| Timer drip kit | $13–35 | Waters on a schedule, blind to the soil; no leak protection |
| Passive capillary spikes (e.g. Blumat) | ~$93 for 12 pots | Soil-driven by physics, no power, no electronics, no data |
| Consumer smart irrigation | $92–270 | App, weather; mostly outdoor, cloud-dependent |
| Grow-room controllers | $300–4,600 | Multi-zone, sensors; cloud-dependent |
| **Tendrix Sprout** | ~$139 retail (target) | Soil-driven, leak shutoff, safety supervisor, works offline |
| **Tendrix Garden** | ~$690 retail (target) | All of that, plus multiple rooms, history, local API, Home Assistant |

---

## 4. Is it feasible for a small indoor garden?

**Short answer: the Garden tier is not, and the Sprout tier can be.**

* **Garden tier for one room: not worth it.** ₩590,000–750,000 in
  prototype parts (~$440–550) to water ten pots, when half of that is a
  general-purpose computer. A ~$93 set of capillary spikes does the core
  job. MARKET_AND_COST §4 says the same: "for somebody who genuinely just
  wants eleven pots watered and no data, the right recommendation is
  Blumat".
* **Sprout Solo for one room: reasonable as a product, pricey as a
  prototype.** ₩313,000–351,000 (~$230–260) in one-off parts, falling to
  a ~$139 retail target at volume. That is consumer smart-irrigation
  money for features none of them has indoors: leak shutoff and a design
  that fails "water off". **But Solo is not built yet** (P2-T11).
* **Garden is for** several rooms that should be one site, 20+ pots,
  balconies and terraces with mains water, or anyone who wants history and
  Home Assistant.
* **Drought-tolerant plants change the answer.** ZZ, snake plant, aloe
  and ponytail palm need water every 2–4 weeks. Here the value of Tendrix
  is less "it waters" than "it tells you, and stops a leak". The water
  saving is real (Terrarium indoor scenario: 18 L against a timer's 34 L)
  but small money.
* **The prototype is not the product.** Prototype prices are 2–3 times
  the volume BOM for the sensor nodes (Root ~$32 → ~$13). A one-off
  build always costs more than the product would.

### Ways to bring the cost down

| Lever | Saving | Catch |
|---|---|---|
| **Sprout Solo instead of a hub** | The whole hub line (₩262,000–384,000) | Needs P2-T11 built; no history, API or Home Assistant |
| **Run the hub software on a machine you already own** | The hub line | The `.deb` installs and passes the smoke test on amd64 (P1-T16a) and builds for arm64. An old laptop or a Pi 4 works, but the NFRs are only specified for the Pi 5 / CM5, and the Pi hardware watchdog (HW-045) would be missing |
| **Lean hub** (case study lean column: microSD, no NVMe) | ~₩122,000 | microSD wears out under a database; plan a backup |
| **Group pots by need, one Root per zone** | ₩43,350 per Root saved | One probe speaks for every pot in its zone; mix only plants with the same needs |
| **Skip the Leaf indoors** | ₩59,000–73,500 | No light or humidity history |
| **Do not skip the Guard or the level sensor** | — | These are what make it safe to leave alone: leak shutoff, and the only check that water is actually flowing |
| **Custom PCB instead of dev boards** | Roughly halves each node | Needs P2-T13 (a PCB design) and a minimum order; pays off only beyond a handful of units |
| **CM5 on a custom carrier** (HW-040) | Hub BOM toward $70–80 at volume | A carrier board to design; only for production |

### Suggested path for one small indoor room

1. **Now:** build one Stem, one or two Roots and one Guard on dev boards
   (Stage A and B of PROTOTYPE_HARDWARE.md); develop and test with the hub
   software on a computer you already have.
2. **When P2-T11 lands:** move the logic onto the Stem (Solo) and retire
   the computer. Final hardware ≈ the Sprout Solo column above.
3. **Buy a Pi** only if you want more rooms in one site, history, or Home
   Assistant.

---

## 5. Open questions

* **Sprout vs Garden for two-room homes** is an open product decision
  (MARKET_AND_COST §2, CASE_STUDY_INDOOR §3): two Solos halve the price but
  show the home as two sites.
* **Prices for India** have never been quoted. Every figure here is from
  Seoul; ESP32 boards and drip parts are often cheaper in India, Raspberry
  Pi boards often not.
* **The flow-meter problem** (P2-T12): nothing cheap measures indoor drip
  flows, so indoor zones rely on the tank level instead.
