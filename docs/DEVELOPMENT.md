# Development notes

## Sprint 0 — core logic (done)

Built the hardware-independent core so that it can be verified before any
device exists: Seed, Heartwood, Cambium, Terrarium, and the draft Genome
contracts. 43 tests pass; clippy is clean with `-D warnings`.

### Findings from simulation and testing

These changed the design and should flow into the spec and the hardware
choices:

1. **Home drip zones run very low flows.** Pots with 1–2 L/h emitters give
   zone flows of 0.07–0.3 L/min. Fixed alarm thresholds (0.1 / 0.3 L/min)
   produced false "no flow" alarms and missed a stuck valve. Heartwood now
   scales thresholds from each zone's **expected flow** (set at install from
   the emitter count) and skips checks the meter can't resolve.
   → **Hardware impact:** the common YF-S201-type meter starts at ~1 L/min,
   too coarse for home zones. The spec needs a low-flow meter
   (≈0.03–2 L/min) for Sprout/Garden, or flow checks must be marked
   unavailable for those zones.
2. **A master valve hides a stuck zone valve.** If the master closes at the same
   instant as the zone valve, a valve that sticks open is never noticed.
   Heartwood now does **close verification**: after a normal close the master
   stays open ≤ 60 s to confirm flow stops. The Terrarium stuck-valve fault is
   now caught on its first run.
3. **A leak during that verification window left the supply on.** Found by the
   randomized invariant test; fixed (every lockout forces the supply off).
4. **Retrying a dry line causes alarm storms.** A no-flow alarm now latches
   the valve as faulted until the person confirms the fix (`ResetLockout`).
5. **Never water blind.** Without a fresh sensor reading a zone holds and
   notifies. In the 36-hour dropout scenario basil stayed within range, but a
   longer outage in a heatwave would not. **Open decision:** add a
   conservative fallback schedule for zones with stale sensors (Auto mode only).
6. **Leaks only show when water runs.** The burst fitting on day 2 was only
   detected on day 4, the next time that line ran. Detection is fast
   (minutes) once water flows, and spilled 1.5 L vs 22.5 L for the timer.

### Known simplifications

* Daily budgets are charged to the day a run started (a run across midnight
  counts toward the earlier day).
* Terrarium uses a perfect weather forecast and a single-layer soil model.
* One global "person" model: routine check every 3 days at 18:00, alert
  response in 4 h (leaks) and 12 h (tank).

## Next steps

| # | Work | Depends on |
|---|---|---|
| 1 | **Vein + Pollen skeleton:** hub binary wiring Cambium and Heartwood over local MQTT (`rumqttd`), with Heartwood as a separate process and a systemd watchdog | crates.io access |
| 2 | Genome codegen (`prost` for hub, `micropb` for firmware); replace hand-written `seed::msg` | 1 |
| 3 | **Rings:** SQLite time-series storage and downsampling | 1 |
| 4 | **fw-root / fw-stem** on ESP32-C6 dev boards (`esp-hal` + Embassy): soil reading, valve driver, sleep-current measurement | dev boards |
| 5 | Nursery rig: one real valve, flow meter, and soil probe in a tray, driven from Python tests | 4 |
| 6 | Stale-sensor fallback schedule (finding 5) | product decision |
| 7 | Add serde + proptest; port invariant tests to proptest shrinking | crates.io access |
