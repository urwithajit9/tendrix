# Tendrix — Naming Guide

*Replaces "Smart Botanical Management System (SBMS)" across all project documents.*

---

## 1. Product Name

### Recommended: **Tendrix**

* **Meaning:** From *tendril* (the thin shoot a climbing plant sends out to reach, sense, and grip) and *tend* (to care for). The name suggests a system that reaches across a garden, senses it, and looks after it.
* **Why it works:**
  * Short (2 syllables), easy to say in English and Korean (텐드릭스).
  * Distinctive coined word, so it's easier to trademark and to find in app stores and web search than generic words like "Verdant" or "Canopy".
  * Sounds technical enough for commercial customers and friendly enough for home users.
  * Works as a code prefix (`tendrix-*` crates) and a CLI/domain root.
* **Tagline options:**
  * "Your garden, tended."
  * "Smart care for every garden — from windowsill to rooftop."

### Alternatives

| Name | Meaning | Feel | Notes |
| :--- | :--- | :--- | :--- |
| **Rootwise** | "Wise about roots" | Warm, trustworthy, consumer-friendly | Plain English; slightly less distinctive |
| **Dewbloom** | Dew + bloom | Soft, lifestyle-oriented | Strong for home market, weaker for commercial |

### Names Checked and Rejected

| Name | Reason |
| :--- | :--- |
| Hortus | Already used by grower and houseplant apps (Hortus, HortusFox) |
| Verdra, Verdanta | Existing agritech/packaging companies |
| Terrova | Registered Minn Kota trademark for app-connected trolling motors |
| Rhizo | Crowded (RhizoTech, Rhizocore, an existing Rust/ESP32 irrigation project "RhizoEdge") |
| Xylo | Too close to Xylem, which sells residential garden irrigation |
| Tendril | Previously used by an energy-software company |

**Before committing:** Run a formal trademark search in the launch markets (KIPRIS for Korea, USPTO for the US, EUIPO/WIPO for Europe and international) in Class 9 (software, devices) and Class 11 (irrigation/climate equipment). Also check domain names (`tendrix.io`, `tendrix.app`, `tendrix.co.kr`), app-store names, and social handles. These early checks are only informal web searches.

---

## 2. Naming Principles

1. **Customer-facing names are plain and self-explanatory.** Users see "Tendrix Grove Hub" and "Auto mode", not internal codenames.
2. **Hardware uses plant-anatomy names.** Each name hints at what the device does, based on the matching part of a plant.
3. **Software services use tree and garden metaphors that match their job.** This keeps them memorable for the team and makes architecture discussions easier.
4. **Code names are short, lowercase, and unique** so they work as crate names, directory names, systemd services, and log prefixes.
5. **No two names sound alike.** For example, no *Sprout* and *Sprig* in the same system.

---

## 3. Customer-Facing Names

### 3.1 Product Tiers

| Old Name | New Name | Who It's For |
| :--- | :--- | :--- |
| Starter | **Tendrix Sprout** | Houseplants, herb shelf, single balcony planter |
| Home | **Tendrix Garden** | Whole-home collections, balconies, small terraces, grow rooms |
| Rooftop / Community | **Tendrix Terrace** | Rooftop gardens, shared building gardens, community plots |
| Commercial / Large | **Tendrix Pro** | Cafes, offices, greenhouses, rooftop farms |

### 3.2 Hardware Devices

| Device | Name | Why the Name Fits |
| :--- | :--- | :--- |
| Soil sensor node (moisture, temperature, EC) | **Tendrix Root** | Roots sense water and nutrients in the soil |
| Climate sensor node (air temp, humidity, light, CO₂) | **Tendrix Leaf** | Leaves sense light and air |
| Valve / pump controller | **Tendrix Stem** | Stems carry water to the plant |
| Rooftop weather station (rain, wind) | **Tendrix Crown** | The crown of a tree faces the weather first |
| Leak sensor | **Tendrix Guard** | Plain name, because its job (protecting property) must be obvious |
| Camera | **Tendrix Iris Cam** | Iris is both a flower and the part of the eye |
| Local hub | **Tendrix Grove Hub** | A grove is where the whole garden gathers |
| Long-range LoRa gateway | **Tendrix Runner** | Runners are shoots that spread plants over long distances |

### 3.3 App & Features

| Feature | Name |
| :--- | :--- |
| Mobile app | **Tendrix** (app store name: "Tendrix – Smart Garden") |
| Web dashboard | **Tendrix Console** |
| Plant profile library | **Almanac** |
| AI plant health check | **Plant Check** |
| Monthly health & resource report | **Garden Report** |
| Automation modes (was Monitor / Assisted / Automatic) | **Watch** / **Ask** / **Auto** |
| Vacation mode | **Away mode** |
| Pause all automation | **Hold** |

---

## 4. Internal Codenames (Engineering)

### 4.1 Hub Services (run on the Grove Hub)

| Codename | Crate / Service | Was | Role | Why the Name Fits |
| :--- | :--- | :--- | :--- | :--- |
| **Heartwood** | `tendrix-heartwood` | `sbms-safety` | Independent safety supervisor with final say over every valve and pump | Heartwood is the hard, protective core of a tree |
| **Cambium** | `tendrix-cambium` | `sbms-engine` | Rules, schedules, plant profiles, weather adjustments | The cambium is the layer where growth decisions happen |
| **Vein** | `tendrix-vein` | `sbms-broker` | Embedded MQTT broker for local devices | Veins carry flow through a leaf |
| **Rings** | `tendrix-rings` | `sbms-store` | Local time-series storage and downsampling | Tree rings are a record of history |
| **Pollen** | `tendrix-pollen` | `sbms-sync` | Encrypted cloud sync and offline buffering | Pollen carries information from place to place |
| **Graft** | `tendrix-graft` | `sbms-bridge` | Matter, Home Assistant, and LoRaWAN (ChirpStack) bridge | Grafting joins a foreign branch to a tree |
| **Iris** | `tendrix-iris` | `sbms-vision` | Camera capture and on-site AI inference | The eye of the system |

### 4.2 Shared Code & Contracts

| Codename | Crate / Directory | Was | Role |
| :--- | :--- | :--- | :--- |
| **Seed** | `tendrix-seed` | `sbms-core` | Shared domain logic (plant profiles, rules, validation, units); everything grows from it |
| **Seed bindings** | `seed-wasm`, `seed-flutter`, `seed-py` | `core-wasm`, `core-flutter`, `core-py` | Seed compiled for web, mobile, and Python |
| **Genome** | `genome/` + `tendrix-genome` crate | `proto/`, `sbms-proto` | Protobuf contracts: the "DNA" every component follows |

### 4.3 Cloud Platform

| Codename | Crate / Service | Was | Role |
| :--- | :--- | :--- | :--- |
| **Canopy** | (platform name) | "Cloud" | The cloud layer covering all sites |
| | `canopy-api` | `cloud-api` | REST/gRPC API for apps |
| | `canopy-ingest` | `cloud-ingest` | Device telemetry intake from MQTT |
| | `canopy-workers` | `cloud-workers` | Weather updates, reports, alert fan-out |
| | `canopy-iris` | `cloud-inference` | Cloud AI inference (Plant Check) |

### 4.4 Firmware (Sensor & Actuator Nodes)

| Crate | Was | Runs On |
| :--- | :--- | :--- |
| `fw-common` | `node-common` | Shared drivers, power management, radio, OTA |
| `fw-root` | `node-soil` | Tendrix Root |
| `fw-leaf` | `node-climate` | Tendrix Leaf |
| `fw-stem` | `node-valve` | Tendrix Stem |
| `fw-guard` | (new) | Tendrix Guard |
| `fw-crown` | (new) | Tendrix Crown (if built in-house; off-the-shelf LoRaWAN in v1) |

### 4.5 Tools, Testing & ML

| Codename | Directory / Binary | Was | Role | Why the Name Fits |
| :--- | :--- | :--- | :--- | :--- |
| **Trowel** | `trowel` CLI | `sbms-cli` | Installer, provisioning, and diagnostics tool | The installer's hand tool |
| **Terrarium** | `terrarium/` | `tests/simulation` | Soil, evaporation, and weather simulator for testing rules | A small, controlled garden world |
| **Nursery** | `nursery/` | `tests/hil` | Hardware-in-the-loop test rigs | Where young plants are tested before planting out |
| **Herbarium** | `herbarium/` | `ml/` | Datasets, labeling, training, model export | A curated collection of labeled plant specimens |

---

## 5. Architecture at a Glance

```
 Tendrix Root / Leaf / Stem / Guard / Crown / Iris Cam     (devices, fw-*)
                     │  Wi-Fi · ESP-NOW · LoRa (via Tendrix Runner)
                     ▼
 ┌──────────────── Tendrix Grove Hub ────────────────┐
 │  Vein (MQTT) ─► Cambium (rules) ─► Heartwood (safety) ─► valves/pumps
 │  Rings (history)   Graft (Matter/HA/LoRaWAN)   Iris (vision)
 │  Pollen (cloud sync)                                │
 └────────────────────────┬───────────────────────────┘
                          ▼
            Canopy (cloud): api · ingest · workers · iris
                          ▼
            Tendrix app  ·  Tendrix Console  ·  Home Assistant
```

All components share **Seed** (domain logic) and **Genome** (message contracts).
