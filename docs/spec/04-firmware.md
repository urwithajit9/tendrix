# 04 — Firmware

Firmware lives in the **`tendrix-firmware`** repository (DEC-021), a Cargo workspace targeting
`riscv32imac-unknown-none-elf` (ESP32-C6).

## 4.1 Stack

| Layer | Choice |
|---|---|
| HAL | `esp-hal` (bare metal, `no_std`) |
| Async runtime | `embassy` (`embassy-executor`, `embassy-time`, `embassy-sync`) |
| Radio | `esp-radio` / `esp-wifi` for Wi-Fi, ESP-NOW and BLE |
| Serialization | Genome via `micropb` (no heap) |
| Storage | `sequential-storage` on a flash partition (config, calibration, keys) |
| Boot / OTA | `esp-bootloader-esp-idf` partition table with two OTA slots; images signed (Secure Boot v2) |
| Core logic (Stem Solo) | `tendrix-seed`, `tendrix-heartwood`, `tendrix-cambium` with `default-features = false` (`no_std + alloc`) |

Fallback if the Rust radio stack fails the Phase 2 spike: `esp-idf-svc` (Rust on
ESP-IDF) for the radio layer only.

## 4.2 Common behaviour (`fw-common`)

| ID | Requirement | Pri |
|---|---|---|
| FW-001 | Battery nodes: deep sleep between reports; average current ≤ 20 µA at 10-min interval | M |
| FW-002 | Report cycle: wake → measure → send → wait for ACK (≤ 50 ms) → sleep; total awake ≤ 150 ms (ESP-NOW) | M |
| FW-003 | Retry once on missing ACK; keep up to 12 unsent readings in RTC memory and send them in the next batch | M |
| FW-004 | Report battery voltage and RSSI in every message | M |
| FW-005 | Signed A/B OTA; roll back if the new image doesn't confirm health within 60 s of boot | M |
| FW-006 | OTA for ESP-NOW nodes is relayed by the coordinator in chunks; nodes accept OTA only when battery > 2.9 V | S |
| FW-007 | Secure Boot v2 and flash encryption enabled in production builds | M |
| FW-008 | Device identity: unique device ID and a per-device key generated at first boot; public key registered at provisioning | M |
| FW-009 | Button: short press = send now / identify; 5 s = pairing mode; 15 s = factory reset; on a Root, three short presses within 3 s = calibrate (HW-008) | M |
| FW-010 | LED: green blink = sent OK; amber = no coordinator; red = fault; blue = pairing | M |

## 4.3 Pairing and radio (`fw-common`)

| ID | Requirement | Pri |
|---|---|---|
| FW-020 | Pairing: the coordinator opens a 120 s pairing window (from the app); the node in pairing mode scans channels 1–13 for the coordinator's beacon and exchanges keys | M |
| FW-021 | Lost coordinator (5 consecutive missing ACKs): rescan channels, back off to a 1-hour cycle, keep measuring | M |
| FW-022 | ESP-NOW frames encrypted with a per-peer LMK established at pairing | M |

## 4.4 Tendrix Root (`fw-root`)

| ID | Requirement | Pri |
|---|---|---|
| FW-030 | Measure: power probe, wait 20 ms, take 16 ADC samples, median, power off | M |
| FW-031 | Convert raw counts to VWC % using the stored two-point calibration and a medium curve (potting mix default) | M |
| FW-032 | Adaptive reporting: 10 min normally; immediate report if VWC changes by > 3 points since the last report | S |

## 4.5 Tendrix Guard (`fw-guard`)

| ID | Requirement | Pri |
|---|---|---|
| FW-040 | Wake on wet interrupt; send `LeakReading{wet:true}` immediately, repeat every 10 s until ACKed, then every 60 s while wet | M |
| FW-041 | Beep pattern while wet (can be silenced from the app for 1 h) | M |
| FW-042 | Send `wet:false` after 5 minutes continuously dry | M |

## 4.6 Tendrix Stem (`fw-stem`)

The Stem drives valves. It must be safe on its own, even if the hub or its own
network stack fails.

| ID | Requirement | Pri |
|---|---|---|
| FW-050 | **Valve leases:** a valve opens only on `ValveCommand{open, lease_s ≤ 120}` and closes when the lease expires unless renewed (PRO-020). Heartwood's driver renews every 30 s while the valve should stay open | M |
| FW-051 | Absolute cap: no valve output stays on longer than 20 min continuously, whatever the commands say | M |
| FW-052 | On boot, reset, brown-out, panic, or watchdog reset: all outputs off before anything else | M |
| FW-053 | Kick the external hardware watchdog only from the main supervision task, only while that task confirms the lease table is consistent | M |
| FW-054 | Pump output on only while at least one valve (or the pump-only line) is on; pump off within 100 ms of the last valve closing | M |
| FW-055 | Detect open coil / short per output via current sense; report `OutputFault` and refuse that output until cleared | M |
| FW-056 | Count flow-meter pulses (PCNT peripheral); report L/min every 5 s while any output is on, every 60 s otherwise | M |
| FW-057 | Read tank level every 60 s (and every 5 s while the pump runs) | M |
| FW-058 | Local Hold: long-press button 2 s closes all outputs and rejects opens for 1 h | M |
| FW-059 | Stem acts as ESP-NOW coordinator in Solo mode | M |

### Solo mode (Sprout, `fw-stem --features solo`)

| ID | Requirement | Pri |
|---|---|---|
| FW-060 | Runs Cambium and Heartwood from the shared crates; tick every 60 s | M |
| FW-061 | Persists Heartwood safety state (lockout, faults, daily usage) and zone config to flash on change | M |
| FW-062 | Connects to Canopy over MQTT/TLS for app access, weather outlook and notifications; works without it (no rain skip or heat boost while offline) | M |
| FW-063 | Memory budget: core logic + buffers < 128 KB RAM, firmware < 1.5 MB | M |

## 4.7 Grove radio (`fw-radio`)

| ID | Requirement | Pri |
|---|---|---|
| FW-070 | ESP-NOW coordinator for battery nodes; forwards frames to the hub over USB-serial (COBS-framed Genome messages) | M |
| FW-071 | Hub-side driver (`hub-common::radio`) republishes node messages to Vein topics | M |
| FW-072 | Relays OTA chunks and pairing windows from the hub | M |
