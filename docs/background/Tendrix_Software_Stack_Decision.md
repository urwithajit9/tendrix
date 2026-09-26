# Tendrix — Software Stack & Language Decision

*(Formerly SBMS.)*

*Input to the Tendrix Technical Specification. Companion to the Proposal, Feasibility Analysis, and Naming Guide. Component names follow the Naming Guide.*

---

## 1. Decision Summary

**Primary language: Rust.** It is used for everything that runs continuously, touches hardware, controls water, or handles high-volume data: sensor firmware, the hub, the safety system, the rules engine, and the cloud backend.

**Secondary language: Python.** It is used where its ecosystem is clearly stronger: AI model training, data science, hardware-in-the-loop test orchestration, and the Home Assistant integration (which must be Python).

**Two narrow exceptions for user interfaces:** Dart (Flutter) for the Tendrix app and TypeScript (React) for Tendrix Console, both sharing core logic written in Rust. The Rust UI frameworks are not yet mature enough for a polished consumer app with maps, charts, and push notifications.

**Estimated code share:** roughly 70% Rust, 15% Python, 15% Dart and TypeScript.

| Layer | Language | Key Frameworks / Crates | Why |
| :--- | :--- | :--- | :--- |
| Sensor & actuator node firmware (ESP32-C6) | **Rust** (`no_std`) | `esp-hal`, `embassy` (async), `esp-wifi`/`esp-radio`, `embassy-boot` for OTA | Memory safety on devices that control water; async runtime gives low power without an RTOS; Espressif officially supports Rust |
| Grove Hub core services | **Rust** | `tokio`, `rumqttd`/`rumqttc`, `sqlx` (SQLite), `tracing` | Tiny memory footprint, no garbage collector pauses, single static binaries, safe concurrency |
| Safety supervisor (Heartwood) | **Rust** | Plain `std` + `tokio`, no plugins | Must be the most reliable code in the system; kept small and heavily tested |
| Rules & scheduling engine (Cambium) | **Rust** | Declarative rules (serde) + optional `rhai` scripting | Fast, deterministic, sandboxed user rules |
| LoRaWAN network server | **Rust** (existing) | ChirpStack v4 | ChirpStack is itself written in Rust; runs on the hub |
| Device ↔ hub ↔ cloud messages (Genome) | **Protobuf** schemas | `prost` (std), `micropb` (no_std), Python/Dart/TS protobuf | One contract shared by every language |
| Canopy cloud API & ingestion | **Rust** | `axum`, `tower`, `sqlx` (PostgreSQL), `rumqttc`, `reqwest` | High throughput per server, low hosting cost, strong typing end to end |
| Cloud data | — | PostgreSQL + TimescaleDB, S3-compatible object storage | Mature, well supported from Rust |
| AI training & data pipeline | **Python** | PyTorch, Ultralytics/timm, albumentations, Label Studio, MLflow | Python dominates ML; no realistic Rust alternative for training |
| AI inference (cloud & hub CPU) | **Rust** | `ort` (ONNX Runtime bindings) | Models trained in Python, exported to ONNX, served from Rust |
| AI inference (Hailo accelerator) | **Rust** via FFI to HailoRT C API; Python sidecar as fallback | `bindgen` | Keeps inference in the main stack if FFI proves stable |
| Tendrix app (mobile) | **Dart** (Flutter) + **Rust core (Seed)** | `flutter_rust_bridge` | Mature cross-platform UI; business logic shared from Rust |
| Tendrix Console (web) | **TypeScript** (React) + **Rust → WASM (Seed)** | `wasm-bindgen`, Vite, a charting library | Best charting/mapping ecosystem; shared validation logic from Rust |
| Home Assistant integration | **Python** | HA integration framework | Home Assistant requires Python |
| Test orchestration (Nursery), simulations (Terrarium) | **Python** calling Rust | `pytest`, `PyO3` + `maturin` | Fast scripting on top of the real Rust logic |
| Trowel (installer & diagnostics CLI) | **Rust** | `clap`, `ratatui` | Single binary, cross-platform |

---

## 2. Language Allocation Principles

1. **Rust by default** for anything long-running, safety-related, resource-constrained, or performance-sensitive.
2. **Python where its ecosystem is decisive**: ML training, data analysis, test scripting, and third-party platforms that require it.
3. **One source of truth for domain logic.** Plant profiles, threshold validation, rule evaluation, and unit conversions live in one Rust crate, **Seed** (`tendrix-seed`), compiled to native code (hub, cloud), WASM (web), a Flutter library (mobile), and a Python module (tests, notebooks). This avoids the same rule behaving differently in the app and on the hub.
4. **Contracts first.** Every message and API is defined in Protobuf or OpenAPI before code is written, so languages stay decoupled.
5. **No garbage-collected runtimes on the hub's critical path.** Python services may run on the hub only as optional, restartable sidecars, never in the safety or irrigation path.

---

## 3. Layer-by-Layer Detail

### 3.1 Node Firmware (ESP32-C6)

* **Approach:** Bare-metal Rust (`no_std`) with `esp-hal` and the `embassy` async framework.
* **Why:** Embassy lets the chip sleep between tasks automatically, which is key to 1–2 year battery life. Rust removes whole classes of memory bugs that cause field crashes.
* **Radio in v1:** Wi-Fi 6 with Target Wake Time (a Wi-Fi 6 power-saving feature) for Sprout-tier nodes connecting directly, and Wi-Fi or ESP-NOW to the Grove Hub for Garden-tier nodes. BLE is used for provisioning from the phone.
* **Thread, Zigbee, Matter on nodes:** The Rust ecosystem for these stacks is still immature. v1 exposes devices to Matter and Home Assistant **through the hub** (the hub acts as a bridge). Native node-level Thread/Matter is a v2 item, using either maturing Rust stacks or Espressif's C SDKs through FFI.
* **Drivers:** `embedded-hal` 1.0 traits; existing crates for SHT4x and SCD4x; small custom drivers for capacitive probes and valves.
* **OTA:** Signed A/B firmware images with `embassy-boot`; rollback if the new image fails a health check.
* **Serialization:** Protobuf via `micropb` (no heap allocation).

**Performance targets:** under 20 µA average sleep current on battery nodes; wake, read, transmit, and sleep in under 1.5 s on Wi-Fi.

### 3.2 Tendrix Grove Hub (Raspberry Pi CM5)

* **OS:** Raspberry Pi OS Lite for pilots; Yocto (`meta-raspberrypi`, `meta-rust`) for production, with a read-only root filesystem.
* **Update system:** RAUC for A/B OS updates with automatic rollback.
* **Process layout:** Native Rust binaries under `systemd`. No Docker on the hub, which saves memory and boot time.

| Service | Role |
| :--- | :--- |
| **Vein** (`tendrix-vein`) | Embedded MQTT broker (`rumqttd`) for local devices |
| **Heartwood** (`tendrix-heartwood`) | Independent safety supervisor: leak shut-off, maximum valve run time, dry-run pump protection, frost/heat protection. Has the final say over all actuators |
| **Cambium** (`tendrix-cambium`) | Rules, schedules, plant profiles, weather adjustments; sends commands through Heartwood |
| **Rings** (`tendrix-rings`) | Local time-series storage in SQLite with automatic downsampling (raw 7 days, hourly 1 year) |
| **Pollen** (`tendrix-pollen`) | Encrypted cloud sync, offline buffering, and remote command handling |
| **Graft** (`tendrix-graft`) | Matter and Home Assistant bridge; LoRaWAN integration via ChirpStack |
| **Iris** (`tendrix-iris`, optional) | Camera capture and inference via ONNX Runtime or Hailo |

* **Safety design:** Heartwood is a separate process with a hardware watchdog. If Cambium crashes or misbehaves, the safety process still closes valves and enforces limits. This separation is one of the strongest reasons for choosing Rust here.
* **Storage:** SQLite rather than InfluxDB, because it uses far less memory and needs no separate server.

**Performance targets:** all core hub services under 150 MB RAM combined; under 10% average CPU on a CM5; cold boot to "irrigation safe" state in under 30 s; leak detection to valve close in under 2 s.

### 3.3 Rules Engine (Cambium)

* **Standard rules** are declarative (thresholds, schedules, conditions), defined in the app and stored as structured data. They cover over 95% of users.
* **Advanced rules** (power users, commercial sites) use `rhai`, a sandboxed scripting language embedded in Rust, with limits on execution time and memory.
* **All rules are evaluated by Seed**, so the app can preview exactly what a rule will do ("this would have watered Zone 2 three times last week").

### 3.4 Canopy (Cloud Backend)

* **API:** Rust with `axum`; REST (OpenAPI-documented) for apps, gRPC (`tonic`) between internal services where useful.
* **Device connectivity:** Managed MQTT broker (AWS IoT Core or EMQX Cloud) during early stages; self-hosted EMQX when scale justifies it. Rust ingestion workers consume from the broker.
* **Data:** PostgreSQL + TimescaleDB for readings and events; S3-compatible storage for images and reports.
* **Background jobs:** Rust workers for weather updates, report generation, and alert fan-out.
* **Notifications:** Firebase Cloud Messaging and Apple Push Notification service through Rust clients.
* **Authentication:** OpenID Connect provider (managed or self-hosted, e.g., Zitadel or Keycloak) with two-factor support.
* **Deployment:** Containers on Kubernetes or a simpler managed container service; infrastructure as code with Terraform/OpenTofu.

**Why Rust over Python here:** A Rust ingestion service typically handles many times more messages per CPU core than an equivalent Python service, with lower and more predictable memory use. That directly reduces the per-site cloud cost identified in the Feasibility Analysis.

### 3.5 AI / ML

| Stage | Language | Tools |
| :--- | :--- | :--- |
| Data collection & labeling (Herbarium) | Python | Label Studio, dataset versioning (DVC) |
| Training & experiments | Python | PyTorch, Ultralytics (detection), timm (classification), MLflow |
| Export | Python | ONNX export, quantization (INT8) |
| Cloud inference (`canopy-iris`) | Rust | `ort` inside an `axum` service |
| Hub inference (Iris) | Rust | `ort` on CPU, or HailoRT via FFI on the AI HAT |
| Phone-side quick check (optional) | Dart + native | TensorFlow Lite / ONNX Runtime Mobile |

This split gives Python's research speed during development and Rust's efficiency and reliability in production. If the HailoRT FFI binding proves unstable in the Phase 0 spike, Iris falls back to a Python sidecar, which is acceptable because vision is not safety-critical.

### 3.6 Tendrix App (Mobile)

* **Framework:** Flutter (Dart), one codebase for iOS and Android.
* **Seed via `flutter_rust_bridge` (`seed-flutter`):** data models, Protobuf decoding, rule preview, plant-profile validation, offline cache logic, and the BLE provisioning protocol.
* **Why not a Rust UI framework (Dioxus, Tauri mobile):** they are promising but still behind Flutter on native polish, accessibility, maps, charts, push notifications, and app-store tooling. This can be revisited for v2.

### 3.7 Tendrix Console (Web)

* **Framework:** TypeScript + React (Vite), with a mature charting and map library.
* **Rust → WASM:** Seed (`seed-wasm`) compiled to WebAssembly for identical validation and rule previews in the browser.
* **Alternative:** Leptos (Rust) is viable if the team is strongly Rust-focused. The trade-off is fewer ready-made charting and table components and slower UI development.

### 3.8 Integrations

* **Home Assistant:** Python custom integration talking to the hub's local API. Required by the Home Assistant platform, and small in size.
* **Matter:** Hub-side bridge in Graft. Maturity of Rust Matter libraries (e.g., `rs-matter`) must be validated in Phase 0; the fallback is Espressif's or the official C++ SDK through FFI.
* **Weather:** Open-Meteo / OpenWeather clients in Rust (`reqwest`).
* **Local API:** Documented REST and MQTT API on the hub, so users keep control even if the cloud service ends.

---

## 4. Where Rust Is Not Used — and Why

| Area | Language Used | Reason |
| :--- | :--- | :--- |
| ML training | Python | PyTorch ecosystem, pretrained models, and tooling have no Rust equivalent |
| Mobile UI | Dart (Flutter) | Rust mobile UI frameworks not yet production-mature for consumer apps |
| Web UI | TypeScript | Charting, maps, and component libraries far richer |
| Home Assistant integration | Python | Platform requirement |
| Test orchestration & notebooks | Python | Faster scripting; calls real Rust logic via PyO3 |
| Node Thread/Zigbee/Matter (v2) | C via FFI (if needed) | Mature Rust stacks not yet available |

---

## 5. Repository Structure

A single monorepo with a Cargo workspace keeps shared code and contracts in one place.

```
tendrix/
├── genome/                   # Protobuf contracts (single source of truth)
├── crates/
│   ├── seed/                 # tendrix-seed: plant profiles, rules, validation, units
│   ├── genome/               # tendrix-genome: generated Rust types (std + no_std)
│   ├── heartwood/            # Safety supervisor
│   ├── cambium/              # Rules & scheduling engine
│   ├── vein/                 # Embedded MQTT broker
│   ├── rings/                # Local time-series storage
│   ├── pollen/               # Cloud sync
│   ├── graft/                # Matter / Home Assistant / LoRaWAN bridge
│   ├── iris/                 # Hub vision service
│   ├── canopy-api/
│   ├── canopy-ingest/
│   ├── canopy-workers/
│   ├── canopy-iris/          # Cloud inference (Plant Check)
│   ├── trowel/               # Installer & diagnostics CLI
│   ├── seed-wasm/            # Seed for the web console
│   ├── seed-flutter/         # Seed for the mobile app
│   └── seed-py/              # Seed for Python (PyO3)
├── firmware/                 # Separate workspace (no_std, RISC-V target)
│   ├── fw-common/
│   ├── fw-root/              # Tendrix Root (soil)
│   ├── fw-leaf/              # Tendrix Leaf (climate)
│   ├── fw-stem/              # Tendrix Stem (valve/pump)
│   └── fw-guard/             # Tendrix Guard (leak)
├── apps/
│   ├── mobile/               # Tendrix app (Flutter)
│   └── console/              # Tendrix Console (React + TypeScript)
├── herbarium/                # Python: datasets, training, export
├── integrations/
│   └── home-assistant/       # Python
├── nursery/                  # Python pytest hardware-in-the-loop rigs
├── terrarium/                # Garden/soil simulator scenarios
└── infra/                    # Terraform/OpenTofu, Kubernetes, Yocto layers
```

---

## 6. Tooling, Quality & Security

| Area | Choice |
| :--- | :--- |
| Rust quality | `clippy` (strict), `rustfmt`, `cargo-nextest`, `proptest` for property tests, `cargo-deny` and `cargo-audit` for dependency licenses and vulnerabilities |
| Safety-critical testing | Exhaustive state-machine tests for Heartwood; fuzzing of message parsers (`cargo-fuzz`); fault injection (sensor dropout, stuck valve, power loss) |
| Python quality | `uv` for environments, `ruff`, `mypy`, `pytest` |
| Hardware-in-the-loop (Nursery) | Test rig with real valves, pumps, and sensors, driven by Python tests running in CI on a lab runner |
| Simulation (Terrarium) | Rust soil-moisture and evaporation model exposed to Python for "what-if" scenario testing of rules |
| CI/CD | GitHub Actions (or GitLab CI); cross-compilation for `riscv32imac` (ESP32-C6) and `aarch64` (CM5) |
| Observability | `tracing` + OpenTelemetry → Grafana stack; hub health telemetry (with user consent) |
| Security | Signed firmware and hub images; mutual TLS for device-cloud connections (`rustls`); secure boot and flash encryption on ESP32-C6; no default passwords; SBOM generation for every release |

---

## 7. Risks & Phase 0 Technical Spikes

These should be validated during the first two months, before the specification is frozen.

| Spike | Question to Answer | Fallback if It Fails |
| :--- | :--- | :--- |
| ESP32-C6 Rust power test | Can `esp-hal` + Embassy reach target sleep current and Wi-Fi 6 TWT behavior? | ESP-IDF–based Rust (`esp-idf-svc`) or C for the radio layer |
| Rust Matter bridge | Is `rs-matter` stable enough for a hub-side bridge? | Official C++ Matter SDK via FFI |
| HailoRT from Rust | Is an FFI binding reliable and maintainable? | Python sidecar for Iris |
| `flutter_rust_bridge` | Build times, app size, iOS/Android CI stability | Duplicate a thin validation layer in Dart |
| `rumqttd` embedded broker (Vein) | Stable under hundreds of devices and reconnect storms? | Eclipse Mosquitto |
| Yocto + Rust build | Reproducible builds and update size acceptable? | Raspberry Pi OS Lite with RAUC |

**Team risk:** Rust developers, especially embedded Rust developers, are harder to hire than Python or C developers. Mitigations: hire 1–2 experienced Rust leads, keep code conventions simple (avoid advanced type-level tricks), and invest in onboarding.

---

## 8. Open Decisions for the Specification

1. Cloud provider (AWS, GCP, Azure, or a Korean provider such as Naver Cloud/NHN Cloud for data residency).
2. Managed vs. self-hosted MQTT broker at launch.
3. Launch regions (affects radio certification, privacy law, and cloud hosting location).
4. Tendrix Console framework: React (recommended) vs. Leptos.
5. Whether the v1 spec includes Tendrix Terrace (rooftop) or only Sprout and Garden.
6. Final product name after trademark search (Tendrix recommended; see Naming Guide).
