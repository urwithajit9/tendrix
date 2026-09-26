# 08 — Apps

## 8.1 Tendrix app (mobile)

Flutter (iOS 16+, Android 10+). Shared logic via `seed-flutter`
(`flutter_rust_bridge`): zone validation, rule preview, Genome decoding and
BLE provisioning. State management: Riverpod. English strings in ARB files
(i18n-ready).

### Screens

| ID | Screen | Contents | Pri |
|---|---|---|---|
| APP-001 | Sign in / register | Email + password, verify email, forgot password | M |
| APP-002 | Add site | Name, location (map pin or current location), time zone | M |
| APP-003 | Add hub / Solo Stem | QR scan → BLE provisioning (PRO-050…052) → Wi-Fi → online check | M |
| APP-004 | Add device | Open pairing window, press the device button, name it, place it | M |
| APP-005 | Zone wizard | Choose plants (Almanac search) → sensor → valve output → emitter count → 30 s test run with flow check → mode (default Ask) | M |
| APP-006 | Home | Zone cards (green / yellow / red), moisture, next planned action, site banner for Hold, Away or lockout | M |
| APP-007 | Zone detail | 24 h / 7 d / 30 d moisture chart with target band, watering bars, last and next watering, Water now, mode switch, settings | M |
| APP-008 | Alerts inbox | Notifications grouped by day; Approve button on Ask proposals | M |
| APP-009 | Safety lockout | Full-screen on lockout: what happened, where, checklist, **I've fixed it** (requires every checklist item ticked) | M |
| APP-010 | Devices | Battery, signal, firmware, last seen; identify (blink); remove | M |
| APP-011 | Settings | Quiet hours, Away mode, members and guests, units, account | M |
| APP-012 | Tank (pump sites) | Level gauge, estimated days left, refill confirmation | M |
| APP-013 | Rule preview | "What would have happened last week with these settings?" (runs Seed on history) | S |
| APP-014 | Garden Report | Monthly water use and zone health | S |

### Behaviour

| ID | Requirement | Pri |
|---|---|---|
| APP-020 | Uses the hub's local API when on the same network (mDNS), otherwise Canopy; the choice is invisible to the user | M |
| APP-021 | Every control shows its real result (from Heartwood's action), not an optimistic guess; rejections are explained in plain language | M |
| APP-022 | Safety alarms use a critical/high-priority notification channel | M |
| APP-023 | Works with system text scaling up to 200 % and screen readers (labels on all controls) | M |
| APP-024 | Colour is never the only status signal (icons + text on zone cards) | M |

## 8.2 Tendrix Console (web)

React + TypeScript (Vite), TanStack Query, a charting library (e.g. ECharts),
`seed-wasm` for validation and rule preview. Same API as the app.

| ID | Requirement | Pri |
|---|---|---|
| APP-040 | Site overview (all zones, devices, safety state) | M |
| APP-041 | Zone editor with rule preview on history | S |
| APP-042 | History explorer: readings and events across zones, CSV export | M |
| APP-043 | Plant profile editor (site-specific copies of Almanac profiles) | S |
| APP-044 | Members and guest access management | M |

## 8.3 Home Assistant integration

Repository **`tendrix-ha`** (DEC-021): Python custom integration `custom_components/tendrix`, installed via HACS.

| ID | Requirement | Pri |
|---|---|---|
| APP-060 | Discovers hubs via mDNS; pairs with a token shown in the app | S |
| APP-061 | Entities: per zone `valve` (open = water now), `sensor` moisture, `select` mode; site `switch` Hold; `binary_sensor` leak/lockout | S |
| APP-062 | Uses only the local API; control goes through Cambium (HUB-081) | S |
