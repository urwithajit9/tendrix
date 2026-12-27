# 06 — Protocols

## 6.1 Genome (message contracts)

Protobuf files live in `genome/tendrix/v1/`. The current draft is `hub.proto`.

| ID | Requirement | Pri |
|---|---|---|
| PRO-001 | Genome is the only wire format between components (MQTT payloads, ESP-NOW frames, USB-serial frames, cloud uplink) | M |
| PRO-002 | Rust types generated with `prost` (std) and `micropb` (no_std); Dart and TypeScript types generated for the apps | M |
| PRO-003 | Field numbers are never reused; breaking changes create `tendrix.v2` | M |
| PRO-004 | Every message carries `at` (Unix seconds, UTC) set by the sender | M |
| PRO-005 | `buf lint` and `buf breaking` run in CI | S |
| PRO-006 | Add to `hub.proto` in Phase 1: `ValveCommand`/`ValveAck` (leases), `ZoneConfig`, `ZoneState`, `CambiumCommand`, `Notification`, `WeatherOutlook`, `DeviceInfo`, `Heartbeat` | M |

## 6.2 MQTT topics (local, on Vein)

Prefix: `tendrix/<site_id>/`. QoS 1 unless noted. Payload: Genome protobuf.

| Topic | Publisher | Subscribers | Message | Retained |
|---|---|---|---|---|
| `dev/<device_id>/telemetry` | node / radio bridge | Cambium, Heartwood, Rings, Pollen | `Telemetry` | no |
| `dev/<device_id>/info` | device | hub-api, Rings | `DeviceInfo` (fw version, battery, RSSI) | yes |
| `dev/<stem_id>/cmd` | **Heartwood only** | Stem | `ValveCommand` | no |
| `dev/<stem_id>/ack` | Stem | Heartwood | `ValveAck` | no |
| `hub/cmd` | Cambium, hub-api, Pollen | Heartwood | `Command` | no |
| `hub/action` | **Heartwood only** | Cambium, Rings, Pollen, hub-api | `Action` | no |
| `hub/outcome` | Heartwood, Cambium | Pollen, hub-api | `CommandOutcome`, for a command that came with a `command_id` | no |
| `hub/cambium/cmd` | hub-api, Pollen, Graft | Cambium | `CambiumCommand` | no |
| `hub/cambium/heartbeat` | Cambium | Heartwood | `Heartbeat` (QoS 0) | no |
| `hub/zone/<zone_id>/state` | Cambium | hub-api, Pollen | `ZoneState` | yes |
| `hub/notify` | Cambium | Pollen, hub-api, Rings | `Notification` | no |
| `hub/weather` | Pollen | Cambium | `WeatherOutlook` | yes |
| `hub/safety/state` | Heartwood | hub-api, Pollen | `SafetyState` (lockout, faults, supply) | yes |

## 6.3 Access control (Vein ACLs)

| ID | Requirement | Pri |
|---|---|---|
| PRO-030 | Only the `heartwood` client may publish to `dev/+/cmd`, `hub/action` and `hub/safety/state` | M |
| PRO-031 | Devices may publish only to their own `dev/<own_id>/…` topics and subscribe only to `dev/<own_id>/cmd` | M |
| PRO-032 | Pollen and hub-api may publish to `hub/cmd` and `hub/cambium/cmd`, never to `dev/+/cmd` | M |
| PRO-033 | Anonymous clients are rejected; listener on :1883 bound to localhost only | M |
| PRO-034 | Only Heartwood and Cambium may publish to `hub/outcome` | M |

## 6.4 Valve leases (Heartwood ↔ Stem)

```
ValveCommand { at, seq, output, open: bool, lease_s }     // lease_s ≤ 120, ignored when open=false
ValveAck     { at, seq, output, is_open: bool, fault: Option<OutputFault> }
```

| ID | Requirement | Pri |
|---|---|---|
| PRO-020 | An open command is valid for `lease_s`; the Stem closes the output when the lease expires unless a newer open with the same output renews it | M |
| PRO-021 | Commands carry a strictly increasing `seq` per Stem; the Stem ignores an open with a stale or replayed `seq`. A close is carried out whatever its `seq` and never lowers the last one accepted (DEC-029) | M |
| PRO-022 | The Stem acknowledges every command within 500 ms with its actual output state | M |
| PRO-023 | Heartwood renews leases every 30 s with `lease_s = 90`, so two missed renewals are tolerated before the valve closes | M |

## 6.5 ESP-NOW frames (battery nodes ↔ coordinator)

```
| ver (1) | type (1) | device_id (6) | seq (2) | payload (Genome micropb, ≤ 200 B) |
```

| ID | Requirement | Pri |
|---|---|---|
| PRO-040 | Encrypted per peer (CCMP, LMK from pairing); unencrypted frames accepted only in pairing mode | M |
| PRO-041 | Coordinator ACKs with `seq`; the node retries once (FW-003) | M |
| PRO-042 | Grove radio ↔ hub: COBS-framed `RadioFrame { device_id, rssi, payload }` over USB-serial at 921,600 baud. `device_id` is the paired peer the frame came from; `payload` is that node's Genome `Telemetry`, which the hub republishes only if its `device_id` agrees | M |

## 6.6 Provisioning

**Grove Hub / Sprout Stem (BLE):**
1. App scans the QR code: `tendrix://p/<device_id>/<setup_code>`.
2. App connects over BLE; proves knowledge of `setup_code` with SPAKE2 (`spake2` crate) to derive a session key.
3. App sends Wi-Fi SSID/password and a Canopy **claim token** (from `POST /v1/sites/{id}/claim-tokens`) over the encrypted session.
4. Device joins Wi-Fi, generates a key pair, sends a CSR plus the claim token to Canopy `POST /v1/devices/enroll`, and receives its client certificate from the Tendrix device CA.
5. Device connects to EMQX with mTLS. The app sees it online.

**Battery nodes:** paired to their coordinator over ESP-NOW (FW-020). The
coordinator registers them with Canopy on the owner's behalf.

| ID | Requirement | Pri |
|---|---|---|
| PRO-050 | Setup codes are unique per device, printed only on the device label and packaging | M |
| PRO-051 | Claim tokens are single-use and expire after 30 min | M |
| PRO-052 | Factory reset erases Wi-Fi credentials, keys and certificates; the device must be re-claimed | M |

## 6.7 Cloud link (hub/Solo Stem ↔ Canopy EMQX)

Prefix: `canopy/<site_id>/`. mTLS with the device certificate; EMQX ACL
restricts each certificate to its own site prefix.

| Topic | Direction | Content |
|---|---|---|
| `up/telemetry` | device → cloud | batched `TelemetryBatch` |
| `up/event` | device → cloud | `Action`, `Notification`, `SafetyState`, `CommandOutcome` |
| `up/state` | device → cloud | `ZoneState` snapshots (retained per zone) |
| `down/cmd` | cloud → device | `SignedCommand { command_id, command, not_after, target, sig }` (Ed25519, Canopy key; the signature covers every other field, DEC-030) |
| `down/weather` | cloud → device | `WeatherOutlook` (retained) |

Settings (zones, modes, plant profiles, Away) also travel on `down/cmd`, and
Canopy sends each again until the hub confirms it (DEC-031). A request to act is
sent once.

A `CommandOutcome` is `ok` only when the command was carried out; being passed
on is not an outcome. Its `reason` is one of:

* Heartwood: a `RejectReason` in lower case, such as `daily_limit` or `frost`.
* Cambium: `unknown_zone`, `invalid`, `not_stored`.
* Pollen: `no_answer` after 10 s of silence (the command may still have been
  carried out), `not_delivered`, `not_persisted`, or why it refused the message:
  `signature`, `expired`, `window_too_long`, `already_seen`, `unknown_target`.
