# Phase 2 — Firmware and hardware bring-up

**Goal:** Root, Leaf, Guard, Stem and the Grove radio run Rust firmware on
ESP32-C6 dev boards and work with the Phase 1 hub; Sprout Solo runs on a Stem.

**Duration:** ~10 weeks (weeks 3–12). **Milestone:** M2.

**Hardware to buy first (👤):** see
the private prototype-parts notes for the staged list with
prices, suppliers, alternatives and the open decisions. In summary:
6× ESP32-C6-DevKitC-1, 2× capacitive soil probes,
SHT45 and VEML7700 breakouts, 2× 12 V NC solenoid valves, MOSFET driver board
or relay-free low-side driver, 12 V 2 A supply, water-level pressure sensor,
2–3 candidate low-flow meters, a USB power profiler (e.g. Nordic PPK2 or
Joulescope), a probe (ESP32-C6 has built-in USB-JTAG).

**Exit criteria**
- [ ] Dev-board Root, Guard and Stem ran 7 days on the bench with the hub: no missed leak, no lease violation, readings ≥ 99 % delivered
- [ ] Root average current measured ≤ 20 µA at 10-min interval (or a documented plan to reach it)
- [ ] Sprout Solo waters two pots from a tank on the bench for 7 days without the hub
- [ ] Low-flow meter chosen (or flow checks formally disabled for Sprout, with the spec updated)

---

### P2-T01 — Firmware workspace and CI 🔄 (flashing needs a board)
- **Spec:** 04 §4.1 · **Depends on:** — · **Size:** M · 🤖
- **Do:** in repository `tendrix-firmware`: Cargo workspace (`riscv32imac-unknown-none-elf`), `esp-hal` + `embassy`, `probe-rs` runner config, `defmt` logging, one binary per device, CI build job (build only, no hardware); depend on `tendrix-seed`/`heartwood`/`cambium` via git tag `core-v0.1.0` with `default-features = false` (this also closes P1-T04's RISC-V check).
- **Done when:** [x] all firmware binaries build — five images link for
  `riscv32imac-unknown-none-elf`, workflow in `tendrix-firmware`; [x] CI
  runs it; [ ] `cargo run`
  flashes a dev board (👤, needs hardware)
- **Result:** `tendrix-firmware` at `65dd664`. `fw-common` plus one binary per
  device on `esp-hal` 1.x, `embassy`, `defmt`, `probe-rs`. `fw-stem` takes all
  three shared crates by tag, so this is the first thing to consume P1-T04's
  `no_std` work from outside the repository that produced it — it holds.
  `fw-common` has no `esp-hal` dependency yet on purpose, so its logic tests
  on the host; P2-T04 adds what needs the chip.
  **Blocked on 👤:** the main repository is private, so cargo cannot resolve
  the shared crates without credentials — locally or in CI. `Cargo.lock` is
  therefore absent and should be committed after the first authenticated
  build.

### P2-T02 — Spike: deep-sleep current 👤🤖 ⬜
- **Spec:** FW-001, NFR-007 · **Depends on:** P2-T01 · **Size:** M
- **Do:** 🤖 minimal wake–measure–ESP-NOW-send–sleep firmware; 👤 measure with a power profiler.
- **Done when:** [ ] awake time and average current recorded in DEVELOPMENT.md; [ ] decision: stay on `esp-hal` or fall back to `esp-idf-svc` for the radio (DEC-016)

### P2-T03 — Spike: ESP-NOW + Wi-Fi coexistence ⬜
- **Spec:** DEC-013, FW-059 · **Depends on:** P2-T01 · **Size:** M · 🤖 + 👤 (2 boards)
- **Do:** Stem-role board connected to Wi-Fi receives ESP-NOW frames from a node on the AP's channel; test channel change handling.
- **Done when:** [ ] 1,000 frames, ≥ 99.5 % delivered with Wi-Fi traffic running

### P2-T04 — `fw-common` 🔄 (logic done; bindings and the board test are 👤)
- **Spec:** FW-004, FW-005, FW-008…010 · **Depends on:** P2-T01 · **Size:** L · 🤖
- **Do:** flash storage (`sequential-storage`), device ID and key generation, LED and button handling, battery measurement, A/B OTA skeleton with health confirmation.
- **Done when:** [ ] OTA to a new image and automatic rollback on a deliberately failing image, verified on a board
- **Done so far:** the logic, in `fw-common`, host-tested without a board —
  the button's thresholds (FW-009), the LED's precedence (FW-010), the OTA
  rollback deadline (FW-005), device identity (FW-008) and the battery
  conversion (FW-004).
  Identity is **derived from the chip's MAC, not generated**: the id reaches
  MQTT topics, the broker's per-device ACL and the certificate common name,
  so a device that came back with a new one after a reflash would be a
  stranger with no history and no permissions.
  The LED's precedence is a choice the spec does not make — a fault outranks
  pairing, because a faulty device cannot finish pairing and blue would
  leave somebody waiting.
  **Still needs a device:** flash, ADC and GPIO bindings, and the Done-when
  itself.

### P2-T05 — ESP-NOW link and pairing 🔄 (logic done; the radio is 👤)
- **Spec:** FW-020…022, PRO-040…041 · **Depends on:** P1-T05, P2-T03, P2-T04 · **Size:** L · 🤖
- **Do:** frame format, `micropb` Genome payloads, pairing window and key exchange, ACK/retry, RTC-memory backlog, coordinator rescan.
- **Done when:**
  - [x] unit tests for framing on host — `fw-common/tests/frame.rs`, mostly
    about frames that are *wrong*: truncated, oversized, unknown kind,
    unknown protocol version
  - [ ] pairing + encrypted traffic verified on boards (👤, needs two)
  - [x] unencrypted frames rejected outside pairing — `Mode::accepts`,
    mutation-checked; `Mode::Lost` is still a paired mode, so losing the
    coordinator does not make a stranger's frame acceptable
- **Deliberately deferred: `micropb`.** None of the Done-whens need it — the
  frame payload is bytes, and which encoder fills them is a decision for
  when a device first emits one (P2-T06). It is not free either way:
  `prost` (what `tendrix-genome` already uses) needs an allocator that a
  deep-sleeping Root would rather not have, and `micropb` needs the
  `.proto` files at build time from a repository the firmware consumes by
  tag — a build-script handshake through `tendrix-genome`, or vendoring
  shared files, which DEC-021 forbids. Either way it changes a shared crate
  and needs a new `core-` tag.

### P2-T06 — `fw-root` 🔄 (logic done; pins and the weighing test are 👤)
- **Spec:** FW-030…032, HW-002, HW-003, HW-008 · **Depends on:** P2-T05 · **Size:** M · 🤖 + 👤 calibration
- **Do:** probe power switching, median sampling, two-point calibration flow (air / water) via button + app later, VWC conversion.
- **Done when:** [ ] 👤 readings in a pot track a reference (weighing method) within ±3 VWC points over a wet–dry cycle
- **Progress (24 Dec):** `fw-common::root`, host-tested: the measuring sequence (the probe is off afterwards even when the ADC fails), adaptive reporting, and calibration by three quick presses, then a press in air and a press in water. **Open:** the medium curve is a straight line until the weighing test gives its numbers; measuring every 2 min is a guess until P2-T02 measures the current; battery voltage is not in `wire::telemetry` yet (FW-004, all battery nodes).

### P2-T07 — `fw-guard` 🔄 (logic done; the image needs a board)
- **Spec:** FW-040…042, HW-021…023 · **Depends on:** P2-T05 · **Size:** M · 🤖
- **Done when:** [ ] wet → hub receives `LeakReading{wet:true}` < 1 s after contact (measured); [ ] beeps with no coordinator present
- **Progress (22 Dec):** `fw-common::guard` decides what a Guard sends and when
  it beeps, host-tested. Open: the image itself and both boxes above.

### P2-T08 — `fw-leaf` 🔄 (conversions done; the image needs a board)
- **Spec:** HW-010, HW-011 · **Depends on:** P2-T05 · **Size:** S · 🤖
- **Done when:** [ ] SHT45 and VEML7700 readings delivered every 10 min
- **Progress (22 Dec):** `fw-common::climate` converts both sensors' raw values
  and `fw-common::wire` encodes the `ClimateReading`, host-tested. Open: the
  I2C drivers and the image.

### P2-T09 — `fw-stem` 🔄 (logic done; the image and the bench need a board)
- **Spec:** FW-050…058, HW-031…037, PRO-020…023 · **Depends on:** P2-T04 · **Size:** XL · 🤖 + 👤 bench
- **Do:** output driver with safe defaults, lease table, 20-min absolute cap, external watchdog kick from the supervisor task only, pump interlock, current-sense faults, PCNT flow counting, tank ADC, local Hold, MQTT/TLS client to Vein.
- **Done when:**
  - [x] Host-side unit tests for the lease table (renewal, expiry, replayed `seq`)
  - [ ] 👤 bench: unplug the hub mid-run → valve closes within the lease; firmware hang command → watchdog reset, outputs off < 2 s
- **Progress (27 Dec):** everything that needs no pin is in `fw-common` and
  host-tested. `lease` (26 tests): leases, the 20-minute cap, pump interlock,
  Hold, and when the watchdog may be fed. `stem` (11 tests): flow from meter
  pulses, tank level, and coil faults from the current. A flow average never
  spans a closing valve, which would have looked like a leak (SAF-022). The
  current limits are estimates until a real valve is measured. Open: the
  drivers, the MQTT client and the bench test.

### P2-T10 — `fw-radio` + hub radio driver 🔄 (hub's decoding done; the serial service and the radio need a board)
- **Spec:** FW-070…072, PRO-042 · **Depends on:** P2-T05, P1-T06 · **Size:** L · 🤖
- **Do:** ESP-NOW ↔ USB-serial COBS bridge; `hub-common::radio` republishes to Vein.
- **Done when:** [ ] Root and Guard telemetry appear on `dev/<id>/telemetry` on the hub
- **Progress (22 Dec):** Genome has `RadioFrame` (PRO-042 now says what its
  payload is: the node's `Telemetry`). `hub-common::radio` reassembles COBS
  frames from the serial stream, bounded at 512 bytes, and turns each into a
  publish on `dev/<id>/telemetry`. A payload in another device's name is
  dropped, so one device cannot keep a Guard's heartbeat alive (SAF-026);
  the node's bytes are passed on verbatim with the radio's RSSI appended, so
  a newer node's fields survive. 11 tests, mutation-checked. Open: the
  service that opens the port and publishes (it needs a serial crate past
  `cargo deny`), `fw-radio` itself, and a `core-` tag for the firmware to
  see `RadioFrame`.

### P2-T11 — Sprout Solo mode ⬜
- **Spec:** FW-059…063, DEC-012 · **Depends on:** P1-T04, P2-T09, P3-T07 · **Size:** XL · 🤖
- **Do:** run Cambium + Heartwood on the Stem, flash persistence of safety state and zones, cloud link to Canopy (EMQX mTLS), weather from `down/weather`, Terrarium scenario `solo-sprout`.
- **Done when:** [ ] memory within FW-063; [ ] bench: 7 days, 2 pots, tank, with a cloud outage day

### P2-T12 — Flow meter evaluation 👤 ⬜
- **Spec:** HW-053, SAF-025 · **Depends on:** — · **Size:** M · 👤
- **Candidates and the expected outcome are worked through in
  the private prototype-parts notes §5.** Short version:
  buy the YF-S201 as a control, plus the YF-S401 and the locally stocked P4310,
  and only consider a precision B.I.O-TECH FCH-m-POM (the one candidate whose
  published minimum is below 0.07 L/min) if flow checks on Sprout zones are a
  must-have — at €90–150 it breaks the Sprout kit cost target in spec 03 §3.8.
  Record **start-of-registration**, not the datasheet minimum: that is what
  `meter_min_lpm` must be set from.
- **Do:** test 2–3 candidate meters at 0.05, 0.1, 0.3, 1 L/min against a measuring cylinder.
- **Done when:** [ ] choice recorded as a decision; `meter_min_lpm` default updated

### P2-T13 — Prototype PCBs 👤 ⬜
- **Read first:** the private manufacturing notes — what to send a vendor,
  what it costs at 5 / 50 / 500 / 5,000, and the local-vs-import decision.
- **Decide before laying anything out:** whether the small-site product is a
  hub plus two Stems or two Solo Stems (P7-T10). It changes which boards
  exist, and the private market notes §2 make the argument.
- **Spec:** 03 · **Depends on:** P2-T06, P2-T07, P2-T09 · **Size:** XL · 👤 (EE, KiCad)
- **Do:** schematics and layouts for Root, Guard, Stem-2, Stem-6, Grove Hub carrier; 🤖 can review schematics against HW requirements and write bring-up test firmware.
- **Done when:** [ ] 10 of each board assembled and passing a bring-up test

### P2-T14 — BLE provisioning ⬜
- **Spec:** PRO-050…052, APP-003 · **Depends on:** P2-T04, P3-T04 · **Size:** L · 🤖
- **Do:** BLE GATT service on Stem (Solo) and hub (`bluer` on Linux); SPAKE2 session; Wi-Fi credentials + claim token; CSR enrolment.
- **Done when:** [ ] a test client (Python `bleak`) provisions a board and the hub end-to-end
