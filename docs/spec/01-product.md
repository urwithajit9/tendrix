# 01 — Product

## 1.1 Purpose

Tendrix keeps plants healthy with less work and less water, and protects the
home from water damage. It monitors soil and climate, waters automatically
within safe limits, and tells the person only what needs their attention.

## 1.2 Tiers in v1

| Tier | Setting | Size | Hardware | Topology |
|---|---|---|---|---|
| **Sprout** | Herb shelf, a few houseplants, one balcony planter | 1–8 pots, 1–2 zones | 1 Stem (with built-in logic), 1–2 Root, 1 Guard, pump or valve | **Solo**: no hub; the Stem runs the core logic and connects to the cloud over Wi-Fi |
| **Garden** | Whole-home plants, balcony, small terrace, grow room | 8–60 pots, 2–8 zones | Grove Hub, 1–2 Stem, Root per zone, 1–2 Leaf, Guard per tray area, flow meter | **Hub**: Grove Hub runs all services locally; cloud optional |
| **Terrace** *(pilot only)* | Rooftop / community garden | 5–20 zones | Garden + Runner (LoRa gateway), Crown (weather) | Hub + LoRaWAN |

Tendrix **Pro** (commercial) is out of scope for v1.

## 1.3 Users and roles

| Role | Who | Can |
|---|---|---|
| Owner | Buys and sets up the system | Everything, incl. members, deleting the site |
| Member | Family, flatmate | View, water manually, approve, change modes, reset lockouts |
| Guest | Neighbour watering during holidays | View, water manually, approve (time-limited access) |

## 1.4 Core concepts

* **Site** — one home or garden, with one Grove Hub (Garden) or one Solo Stem (Sprout).
* **Zone** — plants that share a valve, a soil sensor and a plant profile.
* **Plant profile** — target ranges from the **Almanac** (built-in) or user-edited.
* **Mode** per zone: **Watch** (notify only), **Ask** (propose, run on approval),
  **Auto** (water within limits).
* **Hold** — pause all watering now.
* **Away mode** — tighter checks and more notifications while nobody is home.
* **Lockout** — safety stop after a leak or unexpected flow; cleared only by a person.

## 1.5 Feature requirements

| ID | Requirement | Pri | Status |
|---|---|---|---|
| PRD-001 | Monitor soil moisture per zone at least every 10 minutes | M | 🟡 logic done |
| PRD-002 | Monitor air temperature, humidity and light where a Leaf is installed | M | ⬜ |
| PRD-003 | Three modes per zone: Watch, Ask, Auto; changeable at any time | M | ✅ core |
| PRD-004 | Auto watering uses cycle-and-soak pulses until the profile's target is reached | M | ✅ core |
| PRD-005 | Watering windows per zone (outdoor default 05–09 and 18–21; indoor 08–20) | M | ✅ core |
| PRD-006 | Skip starting a cycle when ≥ 4 mm rain is forecast in 12 h (outdoor zones), but only while moisture is at most 3 points below the profile's low end (DEC-020) | M | ✅ core |
| PRD-007 | Water earlier (trigger +5 VWC points) when forecast max ≥ 30 °C | M | ✅ core |
| PRD-008 | Critical dryness (≥ 10 points below the low end) overrides windows and rain skip | M | ✅ core |
| PRD-009 | Per-zone daily watering budget (default 30 min) | M | ✅ core |
| PRD-010 | Stale sensor in Auto mode → conservative fallback schedule, capped at 50 % of the daily budget, and notify (DEC-011) | M | ✅ core |
| PRD-011 | Manual "water now" for a zone (duration 1–15 min) from the app | M | ⬜ |
| PRD-012 | Hold: stop all watering immediately; resume manually or after a chosen time | M | 🟡 CloseAll exists |
| PRD-013 | Leak detection with automatic shut-off and lockout | M | ✅ core |
| PRD-014 | Stuck-valve and no-flow detection (Garden, when a flow meter is fitted) | M | ✅ core |
| PRD-015 | Tank level monitoring and pump dry-run protection (pump sites) | M | ✅ core |
| PRD-016 | Almanac with ≥ 30 built-in profiles at launch (40 today, awaiting horticulture review); user-editable copies | M | 🟡 |
| PRD-017 | Notifications with quiet hours (default 22:00–07:00, safety alarms always delivered) | M | ⬜ |
| PRD-018 | Away mode: repeat unresolved alerts every 2 h instead of 6 h; daily summary | S | ⬜ |
| PRD-019 | History: moisture, watering and alarms for 1 year (hourly after 7 days) | M | ⬜ |
| PRD-020 | Garden Report: monthly summary of water use and zone health | S | ⬜ |
| PRD-021 | Works fully offline on the Garden tier (all watering and safety local) | M | ✅ by design |
| PRD-022 | Shared access: invite members and time-limited guests | M | ⬜ |
| PRD-023 | Home Assistant integration (local API) | S | ⬜ |
| PRD-024 | Matter bridge for zones and sensors | L | ⬜ |
| PRD-025 | Plant Check: photo-based health suggestions | L | ⬜ |
| PRD-026 | English UI, with all strings externalized for translation (i18n-ready) | M | ⬜ |

## 1.6 Key user flows

### F1 — Set up a Garden site (target: ≤ 30 minutes, no support call)
1. Install the app, sign in (email + password; social sign-in later).
2. Scan the QR code on the Grove Hub → app finds it over BLE → sends Wi-Fi credentials.
3. Hub appears online; app asks for the site name and location (for weather).
4. Add devices: press the button on each Root/Leaf/Stem/Guard → app finds it
   via the hub → assign it a name and place.
5. Create zones: choose plants from the Almanac → assign Root sensor and Stem
   valve → confirm emitter count (sets expected flow) → choose mode (default **Ask**).
6. Test watering per zone (30 s run, flow confirmed).
7. Done: home screen shows zone cards.

### F2 — Daily use
Home screen shows each zone as green / yellow / red with moisture and next
planned action. Most days require no action.

### F3 — Ask mode approval
Notification "Basil at 24 %: water 4 min?" → tap **Approve** → cycle runs
(several pulses) → zone returns to green.

### F4 — Leak
Water shuts off → critical notification → lockout screen with a checklist
(find the leak, dry the sensor, check fittings) → **I've fixed it** → lockout cleared.

### F5 — Sprout setup (target: ≤ 15 minutes)
Scan the QR code on the Stem → BLE provisioning → add Root and Guard by button
press → one or two zones → done. No hub.

## 1.7 Out of scope for v1

* Pro tier, multi-site management, role-based staff accounts
* Fixed cameras and on-device AI (Iris) — Plant Check comes later via phone photos
* Motorized vents, shade, heaters; HVAC integration
* Hydroponic nutrient dosing
* Structural or waterproofing assessment of rooftops
