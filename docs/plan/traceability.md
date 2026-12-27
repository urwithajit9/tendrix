# Safety traceability

Every `SAF-` requirement (spec 09 §9.1) must map to at least one automated test
that fails without the behaviour. Update this table in the same change that
adds or modifies a safety test.

| Requirement | Test(s) | Status |
|---|---|---|
| SAF-001 No valve opens except through Heartwood | `vein::acl` model tests (`only_heartwood_may_command_a_stem`, `no_one_but_heartwood_may_write_any_device_cmd_topic`, `exactly_one_user_may_write_device_commands`, each enumerating `Service::all()` so a new service cannot be forgotten, with `the_service_list_is_complete` guarding that) **and** real-broker enforcement (`vein::enforcement::cambium_cannot_publish_a_valve_command`, `the_model_agrees_with_the_broker_on_every_case`, `pollen_cannot_publish_to_a_device_however_it_is_addressed` — the last writing its own MQTT packets, because no conformant client will encode the wildcard topic HUB-055 names, and gated on a control publish so a malformed packet cannot read as a refusal) | ✅ |
| HUB-027 A weather outlook older than six hours is unknown | `cambium_svc::commands::{a_stale_weather_outlook_is_treated_as_unknown, a_retained_outlook_does_not_become_fresh_by_being_redelivered, an_outlook_with_no_timestamp_is_not_used, an_outlook_from_the_future_is_not_used}` — aged by the `at` on the message, because `hub/weather` is retained and a restart would otherwise re-stamp a week-old forecast as current | ✅ |
| SAF-002 Finite duration ≤ max_run | `heartwood::tests::run_time_is_clamped_to_max_run`; invariants; across a hub restart: `heartwood-svc/tests/driver.rs::{starting_closes_every_output_it_drives, no_open_reaches_a_stem_before_it_confirms_the_startup_close}`, `devsim/tests/chaos.rs` (finding 56) | ✅ |
| SAF-003 Daily budget | `heartwood::tests::daily_budget_limits_and_resets_next_day`; invariants | ✅ |
| SAF-004 Max concurrent valves | `heartwood::tests::concurrent_valves_are_limited`; invariants | ✅ |
| SAF-005 Supply ordering | `heartwood::tests::opens_with_supply_first_and_closes_it_last`, `close_verification_waits_for_flow_to_stop`; invariants | ✅ |
| SAF-006 Outputs off on reset/power loss | HIL (P5-T02), Stem bench (P2-T09) | ⬜ |
| SAF-007 Stem leases and 20-min cap | `tendrix-firmware/fw-common/tests/lease.rs`; HIL | ✅ / ⬜ HIL |
| SAF-008 Stem hardware watchdog | HIL (P5-T02) | ⬜ |
| SAF-009 Engine watchdog | `heartwood::tests::silent_engine_closes_valves` | ✅ |
| SAF-010 Persistent safety state | `heartwood::tests::snapshot_restore_keeps_lockout_faults_and_budget`, `restore_closes_and_charges_valves_that_were_open`, `lost_state_starts_locked_out`; invariants with restarts; heartwood-svc file persistence (P1-T08) | ✅ library / ⬜ svc |
| SAF-020 Leak shut-off and lockout | `heartwood::tests::leak_closes_everything_and_locks_out_until_dry_and_reset`, `safety_close_shuts_supply_without_waiting`; `terrarium::injected_faults_are_caught` | ✅ |
| SAF-021 Lockout cleared only when dry + confirmed | same leak test; `hub-api::a_lockout_reset_requires_the_checklist` (the API refuses a reset without `checklist_confirmed`); `vein::acl::trowel_may_ask_cambium_and_nothing_else` (the CLI cannot write `hub/cmd` at all); `tendrix-app/test/screens_test.dart`: "cannot be cleared until every item is ticked" | ✅ |
| SAF-022 Unexpected flow | `heartwood::tests::unexpected_flow_shuts_supply_and_locks_out` | ✅ |
| SAF-023 Stuck valve via close verification | `heartwood::tests::stuck_valve_is_detected_by_close_verification`; `terrarium::injected_faults_are_caught` | ✅ |
| SAF-024 No flow latch | `heartwood::tests::no_flow_closes_valves_and_alarms` | ✅ |
| SAF-025 Flow thresholds scale with expected flow | `heartwood::tests::flow_thresholds_follow_expected_zone_flow`; `terrarium::healthy_gardens_raise_no_alarms` | ✅ |
| SAF-026 All Guards offline ⇒ reject opens | `heartwood::tests::one_live_guard_is_enough_but_none_blocks_watering`, `guards_have_a_start_grace_period`; invariants | ✅ |
| SAF-030 Pump needs fresh tank level | `heartwood::tests::pump_needs_fresh_tank_level_and_stops_when_low`, `stale_tank_reading_stops_the_pump` | ✅ |
| SAF-031 Fallback ≤ 50 % budget | `seed::decide::tests::fallback_never_exceeds_half_the_daily_budget`; `terrarium::fallback_never_exceeds_half_the_daily_budget`; `cambium::tests::stale_sensor_fallback_waters_and_notifies_once` | ✅ |
| SAF-032 Frost guard | `heartwood::tests::frost_guard_blocks_and_closes`, `frost_guard_needs_a_fresh_temperature`; invariants | ✅ |
| SAF-033 Same limits for remote commands | invariants (all sources treated equally); `devsim::a_water_now_through_the_api_opens_the_valve_within_a_second` — a REST water-now reaches the valve only via `hub/cambium/cmd` → Cambium → Heartwood, and the test asserts hub-api published nowhere else | ✅ |
