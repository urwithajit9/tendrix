# Tendrix Technical Specification — v1.0 (draft)

This specification defines **Tendrix v1**: what it must do, how it is built, and
how each part is verified. It is written to be built from directly by engineers
and by Claude in follow-up development sessions.

| | |
|---|---|
| Status | Draft for review |
| Scope | Tendrix **Sprout** and **Garden** tiers (v1 launch); **Terrace** as pilot only |
| Market | Region-neutral; no certification or region-specific work in this phase (DEC-014) |
| Owner | urwithajit9 |
| Last updated | 2026-09-26 |

## Documents

| # | Document | Contents |
|---|---|---|
| 01 | [Product](01-product.md) | Tiers, users, features, user flows, out of scope |
| 02 | [Architecture](02-architecture.md) | Components, deployment topologies, data flow, repository map |
| 03 | [Hardware](03-hardware.md) | Device specs: Root, Leaf, Stem, Guard, Grove Hub; BOM targets |
| 04 | [Firmware](04-firmware.md) | Node firmware behaviour, power, provisioning, OTA, Sprout Solo mode |
| 05 | [Hub services](05-hub.md) | Heartwood, Cambium, Vein, Rings, Pollen, Graft, local API |
| 06 | [Protocols](06-protocols.md) | Genome messages, MQTT topics, ACLs, valve leases, provisioning |
| 07 | [Cloud (Canopy)](07-cloud.md) | Services, data model, REST API, notifications |
| 08 | [Apps](08-apps.md) | Tendrix app (mobile) and Tendrix Console (web): screens and flows |
| 09 | [Safety, security & privacy](09-safety-security.md) | Safety requirements, threat model, privacy |
| 10 | [Testing & acceptance](10-testing.md) | Test levels, Terrarium, Nursery, pilots, release criteria |

Background documents (proposal, feasibility, stack decision, naming) are in
[`docs/background/`](../background/). Decisions are logged in
[`docs/DECISIONS.md`](../DECISIONS.md). The development plan is in
[`docs/plan/`](../plan/).

## Requirement conventions

Every requirement has a stable ID. Code, tests and plan tasks reference these IDs.

| Prefix | Area |
|---|---|
| `PRD-` | Product features (01) |
| `HW-` | Hardware (03) |
| `FW-` | Firmware (04) |
| `HUB-` | Hub services (05) |
| `PRO-` | Protocols (06) |
| `CLD-` | Cloud (07) |
| `APP-` | Apps (08) |
| `SAF-` | Safety (09) — highest priority; never traded off |
| `SEC-` | Security & privacy (09) |
| `NFR-` | Performance, reliability, resource limits (in each document) |

Priority: **M** = must (v1 launch), **S** = should (v1 if time allows), **L** = later.

Status markers used in requirement tables: ✅ implemented and tested, 🟡 partly
implemented, ⬜ not started.

## Key decisions reflected here

See [`DECISIONS.md`](../DECISIONS.md) for full reasoning.

* Rust for everything long-running or safety-related; Python for ML and test
  orchestration; Flutter (mobile) and React/TypeScript (web) for UIs.
* A pure core (Seed, Heartwood, Cambium) that never reads clocks or touches
  hardware, shared by the hub, the Sprout Solo firmware, the simulator, and the apps.
* **Heartwood has the last word** over water. Every actuator command passes
  through it; devices also enforce their own lease timeouts.
* v1 = Sprout + Garden; Terrace as a pilot only (DEC-010).
* Development focus: no certification or region-specific work yet (DEC-014).
* Canopy is **self-hosted**: EMQX + Rust services + PostgreSQL/TimescaleDB on
  a VPS, deployed with Docker Compose (DEC-015).
* A zone whose sensor goes stale in Auto mode falls back to a conservative
  schedule capped at 50 % of its daily budget (DEC-011).
