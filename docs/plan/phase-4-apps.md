# Phase 4 — Tendrix app, Console and Home Assistant

**Goal:** a person can set up and run a Tendrix site entirely from the app;
the Console covers history and administration.

**Duration:** ~9 weeks (weeks 8–16). **Milestone:** M4.
All app work runs against devsim + local Canopy until real devices exist.

**Exit criteria**
- [ ] Flows F1 (Garden setup) and F5 (Sprout setup) complete against devsim; 3 test users finish F1 in ≤ 30 min without help
- [ ] All `M` APP requirements implemented and tested
- [ ] Lockout flow (F4) tested end-to-end with a devsim leak

---

### P4-T01 — `seed-flutter` and `seed-wasm` bindings ✅
- **Spec:** 08 §8.1–8.2 · **Depends on:** P1-T01, P1-T05 · **Size:** L · 🤖
- **Do:** in `tendrix-app/rust/`: a `flutter_rust_bridge` crate exposing zone validation, rule preview (run `decide_watering` over a history slice), Genome decode; in `tendrix-console/wasm/`: a `wasm-bindgen` crate with the same API. Both depend on `tendrix-seed` via git tag (DEC-021).
- **Done when:** [x] identical results from Rust, Dart and JS for a shared fixture set
- **Progress (9 Dec):** `tendrix-app/rust` (seed-flutter) and `tendrix-console/wasm` (seed-wasm) expose the same three calls, `validate_zones`, `preview_rules` and `decode_genome`, over Seed, Cambium and Genome at `core-v0.1.0`; validation is `Cambium::new`, so they refuse exactly what the hub refuses. 25 shared fixtures give identical results from Rust in both crates and from JS against the built wasm (`node --test`). Open: the Dart leg, which needs Flutter, `flutter_rust_bridge_codegen` and the P4-T02 project. `api.rs` and `fixtures.json` are duplicated across the two repos (`shortcut:`). Notification is not decodable, because it has no Seed type.
- **Progress (13 Dec):** both repositories have a CI workflow that tests the crate and checks `api.rs` and `fixtures.json` against `shared.sha256`, the same file in both, so the copies cannot drift. Both ran green once the repository was public (22 Dec).
- **Progress (27 Dec):** the Dart leg: `flutter_rust_bridge` 2.13.0 bindings in `lib/src/rust`, and all 25 shared cases pass from Dart (`test/seed_test.dart`). No screen calls them yet. The first that does also has to add the library to the Android and iOS builds.

### P4-T02 — App skeleton and auth 🔄
- **Spec:** APP-001, PRD-026 · **Depends on:** P3-T03 · **Size:** M · 🤖
- **Do:** Flutter project in repository `tendrix-app`, Riverpod, go_router, API client generated from OpenAPI, secure token storage, ARB strings.
- **Done when:** [x] register/login/logout against local Canopy; [x] widget tests
- **Progress (13 Dec):** built on Flutter 3.50.3: sign-in, register, session kept in secure storage, site list. 20 tests pass, and one more drives a real `canopy-api`. The API client is written by hand: five calls do not need a generator. Open: it has not run on a phone, because there is no Android SDK here (👤).

### P4-T03 — Provisioning flow ⬜
- **Spec:** APP-002…004, PRO-050…052 · **Depends on:** P2-T14, P4-T02 · **Size:** L · 🤖 + 👤 device test
- **Done when:** [ ] 👤 provisions a real dev-board Stem and a Pi hub; [ ] error states (wrong Wi-Fi password, expired claim) handled

### P4-T04 — Home and zone detail ✅
- **Spec:** APP-006, APP-007, APP-021, APP-024 · **Depends on:** P4-T02 · **Size:** L · 🤖
- **Done when:** [x] charts with target band; [x] Water now shows the real Heartwood result, including rejections in plain language
- **Needs from Canopy first (14 Dec):** [x] live zone and safety state in `GET /sites/{id}` (DEVELOPMENT.md finding 61); [x] the real result of a command: Heartwood or Cambium answers on `hub/outcome`, and `done` means it was carried out (APP-021); [x] the zone's sensors in the API: `sensor_ids` on `wire::Zone`.

### P4-T05 — Zone wizard 🔄
- **Spec:** APP-005 · **Depends on:** P4-T04 · **Size:** L · 🤖
- **Done when:** [x] Almanac search; [x] 30 s test run with flow check (through the readings API; threshold as in `trowel flow-test`)
- **Progress (27 Dec):** plant search, sensor, valve, test run, mode (default Ask). It says "no flow meter" rather than "no water" when nothing reported. Open: the emitter count (no field for it in the API), and a try on real plumbing (👤).

### P4-T06 — Alerts inbox, Ask approvals, lockout screen 🔄
- **Spec:** APP-008, APP-009, APP-022, SAF-021 · **Depends on:** P4-T04, P3-T10 · **Size:** L · 🤖
- **Done when:** [x] lockout cannot be cleared until every checklist item is ticked; [ ] push opens the right screen
- **Progress (27 Dec):** built. The checklist depends on the alarm, and a new alarm empties it. Approve is offered for zones that wait now, not for old notifications. Open: push (APP-022), which needs the Firebase and Apple keys (👤).

### P4-T07 — Devices, settings, tank, members 🔄
- **Spec:** APP-010…012, PRD-022 · **Depends on:** P4-T04 · **Size:** L · 🤖
- **Progress (27 Dec):** devices with battery and signal in words, tank with days left, hold and resume, Away, members and guests. Open, because no API exists for them yet: identify and remove a device, quiet hours (they are in the hub's own file), units, and a refill confirmation. P7-T13 (a notification time per person) is not started.

### P4-T08 — Local-first connectivity 🔄
- **Spec:** APP-020, HUB-060…063 · **Depends on:** P1-T12, P4-T04 · **Size:** M · 🤖
- **Done when:** [x] with the internet cut, the app on the home network still controls the hub
- **Progress (27 Dec):** the app asks the hub first and Canopy otherwise. It accepts only the certificate whose fingerprint was compared at pairing. A command the hub may have received is never sent again through Canopy. Tested against a real hub from `make dev` with no Canopy (`test/live_hub_test.dart`); that found finding 65. Open: finding the hub by mDNS and a run on a phone (👤); until then its address is typed in. Offline, the chart shows readings but no watering bars, since the hub sends events as protobuf.

### P4-T09 — Accessibility and polish 🔄
- **Spec:** APP-023, APP-024 · **Depends on:** P4-T04…T07 · **Size:** M · 🤖
- **Done when:** [ ] screen-reader pass on both platforms; [x] 200 % text scaling without clipping
- **Progress (27 Dec):** every screen of a site is tested at 200 % on a 320×568 phone, top to bottom, for overflow, labels, tap size and contrast. Open: a person with TalkBack and VoiceOver (👤).

### P4-T10 — Tendrix Console (repository `tendrix-console`) ✅
- **Spec:** APP-040…044 · **Depends on:** P3-T06, P4-T01 · **Size:** XL · 🤖
- **Done when:** [x] overview, history explorer with CSV export, members; [x] Playwright tests
- **Progress (8 Dec):** overview, history with CSV export, and members (list, invite with an optional end date, remove) are built, with 40 unit tests and one Playwright flow. Canopy gained `GET /sites/{id}/members` and `DELETE /sites/{id}/members/{account}` for this (spec 07 §7.4, owner only; the last owner cannot be removed). Open: the Playwright box, which needs a run against a live Canopy.
- **Progress (9 Dec):** APP-041 / HUB-023 — a zone created or edited in Canopy is sent to the hub as a `set_zone_config` command (a deleted one is sent in Watch mode, since the hub has no delete command and Watch never opens a valve), and Cambium applies it while running (`Cambium::set_zone_config`) instead of only after a restart. A config Cambium would refuse is not stored, so a bad edit cannot stop Cambium starting. Known gap, marked `shortcut:` in `canopy-api/src/sites.rs`: an edit made while the hub is offline is lost until the retained `down/config` of spec 06 §6.7 exists. Playwright box: `tests/console.live.e2e.ts` runs the console against a real Canopy from `make canopy-dev` (`CANOPY_URL=http://localhost:8080 npx playwright test`; skipped when unset). It verifies two accounts through the link in canopy-api's log, creates a site, then drives sign-in, overview, history CSV export, invite, member list, removal and sign-out, backing off when the auth rate limit answers 429. The live CSV step covers an empty site (header only); real rows are covered by the mocked flow.
- **Progress (24 Dec):** APP-041 zone editor: name, plant, mode and the three times, with a preview of the last 7 days through `seed-wasm`, saved settings next to edited ones. Known limits: `ZonePatch` cannot change windows, rain skip or heat boost; Canopy reports every site as UTC+0, so the preview's days start at midnight UTC. Open in the Console: APP-043.
- **Progress (26 Dec):** APP-043 plant profile editor, and the path that makes it count: `GET`/`POST /sites/{id}/profiles` in Canopy, a `set_profile` command, and Cambium deciding with the site's own profile, restarts included. Found on the way: `canopy-workers` could not encode `set_zone_config`, so no zone created or edited in Canopy (9 Dec) had ever reached a hub; fixed, with `canopy-workers/tests/downlink.rs` tying what `canopy-api` stores to what the hub decodes. Known limits: an edit made while the hub is offline is lost, as for zones; the editor changes a plant for the whole site and cannot add a second version of it; the app still reads the plain Almanac.
- **Progress (27 Dec):** the zone editor also changes the watering windows, outdoor, rain skip and heat boost. Canopy reports each site's real UTC offset. An edit made while the hub is offline reaches it when it returns (DEC-031). The app uses the site's own profiles.

### P4-T11 — Home Assistant integration (repository `tendrix-ha`) 🔄
- **Spec:** APP-060…062, PRD-023 · **Depends on:** P1-T12 · **Size:** M · 🤖
- **Done when:** [x] entities appear in a test HA instance (`pytest-homeassistant-custom-component`); [ ] HACS-ready repo layout
- **Progress (9 Dec):** 35 tests pass, loading the integration into a test HA and reading moisture, leak and lockout entity states. The layout (`hacs.json`, one integration under `custom_components/`, every manifest key HACS requires) is in place; `.github/workflows/validate.yml` runs HACS's validator and hassfest, and the second box is ticked on its first green run. Brand icons (`home-assistant/brands`) and the GitHub repo description and topics are 👤.
- **Progress (11 Dec):** merged. hassfest and the tests run in CI on every push. The HACS validator refuses private repositories, so its job is skipped (`if: !github.event.repository.private`) and the HACS-ready box stays open until the repository is public (👤).

### P4-T12 — Usability test 👤 ⬜
- **Depends on:** P4-T03…T07 · **Size:** M · 👤 3–5 people
- **Done when:** [ ] findings logged; top issues fixed
