# Tendrix development plan

The plan turns the [specification](../spec/README.md) into phases and tasks.
Each phase has its own file with numbered tasks that can be picked up one at a
time, by a person or by Claude.

## Phases

| Phase | File | Goal | Duration* | Weeks | Status |
|---|---|---|---|---|---|
| **P0** | [phase-0-core.md](phase-0-core.md) | Pure core logic + simulator | 1 sprint | — | ✅ done |
| **P1** | [phase-1-hub.md](phase-1-hub.md) | Grove Hub services running against simulated devices | 6 wk | 1–6 | ✅ done except P1-T16b (needs the target hardware) |
| **P2** | [phase-2-firmware.md](phase-2-firmware.md) | ESP32-C6 firmware on dev boards; Sprout Solo | 10 wk | 3–12 | 🔄 logic host-tested; boards needed |
| **P3** | [phase-3-cloud.md](phase-3-cloud.md) | Self-hosted Canopy + Pollen | 7 wk | 4–10 | 🔄 open: P3-T10, P3-T12 |
| **P4** | [phase-4-apps.md](phase-4-apps.md) | Tendrix app, Console, Home Assistant | 9 wk | 8–16 | 🔄 Console done; app screens built, not yet run on a phone |
| **P5** | [phase-5-integration-pilot.md](phase-5-integration-pilot.md) | Nursery HIL rig, prototypes, home pilot | 9 wk | 14–22 | 🔄 dashboard (P5-T06) only |
| **P6** | [phase-6-hardening-release.md](phase-6-hardening-release.md) | Security, reliability, release candidate | 6 wk | 20–26 | 🔄 P6-T07, P6-T09 done; P6-T03, P6-T08 open |
| **P7** | [phase-7-later.md](phase-7-later.md) | Plant Check, Terrace pilot, Matter, reports | — | after v1 | ⬜ |

**Site 1:** [site-1.md](site-1.md) — the first real site. Shelved on 9 Dec 2026 (no hardware before 25 Dec); work follows the phase order above.

**Landing page:** [landing-page.md](landing-page.md): plan and open questions; the mockup is in `site/`.

\* Elapsed time for a small team (2–4 engineers). Phases overlap; see the dependencies below.

## Dependencies

```
P0 ──► P1 ──────────────► P5 ──► P6
        │  └─► P3 ──► P4 ──┘
        └────► P2 ─────────┘
Key task links:
  P1-T04 (no_std core)      ──► P2-T11 (Solo mode)
  P1-T05 (Genome codegen)   ──► P2-T05, P3-T05
  P1-T10 (devsim)           ──► P3-T08, P4 (all app work runs against devsim)
  P3-T06 (REST API)         ──► P4-T02…
  P2-T09 (fw-stem)          ──► P5-T01 (Nursery rig)
```

## Milestones

| ID | Milestone | Target week | Proof |
|---|---|---|---|
| M1 | Hub stack runs end-to-end on a laptop with simulated devices | 5 | `make e2e` passes: leak → shut-off < 2 s |
| M2 | Real Root + Stem + Guard on dev boards talk to the hub | 10 | 7-day bench run, leases verified |
| M3 | Remote control through self-hosted Canopy | 10 | App/CLI "water now" via cloud, result < 5 s |
| M4 | App setup flow complete (F1, F5) | 16 | New user sets up a devsim site in ≤ 30 min |
| M5 | Nursery rig passes all HIL tests | 18 | Nightly HIL report green for 7 days |
| M6 | Pilot complete | 22 | Release acceptance pilot criteria (spec 10 §10.4) |
| M7 | v1 release candidate | 26 | All release gates green |

## Task conventions

* IDs: `P<phase>-T<nn>` (e.g. `P1-T08`). Never renumber; add new tasks at the end.
* **Size:** S ≤ 1 day · M 2–3 days · L ~1 week · XL ~2 weeks (one engineer).
* **Who:**
  * 🤖 **Claude-ready**: can be completed entirely in a development session with a shell (code, tests, docs).
  * 👤 **HUMAN**: needs physical hardware, accounts, purchases or decisions; Claude can prepare everything around it.
* Every task lists its spec requirement IDs and a **Done when** checklist. A task is
  done only when every box is ticked and CI is green.
* **Tests before implementation** (DEC-022). The **Done when** boxes are written
  as test outcomes on purpose: turn the task's spec requirements into failing
  tests first, then make them pass. A test is never adjusted to match what the
  code turned out to do.
* Status is tracked in the phase file: `⬜` todo, `🔄` in progress, `✅` done,
  `⏸` blocked (say why).

## Traceability

[`traceability.md`](traceability.md) maps every `SAF-` requirement to the test
that proves it. Update it in the same PR that adds or changes a safety test.
