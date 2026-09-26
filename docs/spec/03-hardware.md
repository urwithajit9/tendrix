# 03 — Hardware

All v1 devices use **pre-certified ESP32-C6 modules** (e.g. ESP32-C6-MINI-1).
Certification is out of scope for this phase (DEC-014), but pre-certified
modules keep that door open. Prices are indicative component costs at 1k units
(USD, mid-2026) and must be re-quoted.

## 3.1 Radio topology (DEC-013)

* **Battery nodes** (Root, Leaf-battery, Guard) talk **ESP-NOW** (encrypted with
  per-peer keys) to a mains-powered **coordinator**:
  * Garden: the **Grove radio**, an ESP32-C6 on the Grove Hub connected over USB-serial.
  * Sprout Solo: the **Stem** itself.
* Mains-powered devices (Stem, Leaf-USB, Grove Hub) use **Wi-Fi**.
* The coordinator's Wi-Fi channel is the ESP-NOW channel; nodes rescan when
  they lose the coordinator (FW-021).

## 3.2 Tendrix Root — soil sensor node

| ID | Requirement | Pri |
|---|---|---|
| HW-001 | ESP32-C6 module, 2×AA lithium (Li-FeS₂) cells, ≥ 12 months at 10-min reporting | M |
| HW-002 | Capacitive soil probe, electronics fully potted below the soil line, conformal coating above | M |
| HW-003 | Probe excitation switched off between readings (no DC through soil) | M |
| HW-004 | Soil temperature (NTC in the probe tip) | S |
| HW-005 | Up to 2 probes per node (for large pots or two similar pots) | S |
| HW-006 | Enclosure IP65 (head), UV-stabilized ASA; stake length 120 mm | M |
| HW-007 | One button (pair / wake), one RGB LED | M |
| HW-008 | Factory calibration: raw counts in air and in water stored per probe | M |

Target BOM: $7–10 (single probe).

## 3.3 Tendrix Leaf — climate node

| ID | Requirement | Pri |
|---|---|---|
| HW-010 | Sensirion SHT45 (air temp/humidity), Vishay VEML7700 (lux) | M |
| HW-011 | Two variants: **Leaf** (battery, ESP-NOW) and **Leaf+** (USB-C powered, Wi-Fi, adds Sensirion SCD41 CO₂) | M / S |
| HW-012 | Outdoor use requires a radiation shield accessory | S |

Target BOM: $8–12 (Leaf), $35–45 (Leaf+).

## 3.4 Tendrix Guard — leak sensor

| ID | Requirement | Pri |
|---|---|---|
| HW-020 | Conductive sensing pad (under trays) or 1 m sensing cable variant | M |
| HW-021 | Wake on wet via GPIO interrupt (no polling); report within 1 s of detection | M |
| HW-022 | Local piezo beeper sounds while wet (even with no coordinator) | M |
| HW-023 | Heartbeat every 60 min; coordinator marks it offline after 3 missed heartbeats | M |
| HW-024 | 2×AAA lithium, ≥ 24 months | M |

Target BOM: $5–7.

## 3.5 Tendrix Stem — valve/pump controller

| ID | Requirement | Pri |
|---|---|---|
| HW-030 | ESP32-C6 module; 12 V DC input (external certified adapter, 2 A); no mains voltage on the board | M |
| HW-031 | **Stem-2** (Sprout): 2 valve outputs + 1 pump output. **Stem-6** (Garden): 6 valve outputs + 1 master/pump output | M |
| HW-032 | Outputs: low-side N-MOSFETs with flyback diodes; per-output current sense to detect open coil / short | M |
| HW-033 | Outputs are **off by hardware default**: pull-downs on gate drive, off during reset, brown-out and flashing | M |
| HW-034 | External hardware watchdog (e.g. TPS3823-class) resets the MCU if firmware stops kicking it; reset turns all outputs off | M |
| HW-035 | Inputs: 1 pulse input (flow meter), 1 analog input 0.5–4.5 V (tank pressure sensor), 1 digital input (float switch) | M |
| HW-036 | Supports 12 V DC normally-closed solenoid valves (≤ 500 mA each) and 12 V pumps (≤ 1.5 A) | M |
| HW-037 | Button (pair / Hold), RGB LED, buzzer | M |
| HW-038 | DIN-rail or wall-mount enclosure, IP54 (indoor/balcony), cable glands | M |

Target BOM: $14–18 (Stem-2), $22–28 (Stem-6).

## 3.6 Tendrix Grove Hub

| ID | Requirement | Pri |
|---|---|---|
| HW-040 | Raspberry Pi Compute Module 5 (4 GB RAM, 32 GB eMMC) on a Tendrix carrier board (pilot: Raspberry Pi 5 + NVMe) | M |
| HW-041 | Grove radio: ESP32-C6 module on the carrier, connected via USB-serial, firmware `fw-radio` | M |
| HW-042 | RTC with backup cell; status RGB LED; buzzer; recessed reset button | M |
| HW-043 | USB-C PD power; optional UPS module keeping the hub up ≥ 15 min | S |
| HW-044 | Ethernet port + Wi-Fi; BLE for provisioning | M |
| HW-045 | Hardware watchdog enabled (`bcm2835_wdt`) and fed by systemd | M |

Target BOM: $85–120 (CM5 carrier version).

## 3.7 Plumbing accessories (sourced, not built)

| ID | Item | Requirement | Pri |
|---|---|---|---|
| HW-050 | Master valve | 12 V DC normally closed, fitted upstream of all zone valves on mains sites | M (Garden mains) |
| HW-051 | Backflow preventer | Certified, required on every mains connection | M |
| HW-052 | Filter + pressure regulator | 1.5 bar regulator, 120-mesh filter | M |
| HW-053 | **Flow meter** | Must resolve zone flows down to 0.1 L/min (home drip zones run 0.07–0.3 L/min; see DEVELOPMENT.md finding 1). Candidate evaluation is task P2-T12. Zones below the meter's minimum run without flow checks (Heartwood `meter_min_lpm`). | M |
| HW-054 | Tank level | 0–5 kPa submersible pressure sensor (0.5–4.5 V) or float switch (low-level only) | M (pump sites) |
| HW-055 | Pump | 12 V diaphragm pump, 1–3 L/min, self-priming | M (pump sites) |
| HW-056 | Drip kit | 4 mm microtube, pressure-compensating emitters 1/2/4 L/h, stakes | M |

## 3.8 Kit contents and cost targets

| Kit | Contents | Target hardware cost | Target retail |
|---|---|---|---|
| Sprout Tap | Stem-2, 2 Root, 1 Guard, filter/regulator/backflow set, drip kit (8 emitters) | ≤ $60 | ~$129 |
| Sprout Tank | Stem-2, 2 Root, 1 Guard, pump, float switch, 10 L tank, drip kit | ≤ $65 | ~$139 |
| Garden (5 zones, 20 pots) | Grove Hub, Stem-6, 8 Root, 1 Leaf, 4 Guard, master valve, flow meter, plumbing set, drip kit (20 emitters) | ≤ $330 | ~$690 |

Costs match the 20-plant estimate (≈ $300–550) at the lower end, which assumes
volume pricing and in-house Root/Guard boards.
