# Site 1 — the India office (7–25 Dec 2026)

The first real Tendrix site, and the plan that overrides the phase order
until it is installed. Written 2026-12-07.

> **Shelved 2026-12-09.** No hardware could be bought and set up before
> 25 Dec, so this plan no longer overrides the phase order. The design
> guidance below still holds when site 1 resumes.

**The constraint that shapes everything:** the owner leaves on **25 Dec
2026**. After that nobody skilled is on site. A helper can follow a clear,
illustrated instruction — refill a tank, move a pot, press a button,
switch a plug off and on, insert a labelled card — and nothing more. So:

* Every fault must end in **"water off"**, never "water on", without anyone
  present (SAF rules, applied to a site that cannot be visited).
* Every repair must be possible **from Korea over the network**, or be one
  of the helper actions above.
* Water that can escape is **bounded by physics**, not by software.

## 1. The site

The owner's own home, indoors, 25 pots. Pots can be regrouped freely; a big window faces south, and glass sliders face east and west. A camera is fine. Inventory:

| Group | Plants | Pots | Water need |
|---|---|---|---|
| Dry | ZZ ×4, snake ×5, aloe ×1, ponytail palm ×1, adenium ×1 | 12 | rarely — overwatering is what kills these |
| Moderate | aglaonema ×3, rubber ×1, pothos ×1, croton/small ornamentals ×2, ruffled fan palm ×1, areca/parlor palm ×1, lucky bamboo/dracaena ×4 | 13 | when the top few cm are dry |

Broadband Wi-Fi; the building inverter covers power cuts. Water at the
site is an overhead tank by gravity — **deliberately not used**, see §2.

## 2. Architecture for this site, and why it differs from the spec

| Decision | Spec / plan default | Site 1 | Why |
|---|---|---|---|
| Water supply | Mains + master valve (Garden) | **Reservoir + 12 V pump** (`Supply::Pump`, already in Heartwood) | An unattended office floor. A reservoir caps the worst case at its own volume; a gravity line from the overhead tank has no cap. Refilling a tank is a helper action. |
| Zones | Per-zone valves on a Stem | **2 NC valves on one Stem** (dry, moderate), pump as the "master" output | The pots can be regrouped, so two clusters by water need replace zones by location. Dripper count per pot sets each pot's share. |
| Sensor nodes | Root: battery, ESP-NOW, via `fw-radio` | **USB-powered ESP32-C6 on Wi-Fi**, several probes per board, publishing straight to Vein | Removes deep sleep (P2-T02), ESP-NOW (P2-T05 radio), `fw-radio` and the hub radio driver (P2-T10) from the critical path. Indoors, a USB charger is always near. Same `dev/<id>/telemetry` topic, so the hub cannot tell the difference. |
| Leak sensing | Guard, a separate battery device | **Leak pads wired to Stem digital inputs** | One firmware fewer. The Stem cuts the pump locally on wet, without the hub. |
| Boards | One per device | **3 ESP32-C6: Stem, one sensor board (≤ 6 probes on ADC1), one pre-flashed spare** | Clustered pots put every probe within a few metres of one board; both boards plug straight into the Pi's USB ports. |
| Firmware stack | DEC-016: `esp-hal`, `esp-idf-svc` as fallback | **`esp-idf-svc`** (std, Wi-Fi + MQTT + TLS in the box) | Wi-Fi + MQTT + mTLS on bare-metal `esp-hal` is weeks of work; on ESP-IDF it is days. Needs a DEC entry. Revisit for battery Roots after the pilot, when P2-T02 can be measured. |
| Firmware updates | OTA (P2-T04, P5-T04) | **Every ESP32 is on a USB cable to the Pi**; the Pi flashes, resets and reads logs over USB | No OTA to write, and no OTA to brick a board. A board that will not boot is reflashed by the Pi. Range is fine indoors with a powered USB hub and 3–5 m cables. |
| App / Console / Canopy | Phases 3–4 | **Not needed by 25 Dec.** Remote access is Tailscale to the Pi; `trowel status` and the hub API over it | Every hour goes to the safety path instead. Canopy on a VPS and the app follow from Korea in January. |
| External watchdog | HW-034, TPS3823 | ESP-IDF task + RTC watchdogs, plus the out-of-band plug (§3) | Can probably not be sourced and wired in time. A known deviation from HW-034 — record it, fix on the P2-T13 PCB. |

What stays exactly as specified: **Heartwood decides every run**, the Stem
holds a lease and closes on expiry (PRO-020…023), Vein's ACLs (SAF-001),
mTLS on the device listener (HUB-030), Heartwood's limits.

## 3. Fail-safe layers, outermost first

Each layer works when every layer inside it has failed.

1. **Bounded water.** 20–30 L reservoir, sitting **lower than every pot's
   soil surface** so nothing can siphon when the pump stops. Tank and pump
   stand in a tray big enough to hold the tank's volume.
2. **Out-of-band kill switch.** The 12 V supply for pump and valves is on a
   Wi-Fi smart plug controlled by the plug vendor's own phone app —
   independent of Tendrix, the Pi and the Stem. A second plug powers the
   Pi, for a hard power-cycle from Korea.
3. **Eyes.** A Wi-Fi camera (its own vendor app) looking at the tank, the
   manifold and the floor. Many faults are diagnosed by looking.
4. **Off by hardware default.** NC valves; logic-level MOSFETs with gate
   pull-downs (HW-033), so reset, brown-out, flashing and a dead board all
   mean off. No relay modules — many are active-low and switch on at boot.
5. **Local cut-offs on the Stem, without the hub.** Low-tank float switch →
   pump off (dry run). Leak pad wet → pump and valves off, latched until
   cleared. Lease expiry → closed. Absolute 20-min cap (FW-05x).
6. **Heartwood limits.** `max_run_s`, `max_daily_s`, `max_concurrent = 1`,
   lockout on leak (SAF-02x). Set conservatively: the dry group can survive
   weeks without water; overwatering it is the realistic harm.
7. **Being told.** A dead-man heartbeat from the Pi to an external checker
   (e.g. healthchecks.io) → email when the hub, Heartwood or the network
   goes silent. Telemetry stops → the owner knows within minutes.

Pi-level recovery, both remote:

* **Hardware watchdog** (`RuntimeWatchdogSec` in systemd) reboots a hung Pi.
* **Rescue card.** Boot order SD-first, then NVMe (`BOOT_ORDER=0xf461`).
  Normally there is no card, so NVMe boots. A labelled, pre-imaged rescue
  microSD with Tailscale already joined stays on site; the helper inserts
  it and power-cycles via the plug, and the owner repairs the NVMe over SSH.

## 4. Shopping list (India) — reduced, 7 Dec

Two zones, three boards, no NVMe, no USB hub. Specs are given so each line
can be priced on Robu.in, Robocraze, Evelta or Amazon.in. Already owned →
skip the line.

| # | Item | Spec to search for | Qty |
|---|---|---|---|
| H1 | Raspberry Pi 5 | 4 GB RAM | 1 |
| H2 | Pi 5 power supply | Official 27 W USB-C PD (5.1 V 5 A) | 1 |
| H3 | Pi 5 cooling + case | Official Active Cooler + any Pi 5 case with fan opening | 1 |
| H4 | microSD | 64 GB, A2, **High Endurance** (SanDisk High Endurance / Samsung PRO Endurance) | 2 (system + rescue) |
| E1 | ESP32-C6 board | ESP32-C6-DevKitC-1-**N8** (8 MB flash) or Waveshare ESP32-C6-DEV-KIT-N8; USB-C | 3 |
| E2 | USB cables | USB-A to USB-C **data** cable, 2 m | 2 |
| E3 | Soil moisture sensor | Capacitive soil moisture sensor v1.2/v2.0, 3.3–5.5 V, analog out (not the two-prong resistive type) | 6 |
| E4 | MOSFET switch module | AOD4184 / D4184 MOSFET trigger module, 3.3 V logic, ≥ 5 A (**not** IRF520) | 4 |
| E5 | Diodes | 1N5819 Schottky (or 1N4007), pack of 10 | 1 pack |
| E6 | Leak sensor | Rain/water drop sensor module with **digital** out (FC-37/YL-83 + comparator board) | 2 |
| E7 | Float switch | Plastic float level switch, side- or vertical-mount, N/O or N/C | 1 |
| E8 | Wiring kit | Dupont jumper set (M-F, F-F), 2-pin screw terminals, small perfboard, 10 kΩ resistors | 1 set |
| E9 | Cable | 3-core flexible wire (probes), 10 m; heat-shrink assortment | 1 each |
| E10 | Enclosure | ABS junction box ~150×100×70 mm | 1 |
| W1 | Pump | 12 V DC diaphragm pump, R385 class, self-priming, 1.5–3 L/min | 2 (1 spare) |
| W2 | Solenoid valve | 12 V DC **normally closed**, 1/4" quick-connect (RO inlet type) | 3 (1 spare) |
| W3 | 12 V supply | 12 V 3 A adapter, 5.5×2.1 mm barrel + female barrel-to-screw adapter | 1 |
| W4 | RO fittings | 1/4" RO tube 5 m, 1/4" tee ×2, 1/4" non-return (check) valve, inline sediment filter | 1 set |
| W5 | Drip kit | 4/7 mm drip tube 20 m, 4 mm tees/joiners/end-caps, adjustable drippers on stakes ×30 | 1 kit |
| W6 | Reservoir | Any 20 L bucket/can with lid + a tray it fits in | 1 |
| W7 | Pot trays | Under every pot that lacks one | as needed |
| R1 | Smart plug | Wi-Fi smart plug, 10 A, app control (works without a hub) | 1 |
| R2 | Camera | An old Android phone with a camera app, or a Wi-Fi pan/tilt camera | 1 |
| T1 | Tools | Multimeter, 1 L measuring jug | if not owned |

Optional later: a second smart plug for the Pi, an NVMe HAT + SSD, an
SHT40/AHT20 room sensor.

## 5. Schedule

**Gate on 18 Dec:** if the Stem has not passed every drill in §6 on the
bench, site 1 ships **monitor-only**, and the helper waters by a printed
schedule. These plants tolerate that for weeks; a half-tested valve
controller is the one outcome worse than no controller.

| Dates | Owner (👤) | Code (🤖) |
|---|---|---|
| **7–10 Dec** | Order everything. Map pots → 2 groups (dry, moderate). Choose tank spot. | DEC-028 (this architecture). `core-v` tag. `fw-stem` on `esp-idf-svc`: Wi-Fi, mTLS to Vein, lease table (host tests first), outputs off by default, local float/leak cut-offs, 20-min cap. `fw-root-wifi`: median ADC per probe → `Telemetry`. Device certificates for the boards. Site config for Pump supply, 2 valves, IST. |
| **11–13 Dec** | Pi: NVMe, OS, the CI arm64 `.deb` → **P1-T16a**. Tailscale. Flash boards from the Pi. | Remote ops kit: flash/reset/log scripts over USB, deploy + rollback script for `.deb`s, heartbeat timer, hardware watchdog, rescue card image, boot order. |
| **14–17 Dec** | Bench: build the Stem box, plumb into buckets, measure each zone's L/min, calibrate probes in air/water and per pot type. | Fixes from the bench. Conservative Cambium/Heartwood settings per zone. |
| **18 Dec** | **Gate** — run every drill in §6. | |
| **19–21 Dec** | Install in the office. 48 h monitor-only, then capped automatic watering. | Watch from Tailscale *only*, as if from Korea. |
| **22–23 Dec** | Soak test. Re-run drills on the installed system. | Fix only what the drills find. Freeze. |
| **24 Dec** | Hand-over: laminated helper card (refill, plug off/on, rescue card, who to call); label everything; spares in one labelled box. | Final backup of the NVMe image. |
| **25 Dec** | Leave. | |

**Hub-side kit (7 Dec, no hardware needed):** site config, heartbeat,
watchdog, flash and deploy scripts, runbook and helper card — see
[../site-1/RUNBOOK.md](../site-1/RUNBOOK.md). It found two things the Stem
firmware must publish or Heartwood refuses every run (water off, never on):
a `LeakReading` per pad every 15 min as the Guard heartbeat (SAF-026), and a
`TankReading` from the float (`Supply::Pump` dry-run protection). Runbook §2.

### Status, 8 Dec

Built and tested without hardware (nothing below has run on a board yet):

* `fw-idf` (DEC-028): `stem` and `sensor` images on `esp-idf-svc`. The rules
  they run are in `fw-common` with host tests: lease table, debounce, soil
  calibration and probe list, send schedule (15-min heartbeat), and the
  Genome wire format checked against the hub's own prost types.
* `scripts/site/make-certs.sh`: site CA, Vein's server certificate, one
  client certificate per board. RUNBOOK §4.1a.
* Hub fix, DEVELOPMENT.md finding 56: a hub restart no longer makes the Stem
  refuse every command.
* `trowel pair` prints the hub certificate's fingerprint for Home Assistant.

Left for the bench (14–17 Dec): TLS 1.3 from mbedTLS to Mosquitto, the
IP SAN check, pin levels on the MOSFET modules, the float and leak module
polarity, raw ADC counts per probe.

## 6. Drills (all must pass on 18 Dec and again on 23 Dec)

Each one during a real watering run, observed by camera and telemetry:

1. Pull the hub's Ethernet / stop Wi-Fi → valve closes within the lease.
2. `systemctl stop heartwood` → closes within the lease.
3. Hard power-off the Pi → closes within the lease.
4. Unplug the Stem's USB (power) → closes immediately (NC).
5. Wet a leak pad → pump off at once, lockout in Heartwood, owner notified.
6. Drain the tank below the float → pump refuses to start.
7. Smart plug off from the phone app on mobile data → everything stops.
8. Reflash the Stem from the Pi over Tailscale, then reflash a deliberately
   broken image and recover.
9. Rescue card: boot it, reach it over Tailscale, boot NVMe again.
10. Deploy a hub `.deb` and roll it back, over Tailscale.

## 7. After 25 Dec, from Korea

* Hub software: CI builds the arm64 `.deb`; deploy over Tailscale with the
  rollback script; never deploy without the previous package on disk.
* Firmware: CI builds images; the Pi flashes over USB; keep the last good
  image on the Pi and flash it back on any failed post-flash check.
* No change to safety limits remotely without re-running drills 1–3 by
  camera.
* Then, in order: Canopy on a VPS (P3-T12, with P3-T11's backups first),
  the app (P4-T02…), Home Assistant (P4-T11) if wanted.

## 8. Placement

* **Zone A, dry** — aloe, adenium, ponytail palm by the **south** window
  (full sun); ZZ and snake plants just inside them (they tolerate less).
* **Zone B, moderate** — aglaonema, pothos, rubber, palms, dracaena,
  croton by the **east** slider (morning sun, bright indirect). Avoid the
  west glass for aglaonema and pothos: afternoon sun scorches them.
* **Equipment corner between the two**: Pi, Stem box, tank and pump in
  one tray on the floor — tank below every pot's soil line. Camera sees
  the tank, the tray and both clusters.
