# Engineering notes

Cross-cutting lessons, kept separate from `DEVELOPMENT.md`. That file is a
**chronological record** of what each task found; these are **distilled
patterns** meant to be read before writing code, not after something breaks.

| Note | Read it before |
|---|---|
| [VERIFYING-BEFORE-CI.md](VERIFYING-BEFORE-CI.md) | Saying "it passes" and pushing |
| [CHECKS-THAT-CANNOT-FAIL.md](CHECKS-THAT-CANNOT-FAIL.md) | Writing a test that asserts an absence or a refusal |
| [MUTATION-CHECKING.md](MUTATION-CHECKING.md) | Interpreting a mutation that survived |
| [RETAINED-STATE-AND-TIME.md](RETAINED-STATE-AND-TIME.md) | Anything retained, cached, or tracked by a cursor |

## Where they came from

All four were written on 2026-10-25, out of the work that took Phase 3's hub
side from "the cloud half exists" to "a hub enrols, connects and uploads":

- **P3-T08** — Pollen, the hub↔Canopy MQTT link. `downlink`, `uplink`,
  `replay`, `session`, `tls`, `link`.
- **P3-T08b** — the two gaps P3-T08 left: `tendrix-pollen` as a *process*
  (six library modules and nothing that ran them, so `Downlink` had no caller
  outside its own tests), and `trowel enrol` (nothing wrote the credentials
  that process needs).
- **P3-T09** — the Canopy-side weather worker.
- A fix to **HUB-027** found while doing the above.

The themes are not specific to that work. Three of the four bugs that would
have reached a real garden were in state that outlived its context; most of
the defects found in the test suite were checks that could not fail; and four
CI failures in a row were environment mismatches rather than code.
