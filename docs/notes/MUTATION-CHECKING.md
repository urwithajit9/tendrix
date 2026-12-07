# What a surviving mutation is telling you

*The technique is simple — revert a behaviour and check that a test goes red.
Interpreting a **survivor** is where the value is, and it has three different
answers. From roughly sixty mutations run across Pollen, Rings, Vein and
Trowel in October 2026.*

---

## The method, as used here

```sh
cp crates/x/src/y.rs /tmp/y.orig.rs
# edit in the mutation
out=$(cargo test -q -p crate --test suite 2>&1)
cp /tmp/y.orig.rs crates/x/src/y.rs      # restore FIRST, always
printf '%s' "$out" | grep -q "FAILED" && echo caught || echo "** SURVIVED **"
```

Two practical notes paid for by mistakes:

- **Restore before reporting.** A run killed partway (OOM, timeout) leaves the
  mutation in the tree. It happened twice; `git diff` caught it.
- **Scope the mutation's test run.** One mutation made a `clone()` grow an
  O(n²) buffer and OOM'd the machine at replay scale. Run that one against a
  single cheap test instead.

---

## Three things a survivor means

### 1. The code is redundant — delete it

`Session::timer_fired` had a branch closing the session when PINGRESP timed
out. `mqtt-protocol-core` already raises `RequestClose` for that, and `drive`
already turns it into `Action::Close`. Removing the branch changed no test.

**The code went; the test stayed.** That is the right outcome: the test pins
the requirement, not my implementation of it.

Same again in `trowel::enrol::store`, which checked the command key was 64 hex
characters — `parse_canopy` already refuses that. Two definitions of a valid
`canopy.toml` can only drift, and the one that decides whether Pollen starts is
the other one.

### 2. The test is vacuous — fix the test

Most survivors. See [`CHECKS-THAT-CANNOT-FAIL.md`](CHECKS-THAT-CANNOT-FAIL.md).

The instructive one: a mutation survived **twice**. First pass showed
`poll(NOW).is_none()` could not tell an empty queue from a paced one. Fixed
that, and it survived again — revealing that the real failure mode was
*losing* readings rather than duplicating them, and nothing tested for loss.
`a_reading_crosses_the_wire_exactly_once` does now.

### 3. The API makes the bug unexpressible — leave it, and say so

`Uplink::poll` hands a message over and forgets it, so a message polled and
then refused is gone. The fix was not a test but a signature: `Session::publish`
returns `Result<_, NotReady>` instead of an empty `Vec`, because "nothing was
written" silently read as "sent" advances the Rings cursor over history that
never left.

Worth noting honestly: **the type change did not prevent the bug.** The driver
still polled first and asked second, and only a test caught it. A type makes a
mistake visible; it does not make the ordering right.

A related case: `Cache::absorb` has no `now` parameter, so it *cannot* restamp
a cached weather outlook with a fresh time — the HUB-027 bug is unexpressible
there by construction, not by vigilance.

---

## Two survivors that were neither

**Self-defeating mutations.** Making `absorb` fall back to the cached outlook
on an outage changed nothing, because the dedup check then rejected it as
unchanged. That is defence in depth working, not a gap — but it means the
mutation was badly chosen. A second mutation that bypassed both layers was
caught immediately.

**Unreachable defensive code.** `Link::ended` flushes the command queue. No
test reaches it: the hand-over at the top of each pass covers every path that
can be provoked, and a DISCONNECT in the same segment as a PUBLISH does not end
the pass early. It is **kept and labelled as unreached**, because the queues
survive on `self` and without it a command would go out on the *next*
connection — and a command with a sixty-second window delivered later is a
command lost with extra steps. The test that appeared to cover it says in its
doc comment that it does not.

---

## Where it is worth the time

Per CLAUDE.md, mutation checking is required for safety and decision logic. In
practice the highest yield has been:

- **anything that refuses** — signatures, ACLs, expiry, rate limits;
- **anything with a cursor or a cache** — the failure mode is a silent stall,
  not a wrong answer (see [`RETAINED-STATE-AND-TIME.md`](RETAINED-STATE-AND-TIME.md));
- **anything whose test asserts an absence.**

It is not worth it for pure data shuffling with an obvious oracle.
