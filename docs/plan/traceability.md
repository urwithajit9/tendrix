# Safety traceability

Every `SAF-` requirement (spec 09 §9.1) must map to at least one automated test
that fails without the behaviour. Update this table in the same change that
adds or modifies a safety test.

| Requirement | Test(s) | Status |
|---|---|---|
| SAF-001 No valve opens except through Heartwood | Vein ACL tests (P1-T07) | ⬜ |
| SAF-002 Finite duration ≤ max_run | `heartwood::tests::run_time_is_clamped_to_max_run`; invariants | ✅ |
| SAF-003 Daily budget | `heartwood::tests::daily_budget_limits_and_resets_next_day`; invariants | ✅ |
| SAF-004 Max concurrent valves | `heartwood::tests::concurrent_valves_are_limited`; invariants | ✅ |
| SAF-005 Supply ordering | `heartwood::tests::opens_with_supply_first_and_closes_it_last`, `close_verification_waits_for_flow_to_stop`; invariants | ✅ |
| SAF-006 Outputs off on reset/power loss | HIL (P5-T02), Stem bench (P2-T09) | ⬜ |
| SAF-007 Stem leases and 20-min cap | `fw-stem` lease unit tests (P2-T09); HIL | ⬜ |
| SAF-008 Stem hardware watchdog | HIL (P5-T02) | ⬜ |
| SAF-009 Engine watchdog | `heartwood::tests::silent_engine_closes_valves` | ✅ |
| SAF-010 Persistent safety state | heartwood-svc restart tests (P1-T08); invariants with restarts (P1-T03) | ⬜ |
| SAF-020 Leak shut-off and lockout | `heartwood::tests::leak_closes_everything_and_locks_out_until_dry_and_reset`, `safety_close_shuts_supply_without_waiting`; `terrarium::injected_faults_are_caught` | ✅ |
| SAF-021 Lockout cleared only when dry + confirmed | same leak test; app checklist test (P4-T06) | ✅ / ⬜ app |
| SAF-022 Unexpected flow | `heartwood::tests::unexpected_flow_shuts_supply_and_locks_out` | ✅ |
| SAF-023 Stuck valve via close verification | `heartwood::tests::stuck_valve_is_detected_by_close_verification`; `terrarium::injected_faults_are_caught` | ✅ |
| SAF-024 No flow latch | `heartwood::tests::no_flow_closes_valves_and_alarms` | ✅ |
| SAF-025 Flow thresholds scale with expected flow | `heartwood::tests::flow_thresholds_follow_expected_zone_flow`; `terrarium::healthy_gardens_raise_no_alarms` | ✅ |
| SAF-026 All Guards offline ⇒ reject opens | P1-T03 tests | ⬜ |
| SAF-030 Pump needs fresh tank level | `heartwood::tests::pump_needs_fresh_tank_level_and_stops_when_low`, `stale_tank_reading_stops_the_pump` | ✅ |
| SAF-031 Fallback ≤ 50 % budget | `seed::decide::tests::fallback_never_exceeds_half_the_daily_budget`; `terrarium::fallback_never_exceeds_half_the_daily_budget`; `cambium::tests::stale_sensor_fallback_waters_and_notifies_once` | ✅ |
| SAF-032 Frost guard | `heartwood::tests::frost_guard_blocks_and_closes` | ✅ |
| SAF-033 Same limits for remote commands | invariants (all sources treated equally); API e2e (P1-T15) | ✅ / ⬜ e2e |
