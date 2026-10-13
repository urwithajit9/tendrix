# 02 — Architecture

## 2.1 Component map

```
        Tendrix Root   Tendrix Leaf   Tendrix Guard      (sensor nodes, ESP32-C6)
              │              │              │
              └──────── Wi-Fi / ESP-NOW ────┘
                             │
   Tendrix Stem ◄────────────┤  (valve/pump controller, ESP32-C6; enforces valve leases)
                             ▼
 ┌──────────────────── Tendrix Grove Hub (Raspberry Pi CM5, Linux) ───────────────────┐
 │  Vein (MQTT broker) ── Cambium (rules) ──cmd──► Heartwood (safety) ──► Stem cmds   │
 │        │                  ▲                         │                             │
 │        ├── Rings (history, SQLite)                  └──action──► Cambium, Pollen   │
 │        ├── Graft (Home Assistant, Matter*)                                         │
 │        └── Pollen (cloud sync, MQTT/TLS) ──────────────────────────────┐           │
 └───────────────────────────────────────────────────────────────────────┼───────────┘
                                                                         ▼
           Canopy (self-hosted VPS): EMQX · api · ingest · workers · PostgreSQL
                                                                         │
                                  Tendrix app (Flutter) · Tendrix Console (React)
```
\* Matter is L priority.

## 2.2 Deployment topologies

| Topology | Tier | Where the core runs | Cloud needed for watering? |
|---|---|---|---|
| **Hub** | Garden, Terrace | Heartwood + Cambium as separate processes on the Grove Hub | No |
| **Solo** | Sprout | Heartwood + Cambium compiled `no_std + alloc` into the Stem firmware | No (weather forecast and app need cloud) |

The same `tendrix-seed`, `tendrix-heartwood` and `tendrix-cambium` crates are used
in both topologies (DEC-012). They must stay free of I/O, clocks and `std`-only APIs.

## 2.3 Responsibilities

| Component | Owns | Never does |
|---|---|---|
| **Seed** | Domain types, Almanac, watering decision | I/O, time, randomness |
| **Cambium** | What *should* happen: per-zone decisions, notifications | Actuate hardware; bypass Heartwood |
| **Heartwood** | Whether it is *safe*: limits, lockouts, supply ordering | Plant logic; network I/O (its wrapper does) |
| **Stem firmware** | Drives valves/pump; enforces **leases** (valve closes if not renewed) | Opens a valve without a valid command |
| **Vein** | Local MQTT broker with ACLs | Business logic |
| **Rings** | Local time-series history | Decisions |
| **Pollen** | Hub ↔ cloud sync, offline buffer | Anything safety-related |
| **Graft** | Home Assistant / Matter bridges | Direct valve control (goes via Cambium → Heartwood) |
| **Canopy** | Accounts, remote access, weather, notifications, long-term data | Real-time safety (always local) |

## 2.4 Data flows

1. **Telemetry:** node → Vein (`dev/<id>/telemetry`) → Cambium (moisture),
   Heartwood (leak, flow, tank, air temp), Rings (store), Pollen (upload, batched).
2. **Watering:** Cambium tick (every 60 s, and on new readings) → `Command` on
   `hub/cmd` → Heartwood → `Action`s on `hub/action` → Heartwood's driver
   publishes lease-based valve commands to the Stem (`dev/<stem>/cmd`).
3. **User command** (app → Canopy → Pollen → `hub/cmd`, or local API → `hub/cmd`):
   same path; Heartwood applies the same limits to people as to automation.
4. **Alarms:** Heartwood `Action::Alarm` → Cambium → notification → Pollen →
   Canopy → push. Also local: hub LED + buzzer (Garden).

## 2.5 Process model on the Grove Hub

| Unit (systemd) | Binary | Restart | Watchdog |
|---|---|---|---|
| `tendrix-vein.service` | `tendrix-vein` | always | sd_notify 10 s |
| `tendrix-heartwood.service` | `tendrix-heartwood` | always, 1 s | sd_notify 5 s + hardware watchdog |
| `tendrix-cambium.service` | `tendrix-cambium` | always | sd_notify 10 s |
| `tendrix-rings.service` | `tendrix-rings` | always | sd_notify 30 s |
| `tendrix-pollen.service` | `tendrix-pollen` | always | sd_notify 30 s |
| `tendrix-graft.service` | `tendrix-graft` | always | — (optional) |
| `tendrix-api.service` | `tendrix-api` (local REST) | always | sd_notify 30 s |

Heartwood persists its safety state (lockout, faults, daily usage) to disk
atomically on every change and restores it on start (HUB-012).

## 2.6 Repositories (DEC-021)

Code is split **by language and toolchain**: each repository has one build
system, one CI and one release cycle. All are private under `urwithajit9`.

| Repository | Language / toolchain | Contents |
|---|---|---|
| **`tendrix`** (this one) | Rust (host, `std`) | Core crates, hub services, cloud services, simulator, Genome `.proto` contracts, infra, **all docs** (spec, plan, decisions) |
| **`tendrix-firmware`** | Rust embedded (`no_std`, `riscv32imac-unknown-none-elf`, `esp-hal`) | fw-common, fw-root, fw-leaf, fw-guard, fw-stem (incl. Solo), fw-radio |
| **`tendrix-app`** | Flutter / Dart (+ a thin Rust bridge crate) | Tendrix mobile app |
| **`tendrix-console`** | TypeScript / React (+ a thin Rust → WASM crate) | Tendrix Console web app |
| **`tendrix-ha`** | Python | Home Assistant custom integration (HACS requires its own repository) |

Python tools for the lab (Nursery HIL tests, Herbarium ML) go into a
`tendrix-lab` repository when that work starts (Phase 5 / Phase 7).

### `tendrix` layout

```
tendrix/
├── crates/
│   ├── seed/          ✅  domain logic (std + no_std)
│   ├── heartwood/     ✅  safety state machine (library, std + no_std)
│   ├── cambium/       ✅  rules engine (library, std + no_std)
│   ├── terrarium/     ✅  simulator + regression tests
│   ├── genome/        ✅  generated protobuf types (prost) + domain conversions
│   ├── hub-common/    ✅  config loading, MQTT client, logging, sd_notify
│   ├── vein/          ⬜  broker binary
│   ├── heartwood-svc/ ✅  Heartwood process (wraps the library)
│   ├── cambium-svc/   ✅  Cambium process
│   ├── rings/         ⬜  storage service
│   ├── pollen/        ⬜  cloud sync
│   ├── graft/         ⬜  bridges
│   ├── hub-api/       ⬜  local REST API
│   ├── trowel/        ⬜  installer/diagnostics CLI
│   ├── devsim/        ⬜  simulated devices for the real hub
│   ├── canopy-api/    ⬜  cloud REST API
│   ├── canopy-ingest/ ⬜
│   └── canopy-workers/⬜
├── genome/            ✅  .proto contracts (v1) + buf.yaml — source of truth for every repo
├── infra/             ⬜  Docker Compose (Canopy), systemd units, image build
└── docs/              ✅  spec, plan, decisions, background
```

### How the repositories share code

| What | Produced in | Consumed by | How |
|---|---|---|---|
| `tendrix-seed`, `tendrix-heartwood`, `tendrix-cambium` | `tendrix` | firmware, app bridge, console WASM | Cargo git dependency pinned to a tag: `tendrix-seed = { git = "https://github.com/urwithajit9/tendrix", tag = "core-v0.1.0", default-features = false }` |
| Genome `.proto` files | `tendrix/genome/` | firmware (`micropb`), app (Dart), console (TS) | Code generated at build time from the same tag (`buf generate` with a git input, or a pinned copy updated by a script) |
| REST API (OpenAPI) | `canopy-api`, `hub-api` | app, console, HA | Clients generated from the published `openapi.json` of a release |

Rules:
* Shared crates and `.proto` files change **only in `tendrix`**; other
  repositories never copy and edit them.
* Tags: `core-vX.Y.Z` marks a release of the shared crates and Genome.
  Breaking changes bump the minor version while < 1.0.
* Private git dependencies need git credentials for Cargo:
  `CARGO_NET_GIT_FETCH_WITH_CLI=true` locally, and a read-only deploy key or
  token in each repository's CI.

Library crates stay separate from their service binaries (`heartwood` vs
`heartwood-svc`) so the pure logic can be reused in firmware and simulations.

## 2.7 Non-functional requirements

| ID | Requirement | Pri |
|---|---|---|
| NFR-001 | All hub core services combined use < 150 MB RAM and < 10 % average CPU on a CM5 (4 GB) | M |
| NFR-002 | Hub cold boot to "irrigation safe" (Heartwood running, state restored) < 30 s | M |
| NFR-003 | Leak sensor wet → valve close command sent < 2 s (hub), < 1 s (Solo) | M |
| NFR-004 | Watering and safety continue with no internet indefinitely (Garden) | M |
| NFR-005 | Hub buffers ≥ 7 days of telemetry while offline and uploads on reconnect | M |
| NFR-006 | App shows a remote command's result within 5 s (p95) when online | S |
| NFR-007 | Sensor node battery life ≥ 12 months at 10-minute reporting (2×AA lithium) | M |
