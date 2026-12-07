# Checks that cannot fail

*A catalogue, kept because this is the single most common defect found in
Tendrix's own test suite — more common than bugs in the code under test.
DEVELOPMENT.md findings 44, 46 and 47 are earlier instances; everything below
was found between 2026-10-16 and 2026-10-25.*

> **A check that can pass while its subject never happened is not a check.**

---

## The one that mattered most

```sh
if "${COMPOSE[@]}" logs canopy-api 2>&1 | grep -qF "$PASSWORD"; then
    no "the password is not in canopy-api's log (SEC-008)"
else
    ok "the password is not in canopy-api's log (SEC-008)"
fi
```

`grep -q` exits the instant it matches. The producer is then killed by SIGPIPE,
`set -o pipefail` makes the pipeline's status 141, and the `else` runs.

**If the password is in the log and anything follows it, this reports that the
password is not in the log.** The more output after the secret, the likelier.
Demonstrated against a two-million-line fixture before fixing it.

The replacement captures the output and searches it with a **here-string**. A
pipe will not do even from `printf` — the first fix piped the captured text
into `grep -q` and reproduced the bug exactly, because the shape was unchanged.

```sh
contains() {            # contains <needle> <command...>
    local needle="$1"; shift
    local out; out="$("$@" 2>&1)" || true
    grep -qF -- "$needle" <<<"$out"
}
```

Both SEC-008 checks were **also** bare absence checks with no positive control
— true of an empty log, of a log the script cannot read, and of a container
that never started. Each is now gated on something that must be present (the
address just registered), so "nothing found" reports *could not be searched*
rather than a pass.

---

## The catalogue

| The check | Why it could not fail | The fix |
|---|---|---|
| `poll(NOW).is_none()` after a batch went out | The **pacer** answers `None` at the same instant whether or not a second batch is queued | Poll at `NOW + 20`, past the gap |
| "a broker signed by another authority is refused", passing `device.crt` as the root | `device.crt` is the leaf **plus its chain**, so it handed the test a genuine trust anchor and the connection correctly succeeded | A separate CA from `openssl req -x509` |
| `--expect-failure` on the connect example | Any failure counted, including a mistyped path | Report the **stage** reached (`config`/`tcp`/`tls`/`session`) and require the right one |
| "the backfill queue stays empty" | Counted **after** a drain had emptied it | Count before draining |
| `weather_outlook_survives` (proptest) | `survives::<S, W>` needs `From<S> for W` — the very impl that dropped the timestamp | Round-trip the **wire** message, where `at` is real |
| "a truncated PEM block is refused" (`is_err()`) | Deleting the unterminated check also failed that input, with a different error | Assert `Err(TlsError::Unterminated)` specifically |
| "Pollen cannot publish to `dev/+/cmd`" | No conformant MQTT client will *encode* that topic, so nothing reached the broker | Hand-roll the packet — **and** gate on a control publish that must succeed |
| "a refused certificate ends the connection" | The fake broker hung up anyway, so a link that merely recorded the refusal still passed | Hold the socket open for thirty seconds; the link has one second to leave |

---

## The patterns behind them

1. **An absence check needs a presence gate.** "X is not there" is true of an
   empty universe. Pair it with something that must be there, and report the
   gate's failure as its own result. `canopy-smoke-test.sh` does this twice —
   `CONFINEMENT_IS_TESTABLE` for the site boundary, and the control publish
   before every HUB-055 refusal.

2. **A negative test must fail for the stated reason.** `is_err()` and
   "non-zero exit" are usually too coarse. Assert the specific error, or make
   the subject report how far it got.

3. **Beware a second mechanism that answers the same way.** The pacer and an
   empty queue both say `None`; a bad path and a refused certificate both
   "fail". When two causes share an answer, the test is measuring neither.

4. **A test that needs the thing it is testing cannot test it.** The proptest
   helper required the conversion whose bug was the subject.

5. **Derive the expected value from the requirement, never from the code.**
   Three attempts were needed on the domain-separator test for this reason.

6. **Mutation checking is what finds all of the above.** Revert the behaviour;
   if nothing goes red, the test was decoration. See
   [`MUTATION-CHECKING.md`](MUTATION-CHECKING.md).

---

## Where this is already enforced

- `crates/hub-common/src/paths.rs` — `every_stateful_service_declares_what_it_writes`
  exists so that the check comparing declared writes to the units cannot pass
  by having nothing to compare.
- `crates/vein/tests/enforcement.rs` — the ACL model is cross-checked against a
  real Mosquitto, because a model that drifts is a model that proves nothing.
- `scripts/canopy-smoke-test.sh` — the mosquitto, PostgreSQL and Open-Meteo
  dependencies **fail with an instruction rather than skipping**.
