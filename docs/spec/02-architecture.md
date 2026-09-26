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

## 2.6 Repository map

```
tendrix/
├── crates/
│   ├── seed/          ✅  domain logic
│   ├── heartwood/     ✅  safety state machine (library)
│   ├── cambium/       ✅  rules engine (library)
│   ├── terrarium/     ✅  simulator + regression tests
│   ├── genome/        ⬜  generated protobuf types (prost / micropb)
│   ├── hub-common/    ⬜  config loading, MQTT client, logging, sd_notify
│   ├── vein/          ⬜  broker binary
│   ├── heartwood-svc/ ⬜  Heartwood process (wraps the library)
│   ├── cambium-svc/   ⬜  Cambium process
│   ├── rings/         ⬜  storage service
│   ├── pollen/        ⬜  cloud sync
│   ├── graft/         ⬜  bridges
│   ├── hub-api/       ⬜  local REST API
│   ├── trowel/        ⬜  installer/diagnostics CLI
│   ├── canopy-api/    ⬜  cloud REST API
│   ├── canopy-ingest/ ⬜
│   ├── canopy-workers/⬜
│   ├── seed-wasm/     ⬜
│   ├── seed-flutter/  ⬜
│   └── seed-py/       ⬜
├── firmware/          ⬜  separate workspace, target riscv32imac-unknown-none-elf
│   ├── fw-common/  fw-root/  fw-leaf/  fw-stem/  fw-guard/
├── genome/            🟡  .proto contracts (draft v1)
├── apps/mobile/       ⬜  Flutter
├── apps/console/      ⬜  React + TypeScript
├── integrations/home-assistant/ ⬜
├── nursery/           ⬜  Python HIL tests
├── herbarium/         ⬜  ML (later)
├── infra/             ⬜  Terraform, Yocto, systemd units
└── docs/
```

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
