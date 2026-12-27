# 05 — Hub services (Grove Hub)

All services are Rust binaries under systemd (see 02 §2.5). Shared plumbing
(config, MQTT client, logging with `tracing`, `sd_notify`, graceful shutdown) is
in `crates/hub-common`.

Paths:

| Path | Contents |
|---|---|
| `/etc/tendrix/site.toml` | Site ID, name, location (lat/lon), UTC offset, cloud endpoint |
| `/etc/tendrix/heartwood.toml` | Safety limits and valve map (written by Trowel / hub-api, validated on load) |
| `/var/lib/tendrix/heartwood.state` | Heartwood persistent safety state (atomic write: temp file + rename + fsync) |
| `/var/lib/tendrix/cambium.db` | Zones, profiles, approvals (SQLite) |
| `/var/lib/tendrix/rings.db` | History (SQLite, WAL) |
| `/var/lib/tendrix/certs/` | Device certificate and key for Canopy; local API TLS cert |

## 5.1 Heartwood service (`crates/heartwood-svc`)

Wraps the `tendrix-heartwood` library: feeds it events from MQTT, publishes its
actions, and drives the Stem valves with leases.

| ID | Requirement | Pri | Status |
|---|---|---|---|
| HUB-001 | Library guarantees 1–11 (see `crates/heartwood/src/lib.rs`) | M | ✅ |
| HUB-002 | Subscribes: `hub/cmd` (Commands), `dev/+/telemetry` (leak, flow, tank, climate), `hub/cambium/heartbeat` | M | ⬜ |
| HUB-003 | Publishes every `Action` to `hub/action` (QoS 1) before driving hardware | M | ⬜ |
| HUB-004 | Only Heartwood may publish to `dev/<stem>/cmd` (enforced by Vein ACL, PRO-030) | M | ⬜ |
| HUB-005 | Valve driver: on `OpenValve` send `ValveCommand{open, lease_s: 90}`; renew every 30 s while open; on `CloseValve` send close and stop renewing | M | ⬜ |
| HUB-006 | Supply driver: `SupplyOn`/`SupplyOff` map to the master valve output (mains) or pump output (pump sites) on the configured Stem | M | ⬜ |
| HUB-007 | If a Stem does not ACK a command within 3 s: retry twice, then send `Event::ValveLink{reachable:false}` → Heartwood raises `Alarm::StemUnreachable` and treats the valve as closed for accounting (the lease closes it physically) | M | 🟡 library |
| HUB-008 | Internal tick every 1 s (`Event::Tick`) | M | ⬜ |
| HUB-009 | A Guard that misses 3 heartbeats is reported as offline; watering continues but a notification is sent. If **all** Guards of a site are offline, new opens are rejected (`RejectReason::LeakSensingOffline`) | M | ✅ library |
| HUB-010 | Config reload on SIGHUP: validate, apply only if valid, never while a valve is open (deferred until all closed) | S | ✅ |
| HUB-011 | Local alarm output: buzzer pattern + red LED on any lockout | M | ⬜ |
| HUB-012 | Persist lockout, wet leak sensors, faults and daily usage atomically on change; restore on start; on corrupt state file start **locked out** with `Alarm::StateLost` | M | 🟡 library (`snapshot`/`restore`/`start_locked`) |
| HUB-013 | Engine watchdog uses Cambium heartbeats (every 10 s) | M | ✅ library |

`heartwood.toml` example:

```toml
utc_offset_s = 32400          # from the site's time zone (example: UTC+9)
supply = "mains_master"       # mains_master | mains | pump
has_flow_meter = true
meter_min_lpm = 0.1
max_run_s = 900
max_daily_s = 3600
max_concurrent = 1
close_verify_s = 60
frost_guard_c = 2.0           # omit to disable

[[valve]]
id = 1
stem = "stem-7c21"
output = 1
expected_lpm = 0.27

[master]
stem = "stem-7c21"
output = 7
```

## 5.2 Cambium service (`crates/cambium-svc`)

| ID | Requirement | Pri | Status |
|---|---|---|---|
| HUB-020 | Library behaviour: decisions, notifications, dedupe | M | ✅ |
| HUB-021 | Tick every 60 s and immediately after a new soil reading | M | ⬜ |
| HUB-022 | Subscribes `dev/+/telemetry` (soil), `hub/action`, `hub/weather`, `hub/cambium/cmd`; publishes `hub/cmd`, `hub/notify`, `hub/cambium/heartbeat` (10 s), `hub/zone/<id>/state` (retained) | M | ⬜ |
| HUB-023 | `hub/cambium/cmd` accepts: set zone config, set plant profile (the site's own version, PRD-016), set mode, approve, water now (converted to `OpenValve` with `source: User`), hold / resume, away mode | M | ⬜ |
| HUB-024 | Stale-sensor fallback (PRD-010, DEC-011): in Auto mode, a zone with a stale reading waters `pulse_s` once per window, at most 50 % of `max_daily_s`, and notifies; implemented in Seed as `Decision::Water { fallback: true, .. }` | M | ⬜ |
| HUB-025 | Quiet hours: non-safety notifications during quiet hours are held and delivered as one summary at the end of quiet hours | M | ⬜ |
| HUB-026 | Zone state survives restarts (`cambium.db`); approvals expire after 12 h | M | ⬜ |
| HUB-027 | Weather outlook comes from Pollen (`hub/weather`, retained); if older than 6 h it is treated as unknown (no rain skip, no heat boost) | M | ⬜ |

## 5.3 Vein — MQTT broker (`crates/vein`)

| ID | Requirement | Pri |
|---|---|---|
| HUB-030 | Embedded `rumqttd` on 127.0.0.1:1883 (services) and a TLS listener on :8883 for Wi-Fi devices (Stem, Leaf+) | M |
| HUB-031 | Per-client authentication (service tokens, device certs) and topic ACLs per PRO-030 | M |
| HUB-032 | Sustain 200 devices and 50 msg/s; reconnect storms of 200 clients within 10 s without message loss for QoS 1 | M |

Fallback (DEC-008): Eclipse Mosquitto with the same ACL file if `rumqttd` fails HUB-032.

## 5.4 Rings — history (`crates/rings`)

| ID | Requirement | Pri |
|---|---|---|
| HUB-040 | Store every telemetry reading and every Heartwood action and notification | M |
| HUB-041 | Retention: raw 7 days, hourly aggregates (min/avg/max) 400 days, events 400 days | M |
| HUB-042 | Query API (via hub-api): readings for a sensor/zone between times at raw/hourly resolution | M |
| HUB-043 | Offline upload buffer for Pollen: `upload_cursor` per stream | M |
| HUB-044 | Database size < 2 GB for a 20-zone site after 1 year | M |

Schema sketch:

```sql
CREATE TABLE reading (sensor INTEGER, ts INTEGER, kind INTEGER, value REAL,
                      PRIMARY KEY (sensor, kind, ts)) WITHOUT ROWID;
CREATE TABLE reading_hourly (sensor INTEGER, hour INTEGER, kind INTEGER,
                             vmin REAL, vavg REAL, vmax REAL, n INTEGER,
                             PRIMARY KEY (sensor, kind, hour)) WITHOUT ROWID;
CREATE TABLE event (id INTEGER PRIMARY KEY, ts INTEGER, source TEXT, kind TEXT, body BLOB);
CREATE TABLE upload_cursor (stream TEXT PRIMARY KEY, last_id INTEGER);
```

## 5.5 Pollen — cloud sync (`crates/pollen`)

| ID | Requirement | Pri |
|---|---|---|
| HUB-050 | MQTT over TLS 1.3 to Canopy's EMQX broker with the hub's X.509 client certificate (issued by the Tendrix device CA) | M |
| HUB-051 | Upload telemetry in batches (≤ 60 s or 200 readings); actions, alarms and notifications immediately | M |
| HUB-052 | Replay from Rings after an outage, oldest first, rate-limited to 50 msg/s | M |
| HUB-053 | Downlink: commands from Canopy are signature-checked (`command.sig` by Canopy's key), must be < 60 s old, and are forwarded to `hub/cambium/cmd` or `hub/cmd` | M |
| HUB-054 | Fetches the weather outlook hourly from Canopy and publishes `hub/weather` (retained) | M |
| HUB-055 | Pollen has no ACL permission to publish to `dev/+/cmd` | M |

## 5.6 Local API (`crates/hub-api`)

| ID | Requirement | Pri |
|---|---|---|
| HUB-060 | HTTPS on :8443, advertised via mDNS `_tendrix._tcp` | M |
| HUB-061 | Auth: bearer token issued when the app pairs over BLE or the Console signs in via Canopy | M |
| HUB-062 | Same resource model and JSON shapes as the Canopy REST API (07 §7.4), under `/local/v1` | M |
| HUB-063 | Used by the app when on the same network (lower latency, works offline) and by the Home Assistant integration | M |

## 5.7 Trowel — installer & diagnostics CLI (`crates/trowel`)

| ID | Requirement | Pri |
|---|---|---|
| HUB-070 | `trowel status` — services, devices, battery, RSSI, last readings, lockouts | M |
| HUB-071 | `trowel flow-test <zone>` — runs a zone for 60 s, measures flow, writes `expected_lpm` | M |
| HUB-072 | `trowel pair` — opens a pairing window | M |
| HUB-073 | `trowel logs --since 1h` and `trowel bundle` (diagnostic archive for support, secrets redacted) | M |
| HUB-074 | `trowel simulate` — runs Terrarium against the hub's real zone config | S |

## 5.8 Graft — bridges (`crates/graft`)

| ID | Requirement | Pri |
|---|---|---|
| HUB-080 | Matter bridge exposing zones (as valves) and sensors | L |
| HUB-081 | Any control through Graft goes to `hub/cambium/cmd`, never directly to Heartwood or devices | M (when built) |

Home Assistant support in v1 uses the local API from a Python custom
integration (repository `tendrix-ha`, PRD-023), not Graft.
