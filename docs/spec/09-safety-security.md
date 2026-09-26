# 09 — Safety, security & privacy

## 9.1 Safety requirements

Safety requirements are never traded off against features, schedule or cost.
Any change touching them needs a test that fails without the change.

### Water control

| ID | Requirement | Where enforced | Status |
|---|---|---|---|
| SAF-001 | No valve opens except through Heartwood | Architecture, Vein ACL (PRO-030) | ✅ library / ⬜ ACL |
| SAF-002 | Every open has a finite duration ≤ `max_run_s` (default 15 min) | Heartwood | ✅ |
| SAF-003 | Per-valve daily budget ≤ `max_daily_s` (default 60 min) | Heartwood | ✅ |
| SAF-004 | At most `max_concurrent` zone valves open (default 1) | Heartwood | ✅ |
| SAF-005 | Supply on before the first valve opens and off after the last closes (after close verification) | Heartwood | ✅ |
| SAF-006 | Valves are normally closed; outputs off on power loss, reset, brown-out, flashing, panic | Hardware + Stem firmware (HW-033, FW-052) | ⬜ |
| SAF-007 | Stem closes a valve when its lease expires (≤ 120 s) and never keeps one open > 20 min | Stem firmware (FW-050/051) | ⬜ |
| SAF-008 | Stem hardware watchdog resets the MCU (all outputs off) if firmware hangs | Hardware (HW-034) | ⬜ |
| SAF-009 | Heartwood closes everything if Cambium is silent > 5 min | Heartwood | ✅ |
| SAF-010 | Heartwood safety state (lockout, wet leak sensors, faults, daily usage) survives restarts; unreadable state ⇒ start locked out | Heartwood library ✅; file persistence in heartwood-svc (HUB-012) ⬜ | 🟡 |

### Leaks and flow

| ID | Requirement | Where enforced | Status |
|---|---|---|---|
| SAF-020 | Wet leak sensor ⇒ close all valves and supply immediately, lockout | Heartwood | ✅ |
| SAF-021 | Lockout clears only after every leak sensor is dry **and** a person confirms | Heartwood + app checklist | ✅ / ⬜ app |
| SAF-022 | Flow with all valves closed (fresh reading after the last close) > threshold for the grace period ⇒ lockout | Heartwood | ✅ |
| SAF-023 | Close verification detects a stuck valve on master-valve sites | Heartwood | ✅ |
| SAF-024 | No flow with valves open ⇒ close, alarm, latch the valve until confirmed | Heartwood | ✅ |
| SAF-025 | Flow thresholds scale with the expected zone flow; zones below the meter minimum are not flow-checked | Heartwood | ✅ |
| SAF-026 | All Guards offline ⇒ new opens rejected (HUB-009) | Heartwood | ✅ |

### Pump, frost, fallback

| ID | Requirement | Where enforced | Status |
|---|---|---|---|
| SAF-030 | Pump runs only with a tank reading < 1 h old and ≥ `tank_min_pct` | Heartwood | ✅ |
| SAF-031 | Stale-sensor fallback never exceeds 50 % of the zone's daily budget (DEC-011) | Seed | ✅ |
| SAF-032 | Frost guard (optional per site) blocks and stops watering below the set air temperature; with the guard on, an unknown or > 1 h old temperature blocks new watering | Heartwood | ✅ |
| SAF-033 | Remote commands are subject to exactly the same limits as automation | Heartwood | ✅ |

## 9.2 Security requirements

| ID | Requirement | Pri |
|---|---|---|
| SEC-001 | No default passwords anywhere; every device has a unique setup code and key pair | M |
| SEC-002 | All device ↔ hub (Wi-Fi) and hub ↔ cloud traffic uses TLS 1.3 with mutual authentication | M |
| SEC-003 | ESP-NOW traffic encrypted per peer (PRO-040) | M |
| SEC-004 | Signed firmware (Secure Boot v2 on ESP32-C6; signed RAUC bundles on the hub); flash encryption on ESP32-C6 in production | M |
| SEC-005 | Cloud → hub commands signed (Ed25519) and time-limited (60 s); the hub rejects unsigned or expired ones | M |
| SEC-006 | Least privilege: each hub service runs as its own Unix user; systemd sandboxing (`ProtectSystem=strict`, `NoNewPrivileges`, etc.) | M |
| SEC-007 | Dependency auditing in CI (`cargo deny`, `cargo audit`); SBOM (CycloneDX) per release | M |
| SEC-008 | Secrets never logged; `trowel bundle` redacts keys, tokens and Wi-Fi passwords | M |
| SEC-009 | Vulnerability disclosure policy (`SECURITY.md`) and a documented security-update support period | S |
| SEC-010 | Fuzz the Genome decoders and the COBS/ESP-NOW frame parsers (`cargo fuzz`), 1 h per parser in nightly CI | S |

### Threat model (summary)

| Threat | Mitigation |
|---|---|
| Attacker on home Wi-Fi opens valves | mTLS + ACLs on Vein; only Heartwood can command Stems; leases and limits |
| Spoofed ESP-NOW leak "dry" message to clear a lockout | Encrypted frames; lockout also needs a person's confirmation |
| Compromised cloud sends malicious commands | Hub still enforces all safety limits locally; commands can't bypass Heartwood |
| Stolen phone | Short-lived tokens; owner can revoke sessions; guest access expires |
| Malicious firmware | Secure boot, signed OTA |

## 9.3 Privacy

| ID | Requirement | Pri |
|---|---|---|
| SEC-020 | Collect only what the product needs: sensor data, device health, account email, site location at ~1 km precision (for weather) | M |
| SEC-021 | Users can export and delete all their data (CLD-021) | M |
| SEC-022 | Analytics and crash reporting are opt-in | M |
| SEC-023 | Phone photos for Plant Check (later) are processed only with explicit consent and deleted after 30 days unless saved | L |
