# Tendrix — overview for newcomers

Start here if you have never seen Tendrix before. This page explains what
the project is, how its five repositories fit together and where to read
next. It summarises; the [specification](spec/README.md) is the authority.

## 1. What Tendrix is

Tendrix waters plants automatically and safely: from a few pots on a
windowsill to a whole-home garden. Soil sensors say how wet each pot is, a
small controller opens valves or runs a pump, and software decides **when**
and **how much** to water.

Three ideas make it different from a timer or a typical "smart" sprinkler:

| Idea | What it means |
|---|---|
| **Local first** | Every decision is made at home, on the hub (or on the valve controller itself in the smallest kit). The internet and the cloud are optional; watering and leak protection keep working without them (NFR-004). |
| **A safety supervisor with the last word** | Nothing opens a valve or starts a pump except through **Heartwood**, which enforces run-time and daily limits, leak lockout, stuck-valve and dry-pump detection. People are held to the same limits as automation. |
| **Leases, not "on" commands** | A valve is opened for a short lease (90 s, renewed every 30 s; never over 120 s) that must be renewed. If the hub crashes or the radio drops, the lease runs out and the valve closes by itself. Failure means "water off". |

### Product tiers

| Tier | Size | Brain | Hardware |
|---|---|---|---|
| **Sprout (Solo)** | 1–8 pots, 1–2 zones | The valve controller (Stem) runs the logic itself | Stem-2, soil sensors, leak sensor, tap kit or pump + tank |
| **Garden** | 8–60 pots, 2–8 zones | **Grove Hub** (Raspberry Pi) | Hub + Stem-6 + sensors |
| **Terrace** | Larger outdoor | Same as Garden | Later (Phase 7) |

Hardware details and what it costs: [HARDWARE_REQUIREMENTS.md](HARDWARE_REQUIREMENTS.md).

### The names

Tendrix components are named after plant parts
([naming guide](background/Tendrix_Naming_Guide.md)):

| Name | What it is |
|---|---|
| **Root** | Battery soil-moisture sensor node |
| **Leaf** | Battery climate node (air temperature, humidity, light) |
| **Guard** | Battery leak sensor with its own beeper |
| **Stem** | Mains-powered valve and pump controller |
| **Grove Hub** | The home computer (Raspberry Pi) that runs everything locally |
| **Seed** | Shared domain logic: plant profiles, zones, the watering decision |
| **Cambium** | Rules engine: decides what *should* happen |
| **Heartwood** | Safety supervisor: decides whether it is *safe* |
| **Vein** | Local MQTT message broker on the hub |
| **Rings** | Local history database (SQLite) |
| **Pollen** | Hub ↔ cloud sync |
| **Graft** | Bridges (Home Assistant, Matter) |
| **Trowel** | Installer and diagnostics CLI |
| **Canopy** | The self-hosted cloud: accounts, remote control, weather, notifications |
| **Genome** | The protobuf message contracts every repository shares |
| **Terrarium** | Garden simulator used to test the logic |
| **Nursery** | The hardware-in-the-loop test rig (later) |

## 2. The system at a glance

```mermaid
flowchart TB
    subgraph home["At home (works with no internet)"]
        direction TB
        root["Root<br/>soil sensor"]
        leaf["Leaf<br/>climate sensor"]
        guard["Guard<br/>leak sensor"]
        radio["Grove radio<br/>(ESP32-C6 on USB)"]
        stem["Stem<br/>valve / pump controller"]
        valves[("Valves, pump,<br/>tank, drip lines")]

        subgraph hub["Grove Hub (Raspberry Pi)"]
            vein["Vein<br/>MQTT broker"]
            cambium["Cambium<br/>rules"]
            heartwood["Heartwood<br/>safety"]
            rings["Rings<br/>history"]
            api["hub-api<br/>local REST"]
            pollen["Pollen<br/>cloud sync"]
        end

        root -- ESP-NOW --> radio
        leaf -- ESP-NOW --> radio
        guard -- ESP-NOW --> radio
        radio --> vein
        stem <-- Wi-Fi / MQTT --> vein
        stem --> valves
        vein --> cambium
        cambium -- command --> heartwood
        heartwood -- "leased valve commands" --> vein
        vein --> rings
        rings --> pollen
        api --> vein
    end

    subgraph cloud["Canopy (self-hosted VPS, optional)"]
        emqx["EMQX broker"]
        capi["canopy-api"]
        ingest["canopy-ingest"]
        workers["canopy-workers<br/>weather, commands"]
        db[("PostgreSQL +<br/>TimescaleDB")]
        emqx --> ingest --> db
        capi --> db
        workers --> emqx
    end

    pollen <-- "MQTT over mTLS" --> emqx
    app["Tendrix app<br/>(Flutter)"] --> capi
    console["Tendrix Console<br/>(React)"] --> capi
    ha["Home Assistant<br/>(tendrix-ha)"] --> api
```

In the **Sprout (Solo)** tier there is no hub: the Stem receives ESP-NOW
from the battery nodes and runs Seed, Cambium and Heartwood itself,
compiled for the microcontroller. The same Rust crates serve both
topologies (DEC-012).

### How one watering happens

```mermaid
sequenceDiagram
    participant R as Root (soil)
    participant V as Vein (broker)
    participant C as Cambium (rules)
    participant H as Heartwood (safety)
    participant S as Stem (valves)

    R->>V: telemetry: moisture 18 %
    V->>C: reading
    Note over C: Seed decides: zone is dry,<br/>water in cycle-and-soak pulses
    C->>H: Command: water zone 2, 40 s
    Note over H: Checks limits, leak lockout,<br/>daily budget, supply order
    H->>V: open valve 2, lease 90 s
    V->>S: open valve 2, lease 90 s
    loop every 30 s while open
        H->>S: renew lease
    end
    H->>S: close valve 2
    Note over S: If renewals stop (hub crash,<br/>radio loss) the lease expires<br/>and the Stem closes the valve itself
    S-->>H: ACK and flow
    H-->>C: Action: zone 2 watered
```

A leak works the other way round: Guard reports wet → Heartwood locks out
every valve within 2 s (NFR-003), sounds the hub buzzer, and Cambium sends
a notification through Pollen and Canopy.

## 3. The five repositories

Code is split **by toolchain**, one build system and one CI per
repository (DEC-021). All are private under `urwithajit9`, and all are
expected side by side in one folder.

```mermaid
flowchart LR
    subgraph main["tendrix (Rust) — the main repository"]
        core["Shared core:<br/>seed · heartwood · cambium"]
        genome[".proto contracts<br/>(Genome)"]
        hubsvc["Hub services:<br/>vein · rings · pollen · hub-api · trowel"]
        canopy["Cloud: canopy-*"]
        docs["ALL docs:<br/>spec · plan · decisions"]
        tag{{"git tag core-vX.Y.Z"}}
        core --> tag
        genome --> tag
    end

    fw["tendrix-firmware<br/>(embedded Rust, ESP32-C6)"]
    app["tendrix-app<br/>(Flutter + Rust bridge)"]
    con["tendrix-console<br/>(React + Rust WASM)"]
    ha["tendrix-ha<br/>(Python, HACS)"]

    tag -- "Cargo git dep" --> fw
    tag -- "Cargo git dep" --> app
    tag -- "Cargo git dep" --> con
    canopy -- "openapi.json" --> app
    canopy -- "openapi.json" --> con
    hubsvc -- "local REST API" --> ha
```

| Repository | Language | What lives there | Depends on `tendrix` through |
|---|---|---|---|
| **[`tendrix`](../README.md)** | Rust | Shared core crates, hub services, cloud (Canopy), simulator, `.proto` contracts, infra, **every document** | — |
| **`tendrix-firmware`** | Embedded Rust (`esp-hal`, ESP-IDF) | Firmware for Root, Leaf, Guard, Stem (incl. Solo) and the Grove radio | `core-v*` tag (Seed, Cambium, Heartwood, Genome) |
| **`tendrix-app`** | Flutter / Dart + small Rust crate | The phone app; the Rust crate exposes zone validation, rule preview and Genome decoding to Dart | `core-v*` tag; Canopy's OpenAPI |
| **`tendrix-console`** | TypeScript / React + small Rust → WASM crate | Web console: overview, history and CSV export, members, zones | `core-v*` tag (same three calls as the app); Canopy's OpenAPI |
| **`tendrix-ha`** | Python | Home Assistant custom integration (HACS needs its own repository) | The hub's local REST API only |

**Rules that keep them consistent:**

* The spec, plan and decisions live **only** in `tendrix`; the other
  repositories link to them.
* Shared crates and `.proto` files change **only** in `tendrix`, are released
  with a `core-vX.Y.Z` tag, and are consumed by tag. Nobody copies and
  edits shared code.
* The app and console call the same Rust functions (`validate_zones`,
  `preview_rules`, `decode_genome`) that the hub runs, so a zone the app
  accepts is a zone the hub accepts.
* Home Assistant never touches a valve directly; its "water now" goes
  through Cambium and Heartwood like everything else.

### Inside `tendrix`

| Folder | What |
|---|---|
| `crates/seed`, `heartwood`, `cambium` | The pure core: no I/O, no clocks, `no_std` capable |
| `crates/terrarium` | Garden simulator; compares Tendrix with a fixed timer |
| `crates/genome`, `wire`, `command` | Generated wire types, shared JSON shapes, signed commands |
| `crates/hub-common`, `vein`, `rings`, `heartwood-svc`, `cambium-svc`, `pollen`, `pollen-svc`, `hub-api`, `trowel`, `hub-package`, `devsim` | The hub: services, packaging (`.deb`) and simulated devices |
| `crates/canopy-*` | The cloud services |
| `genome/` | `.proto` contracts, the source of truth for every repository |
| `infra/canopy/` | Docker Compose for Canopy (plus backup and monitoring) |
| `packaging/`, `scripts/` | systemd units, config, smoke tests |
| `docs/` | Everything written down (see §5) |

## 4. Where the project stands (Dec 2026)

```mermaid
flowchart LR
    P0["P0 Core<br/>✅ done"] --> P1["P1 Hub<br/>✅ except Pi tests"]
    P1 --> P2["P2 Firmware<br/>🔄 needs boards"]
    P1 --> P3["P3 Cloud<br/>✅ mostly; VPS + push open"]
    P3 --> P4["P4 Apps<br/>🔄 console, HA, bindings"]
    P2 --> P5["P5 Pilot<br/>⬜ needs hardware"]
    P4 --> P5
    P5 --> P6["P6 Hardening<br/>🔄 started"]
```

* **Done without hardware:** the core logic (tested by randomized
  safety invariants), the whole hub stack running against simulated
  devices (`make dev`), and Canopy (`make canopy-check`).
* **Blocked on hardware:** firmware on real boards, the Sprout Solo mode,
  measurements on a Pi, and the pilot. Most remaining 🤖 work is in
  Phase 4 (apps) and Phase 6 (hardening).
* The live status of every task is in [`plan/`](plan/README.md); the
  phase files are the source of truth, this section is only a snapshot.

## 5. What to read next

| If you want to… | Read |
|---|---|
| Understand the requirements | [`spec/`](spec/README.md), starting with 01 (product) and 02 (architecture) |
| See what is being built, and in what order | [`plan/`](plan/README.md) |
| Know why something is the way it is | [`DECISIONS.md`](DECISIONS.md), [`DEVELOPMENT.md`](DEVELOPMENT.md) |
| Know what hardware is needed and what it costs | [`HARDWARE_REQUIREMENTS.md`](HARDWARE_REQUIREMENTS.md) |
| Follow a real install from start to finish | [`CASE_STUDY_INDOOR.md`](CASE_STUDY_INDOOR.md) |
| See the market and the business case | [`MARKET_AND_COST.md`](MARKET_AND_COST.md), [`background/`](background/README.md) |
| Contribute code | [`../CLAUDE.md`](../CLAUDE.md) (rules for people and Claude), then [`notes/`](notes/README.md) |
| Run it | `make dev` (a whole hub on your machine), `make canopy-dev` (the cloud), `cargo run -p tendrix-terrarium` (the simulator) |
