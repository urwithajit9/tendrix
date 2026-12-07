# Why "green locally" is not green

*Written 2026-10-25, from four CI failures in one week of work on Pollen
(P3-T08, P3-T08b, P3-T09). Each one had the same shape: the code was
correct, my verification environment was not CI's, and the difference was
something I could have checked in under a minute before pushing.*

---

## The four

### 1. A build setting that fitted this machine and not the runner

`[profile.dev.package."*"] opt-level = 2` optimised **every** dependency —
roughly three hundred of them — to make unoptimised Ed25519 and argon2 stop
costing seventy-three seconds in one test. It worked here. On the CI runner it
exhausted memory and the `check` job was killed partway through `cargo test`,
after thirteen minutes, with no error text after `Compiling tendrix-hub`.

All of the speed came from six crypto crates. Naming them kept the 280×
speed-up and dropped the cost. `debug = false` stayed on `"*"` because, unlike
`opt-level`, omitting debug info costs nothing at compile time — that part is
what took `target/` from 12.7 GB to 2.1 GB.

**The asymmetry:** this machine has more RAM than a GitHub runner, and I had
just fixed the identical symptom locally by giving the build more headroom.

### 2. A timeout that bounded a compile instead of a connection

The HUB-050 check was `timeout 90 cargo run --example connect`. Fine on a
machine that has built the workspace. The `canopy-check` job is the only one
that starts containers and was, until then, the only one that compiled nothing
— so it had **no `rust-toolchain` step and no cargo cache**. The ninety seconds
went on building rustls, tokio and sqlx from scratch.

`cargo run -q` prints nothing until something goes wrong, so the kill produced
no output at all and the failure read as *"the hub could not reach the
broker"* with an empty note underneath.

Fixed in both places, because the cause was in both: the script builds first
and then runs a binary, and the job gained a toolchain, a cache and a named
build step so a compile error reads as a compile error.

**The asymmetry:** a warm `target/`. One `grep` of the workflow file would have
shown the job had no toolchain.

### 3. `cmd | grep -q` under `set -o pipefail`

See [`CHECKS-THAT-CANNOT-FAIL.md`](CHECKS-THAT-CANNOT-FAIL.md) — it belongs
there as well, because it did not merely fail, it **inverted two security
checks**. The environment half: whether it happens depends on whether the
producer still has data to write when `grep` exits, so a short log passes and a
long one fails. Local logs are short.

### 4. Billing, which looked exactly like a code failure

Every job red, including `deny` (compiles almost nothing) and `genome` (runs
`buf lint`). The annotation said the jobs were never started: *"recent account
payments have failed or your spending limit needs to be increased"*.

Worth recording because the **shape** is diagnostic. A code or dependency fault
cannot fail a job that compiles nothing. Before chasing it I had ruled out,
with evidence rather than inspection: lock file (`cargo metadata --locked`),
MSRV (max `rust_version` in the tree), warnings-as-errors, `SQLX_OFFLINE`,
workspace membership, and — the decisive one — a **fresh `git clone` built with
CI's exact flags**.

---

## The check that would have caught all four

Before calling something verified, answer both halves:

> **What does CI have that I don't, and what do I have that CI doesn't?**

For this repo, concretely:

| | CI | This machine |
|---|---|---|
| `target/` | cold unless the job has `Swatinem/rust-cache` | warm |
| Toolchain | only if the job declares one — **check the job, not the workflow** | always |
| Toolchain version | today's `stable`, so it changes under an unchanged tree (finding 54: a new Cargo moved `target/` paths) | whatever `rustup` last installed |
| Memory | a GitHub runner's | more |
| `RUSTFLAGS` | `-D warnings`, globally, **including dependencies** | unset |
| `SQLX_OFFLINE` | `true` — a stale `.sqlx` fails | unset, a real PG is reachable |
| Log sizes | larger, which changes `pipefail` races | small |
| Working tree | exactly what is committed | whatever is on disk |

And the two commands that answer most of it:

```sh
# Does a clean checkout build the way CI builds it?
git clone . /tmp/clean && cd /tmp/clean \
  && SQLX_OFFLINE=true RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets

# Which steps does the failing job actually run?
awk '/^  <job-name>:/,/^  [a-z-]+:$/' .github/workflows/ci.yml
```

---

## Two smaller habits, learned the hard way

- **`cargo fmt --all --check` goes last, after every edit.** Twice in one week
  I formatted, then edited a file with a script, then pushed. Chaining it ahead
  of a long command (`cargo fmt --all --check && ./scripts/...`) catches it
  before the fifteen-minute run rather than after.
- **Verify after `cargo clean -p <crate>`** when the thing being verified is a
  build or a script that builds. A green run proves an already-built binary
  works, which is not what was being claimed.
