# Development notes

> The cross-cutting lessons from these findings are distilled in
> [`docs/notes/`](notes/README.md) — verification gaps, checks that cannot
> fail, reading a surviving mutation, and retained state and time. This file
> stays chronological; those are meant to be read before writing code.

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
   longer outage in a heatwave would not. **Decided (DEC-011):** a
   capped fallback schedule for zones with stale sensors (Auto mode only), task P1-T02.
6. **Leaks only show when water runs.** The burst fitting on day 2 was only
   detected on day 4, the next time that line ran. Detection is fast
   (minutes) once water flows, and spilled 1.5 L vs 22.5 L for the timer.

7. **Restarts must remember wet leak sensors.** (P1-T03, found by the
   randomized invariant test with injected restarts.) Restoring only the
   lockout let a person clear it right after a restart while a sensor was still
   wet. The snapshot now carries wet sensors.
8. **After a restart the frost guard was blind.** (P1-T03, same test.) With no
   air temperature yet, watering was allowed. With the frost guard on, an
   unknown or > 1 h old temperature now blocks new watering (not an alarm).
9. **A stale-sensor fallback that waits is not enough, and one that waters
   costs a little.** (P1-T02.) A 72 h outage right after a heat-boost cycle
   was harmless either way; 96–144 h outages left basil too dry for 17–60 h
   without the fallback, 0 h with it, at 1–3 L of extra drainage.

10. **Wrong forecasts can starve plants.** (P1-T14, `forecast-wrong`.) Six
    days of rain forecasts that never came, across a heatwave, left zones
    79 h too dry: rain skip kept postponing until the critical level. Rain
    skip is now bounded to 3 VWC points below the low end (DEC-020): 0.1 h.
11. **Stem leases work as designed in simulation.** (P1-T14.) A hub crash
    mid-run or a Stem dropping off the network leaves an output on for at
    most the 90 s lease (plus one 60 s simulation step).

12. **A `&'static str` cannot be deserialized.** (P1-T01.) `PlantProfile` stored
    its `key` and `name` as `&'static str`, which is free for the 11 built-in
    profiles but makes the type impossible to read back from JSON — and PRD-016
    plus spec 07 §7.3 both require user-edited profiles stored per site. Now
    `Cow<'static, str>`: the built-in table still borrows in a `const`, and a
    profile from the database owns its strings. Worth remembering for any other
    type that looks like a compile-time constant but is also a data record.
13. **Typed ids need `#[serde(transparent)]` to survive as map keys.** (P1-T01.)
    `Config.expected_lpm` is a `BTreeMap<ValveId, f32>`, and JSON object keys are
    strings. With the default newtype representation the map does not round-trip;
    `transparent` makes `ValveId` serialize as a bare number and the map works.
    This matters more than it looks: SAF-025 scales every flow threshold from
    that map, so losing the keys would quietly disable stuck-valve and no-flow
    detection instead of failing loudly.
14. **A cfg-gated test file reports success when its feature is off.** (P1-T01.)
    `#![cfg(feature = "serde")]` at the top of a test file compiles to an empty
    test binary when the feature is absent — `cargo test` prints "0 passed" and
    exits 0. The round-trip tests were invisible until CI gained an explicit
    `--all-features` job. Any test behind a non-default feature needs a job that
    turns the feature on, or it proves nothing (DEC-022).
15. **Proptest cannot shrink a collection below its minimum length.** (P1-T01.)
    The first strategy generated `50..400` steps, so the deliberately injected
    bug (an off-by-one in the `max_concurrent` check) was reported with the three
    relevant opens followed by 47 irrelevant `Tick`s. Lowering the minimum to 1
    shrank the same failure to exactly three `Open` operations. Breadth is the
    PRNG sweep's job; the property test's job is the smallest reproduction.

16. **Wire ids are wider than domain ids, and that is a safety boundary.**
    (P1-T05.) Genome carries ids as `uint32`; `ZoneId`, `ValveId` and `SensorId`
    are `u16`. The tempting conversion is `value as u16`, which turns valve
    65_537 into valve 1 — a wrong valve opening, with every Heartwood guarantee
    intact and useless. Inbound conversion refuses anything that does not fit.
    The same applies to every enum: `UNSPECIFIED` is what an unset field decodes
    to, and an unknown number means the sender is newer, so both are errors
    rather than a default.
17. **Derived fields on the wire must be recomputed, not trusted.** (P1-T05.)
    `Alarm.locks_out` is sent so that a consumer which does not know every alarm
    variant can still tell a lockout from a warning. If the receiver *read* it,
    a sender could claim `locks_out: false` for a leak and talk the hub out of a
    lockout. It is written on the way out and ignored on the way in.

18. **The core has no static state at all, which is the useful half of the size
    answer.** (P1-T04.) Built for `riscv32imac-unknown-none-elf`, the three core
    crates report **0 bytes** of `.data` and `.bss`. Every byte of state is
    caller-owned, so the Sprout Solo RAM budget (FW-063, < 128 KB) is set by what
    the firmware allocates for its zones and buffers, not by the libraries. Code
    size for the same target:

    | Crate | `.text` (no features) | with `serde` |
    |---|---|---|
    | `tendrix-seed` | 4,830 B | 6,643 B |
    | `tendrix-heartwood` | 36,456 B | 36,773 B |
    | `tendrix-cambium` | 8,258 B | 8,258 B |
    | **Total** | **49,544 B (48.4 KiB)** | **51,674 B (50.5 KiB)** |

    Measured with `llvm-size -t` over the release `.rlib`s, LTO disabled so the
    objects are real ELF rather than bitcode. This is an **upper bound**: nothing
    has been linked or dead-code-eliminated yet, and `serde` costs ~2 KiB before
    the linker discards the half of it a given firmware never calls. Against
    FW-063's 1.5 MB firmware budget, ~48 KiB of logic is not the constraint; the
    radio stack will be. The authoritative figure needs a linked image and belongs
    to P2-T11.

19. **A subscribe that returns before the broker confirms loses messages.**
    (P1-T06.) The first bus integration test failed about half the time. The
    instinct is to call it a flaky test and add a sleep; it was an API defect.
    `Bus::subscribe` returned as soon as the SUBSCRIBE packet was queued, so a
    publish could reach the broker first — and on a non-retained topic that
    message is gone, with nothing logged. Every hub service subscribes at startup
    and then expects to receive, so this would have hit all of them: Heartwood
    subscribing to `dev/+/telemetry` and missing a leak report while reporting
    itself healthy is the case that matters. `subscribe` now waits for the
    broker's `SubAck`, matched to its request in order. 25 consecutive runs pass;
    reverting the wait fails the regression test on its first round.
    **The general lesson:** a flaky integration test is a hypothesis about a race
    in the system, not a nuisance in the test.
20. **The default MQTT stack ships known TLS vulnerabilities.** (P1-T06.) The
    first `cargo deny` run after adding `rumqttc` and `rumqttd` failed:
    `rustls-webpki` carried RUSTSEC-2026-0098/0099/0104 (name-constraint bypasses
    and a reachable panic in CRL parsing) and `rustls-pemfile` is unmaintained.
    That is not incidental — SEC-002 requires mutual TLS and CLD-002's per-site
    EMQX ACLs key off certificate identity, so a name-constraint bypass is
    directly on the threat model. `hub-common` talks to the local broker on
    127.0.0.1 (HUB-030) and needs no TLS at all, so both crates are taken with
    `default-features = false` and the stack leaves the tree.
    **Carried forward:** DEC-008 chose `rumqttd` for Vein, which *does* need a
    TLS listener for Wi-Fi devices. That choice now has a security dimension
    beyond ACL support, and P1-T07 has to check which TLS stack the version it
    picks actually pulls in. Do not resolve this with an `ignore` in `deny.toml`.
21. **One crate asking for a feature turns it on for the whole workspace.**
    (P1-T06.) `hub-common` depends on `seed` and `heartwood` with
    `features = ["serde"]`, so Cargo's feature unification enables `serde` for
    every workspace build. `cargo test --workspace` and
    `cargo test --workspace --all-features` now report the same 142 tests, which
    is fine — but it means a workspace build no longer demonstrates that the core
    compiles *without* serde. That property is what the firmware depends on, and
    it is now guarded only by the standalone `--no-default-features` clippy step
    and the `no-std-riscv` job. Both are load-bearing; do not remove them
    because "the workspace already builds".

22. **AppArmor decides where the broker's files may live.** (P1-T07, found on
    the first real run.) Debian and Ubuntu confine `/usr/sbin/mosquitto`; the
    shipped profile grants read access to `/etc/mosquitto/*` (direct children
    only), `conf.d/**`, `certs/**` and `ca_certificates/**`, and exactly one
    writable file under `/var/lib/mosquitto`. Vein originally wrote its config to
    `/etc/tendrix/vein/`, following spec 05's layout, and Mosquitto answered
    "Unable to open config file" with nothing else to go on. The deployed paths
    are now flat names under `/etc/mosquitto/` — note *flat*, because `*` does
    not cross a separator, so a `tendrix/` subdirectory would be just as
    unreadable. A test pins the layout.
    The alternative, shipping an `/etc/apparmor.d/local/mosquitto` override, was
    rejected: it needs root on every machine and weakens a protection that should
    stay in place for the real service. The test fixture instead runs a *copy* of
    the binary, since AppArmor attaches profiles by executable path.
23. **`max_connections` is a per-listener option, and putting it in the wrong
    place opens a port you did not ask for.** (P1-T07.) With
    `per_listener_settings true`, listener options appearing before the first
    `listener` line configure the *default* listener — so Mosquitto also opened
    1883, collided with the system broker that `apt` had just enabled, and failed
    to start with "Address already in use". The symptom named a port that appears
    nowhere in the generated config. Global options (`max_queued_messages`,
    `max_inflight_messages`, persistence, logging) stay at the top; per-listener
    ones go inside each block.
24. **Reserving ephemeral ports one at a time hands back the same port.**
    (P1-T07.) The fixture bound a socket, read the port, closed it, and repeated
    — and the kernel offered the port it had just freed, so a broker's two
    listeners collided every single time. Reservations have to be held until the
    last one is chosen. Worth remembering for devsim and the e2e harness, which
    both need several ports.

25. **A history service is nearer the safety path than it looks.** (P1-T11.)
    Retention is not housekeeping: a hub that never prunes fills its disk, and a
    full disk stops Heartwood writing its safety state (HUB-012), so the next
    restart is a `StateLost` lockout that only a person can clear. The ordering
    rule follows from that — a raw reading is deleted only once its hour has an
    aggregate row, so a retention run that overtakes the aggregation job grows
    the disk instead of destroying history.
26. **The storage budget was never going to be the problem.** (P1-T11.) HUB-044
    allows 2 GB for a 20-zone year; the measured figure is **5.3 MiB**, nearly
    400× under, because raw rows live 7 days and the year is hourly summaries.
    A 30-day chart query is 1.2 ms against a 100 ms budget. Worth recording so
    nobody optimises this later under the impression it is tight — and worth
    remembering when Rings gains images or higher-rate sensors, since the
    headroom is real and available.

27. **Publish the action, then move the hardware.** (P1-T08, HUB-003.) The
    order is a requirement, not a detail. Reversed, a hub that died between the
    two would have opened a valve that no service and no person ever saw
    recorded. This way the worst case is a recorded action that did not happen,
    which Cambium reconciles from the next `SafetyState`. The same reasoning
    says the service drives the hardware even when the publish *fails*: refusing
    to close a valve because the broker is unhappy fails on the wrong side.
28. **A retry must reuse its sequence number.** (P1-T08, PRO-021.) The instinct
    when resending is to allocate a fresh `seq`, but the Stem ignores stale or
    replayed numbers specifically so a duplicate cannot act twice — so a retry
    with a new number is a *second command*, not a retry. Reusing it means the
    Stem applies whichever arrives first and drops the other, which is what
    retrying is supposed to mean.
29. **"Healthy" means acknowledging everything, including renewals.** (P1-T08.)
    A driver test modelled a healthy Stem by acking its first command only, and
    then failed because the service declared it unreachable. The service was
    right: HUB-007 counts any unacknowledged command, and a lease renewal is a
    command. The test was describing a Stem that answers once and then goes
    quiet, which is not a healthy Stem.

30. **Detecting a transition is fragile when something else observes the same
    clock.** (P1-T09, and the quiet-hours summary would never have been
    delivered without the test that caught it.) The queue released its summary
    on the edge from "quiet" to "not quiet", remembering the hour each call saw.
    But Cambium's tick delivers its own fresh notifications *before* polling the
    queue, and those calls recorded 07:00 on the way through — erasing the edge
    before anything looked for it. Every unit test passed, because they called
    the queue in isolation.
    The fix is smaller than the bug: release when it is **not quiet and
    something is held**. A question about the present state cannot be raced;
    a question about a change between two observations can.
31. **"One summary" is a statement about the wire.** (P1-T09, HUB-025.) Holding
    notifications correctly and then publishing them one by one at 07:00
    delivers exactly the burst of pushes quiet hours exist to prevent. Genome
    gained `Notification.Summary` so the held set travels as one message, and
    the test asserts on what was published rather than on the queue's return
    value.

33. **Two things must be true before a simulated world may step.** (P1-T10,
    finishing finding 32.) The harness now waits on conditions rather than
    timeouts, and it needs *both*:
    * every valve command has been applied, so the world is about to evolve
      under the states the hub asked for; **and**
    * nothing is still crossing the broker.
    The first alone is not enough, which took a while to see: a flow reading or
    an ack in flight changes no output, so a harness that stopped at "outputs
    match" returned before delivering them. Heartwood then saw a valve open
    with no flow and latched it as faulted (NoFlow), and a Stem that never
    answered (StemUnreachable) — both spurious, both invented by the harness.
    A third condition finished it: **no command may be left unacknowledged when
    the clock jumps.** Heartwood's ACK timeout is 3 s and the simulation steps
    in minutes, so anything outstanding across a step looks like a silent Stem.
    With all three, alarms went from a storm to zero.
    Results: watering went from 5 % of Terrarium's to **80 %**, with no
    lockouts, no faults, and **zero dry stress on every zone — exactly matching
    Terrarium**. The suite also got much faster: waiting on a real condition
    beats guessing with timeouts, 204 s down to seconds for the short tests.
34. **The remaining 20 % is not sampling, and the Done-when may be comparing
    the wrong thing.** (P1-T10, open.) Two of four zones water less than
    Terrarium (9.3 L against 14.7, 2.3 against 4.3) while the other two match.
    Ruled out by experiment: reporting cadence. Running devsim at the
    per-minute rate Terrarium feeds its rules engine, instead of PRD-001's ten
    minutes, produced **byte-identical** totals — so it is not stale readings.
    What is left is structural: over a broker, Cambium's decision reaches
    Heartwood a tick later than in process, and with `max_concurrent = 1` that
    changes which zone wins contention for a watering window.
    The uncomfortable part is that the hub's behaviour looks *better*, not
    worse: same plant health, 20 % less water, which is what PRD's goals ask
    for. A ±10 % match on water volume assumes an equivalence between in-process
    and distributed operation that does not hold once commands take a tick to
    land. **Whether to change the criterion is the owner's call, not a thing to
    quietly relax** — the test asserts plant health first, and still reports the
    volume ratio.
    **Resolved as DEC-024:** the criterion now measures the garden rather than
    the litres — per-zone dry stress and waterlogging no worse than Terrarium,
    no more water, no more drainage, no lockout, no latched faults, and a floor
    at 50 % so a collapse in watering cannot pass. 6 of 6 pass.

32. **An in-process simulator and a message-passing hub are not the same
    system, and the difference shows up as a safety lockout.** (P1-T10.)
    Terrarium calls Cambium and Heartwood directly, so a decision and its effect
    on the world happen in the same instant. Over a broker they do not: a valve
    command takes a round trip, and if the simulated world steps before the
    command lands, the world is still flowing when Heartwood believes everything
    is shut. Heartwood calls that `UnexpectedFlow` and locks out — close
    verification (DEC-017, SAF-022) working exactly as designed, on a situation
    the harness invented. Watering drops to about a tenth of Terrarium's.
    Three things worth keeping from this:
    * The harness must apply every pending command before stepping the world.
      Draining with `try_recv` after a bare `yield` is not enough; messages
      genuinely round-trip, so the drain has to wait for them.
    * The failure was invisible at first because nothing errored. The hub simply
      watered less, and only a comparison against Terrarium's own numbers showed
      it. That is the argument for the Done-when being a comparison rather than
      "it waters".
    * **For the real hub, not just the test:** close verification is sensitive
      to how fresh the flow reading is. FW-056 has the Stem reporting flow every
      5 s while an output is on, which is comfortably inside `flow_grace_s`, so
      this is not a product bug today — but it is worth a deliberate check on
      the Nursery rig (P5-T02), because a Stem that fell back to its 60 s idle
      rate while a valve was open would reproduce this for real.

35. **A topic that is subscribed but never read is invisible.** (P1-T12.)
    `cambium-svc` has listed `hub/cambium/cmd` in its subscriptions since
    P1-T09, and its `apply` has handled every `SiteCommand` since then — but
    nothing in the library turned the one into the other. The decode lived in
    `main.rs`, so `absorb` quietly dropped every command, and the only caller
    that would have noticed was a service that did not exist yet. hub-api is
    the first writer of that topic, and the e2e test failed to compile rather
    than failing at runtime, which is the lucky version of this. The fix is
    `service::command_from`, used by both the binary and the test, so the
    decode is in one place and has a test of its own.
    **General form:** a subscription list and the code that handles each topic
    are two separate statements of the same intent, and nothing checks they
    agree. Worth a test per service that walks its own `subscriptions()`.

36. **`Option<Extractor>` in axum 0.8 is a separate trait.** (P1-T12.) An
    extractor implementing `FromRequest` cannot be used as `Option<T>` in a
    handler; that needs `OptionalFromRequest` as well, and the failure is a
    `Handler` trait bound error that names neither. Worth knowing because the
    natural reading — "an optional body is just an optional extractor" — is
    wrong, and the error points at the route, not the extractor.

37. **What is on disk must not be what the client sends.** (P1-T12, SEC-002.)
    API tokens are stored as salted-domain SHA-256 hashes, never in the clear.
    The reason is `trowel bundle` (HUB-073): a support bundle is meant to be
    sent to someone, and a token file in it would hand over the garden. The
    test asserts the token *and a 12-character prefix of it* are absent from
    the file, because a test for the whole string would pass against a file
    that stored it in two halves.

38. **An OpenAPI document written beside the router is a document that is
    wrong.** (P1-T12, CLD-030.) The first version listed paths by hand and had
    already drifted by the time the handlers were finished. `utoipa-axum`
    registers the axum route and the documented path from the same
    `#[utoipa::path]` attribute, so they cannot disagree; the remaining
    freedom — a route registered on the router but not through `routes!` — is
    what `tests/openapi.rs` checks.

39. **Swapping one unmaintained crate out can bring another in.** (P1-T12.)
    Avoiding `rustls-pemfile` (finding 20) led to `utoipa-axum` 0.2, which
    depends on `paste` — also unmaintained (RUSTSEC-2024-0436). `utoipa-axum`
    0.3 uses the maintained `pastey` fork instead. `cargo deny` caught it at
    the point it was introduced, which is the whole argument for that job
    being a gate rather than a report.


40. **A load test that counts the wrong thing fails for the wrong reason.**
    (P1-T07's harness, found when CI went red during P1-T13.)
    `a_reconnect_storm_does_not_lose_acknowledged_messages` failed twice —
    2 of 200 in CI, 14 of 200 locally when two full suites ran at once — and
    passed otherwise. Three defects in the harness, all real, none of them
    Mosquitto:
    * It counted messages as "acknowledged" that had only been **queued**.
      `rumqttc::AsyncClient::publish().await` returns after
      `request_tx.send_async`, not on PUBACK (checked in its source), so the
      assertion's own wording was false. Dropping the client discards whatever
      is still in that queue.
    * The subscription was not **confirmed** before publishing started — the
      same mistake as finding 19, in a harness that never got that fix.
      `subscribe().await` also only queues.
    * It never disconnected or reconnected anyone, although its name and its
      doc comment both said it did. `reconnects` counted completed tasks.
    All three are fixed: PUBACKs are counted, the SUBACK is awaited, the fleet
    really is cut off mid-run, and the final drain waits for the subscriber to
    go quiet instead of sleeping two seconds.
    **What is not established:** which defect caused the two observed
    failures. Three attempts to reproduce — the single test under full CPU
    load, the whole suite under load, and the *original* harness under the
    same load — all passed 6/6. So the flake is not demonstrated fixed, only
    the defects are. `LoadReport` now carries `queued`, `acknowledged` and
    `received` and prints all three on failure, because the gap between a
    given pair says which end lost the message and a bare count does not.

41. **Writing an executable while other threads fork is a race, and the
    kernel calls it `ETXTBSY`.** (P1-T13, in the Vein fixture.) The broker
    fixture copies `mosquitto` so it runs unconfined (finding 22), and
    `Broker::start` also spawns `openssl` for its certificates. With the tests
    in parallel, one thread's `fork` holds a duplicate of every descriptor
    this process has open — including, for the instant before its `exec`, the
    write handle to another thread's fresh copy — and executing that copy is
    then refused. `O_CLOEXEC` does not help: the window is *before* the exec
    that would close it. It is transient by construction, so the fixture
    retries.
    **Worth noting how it surfaced:** adding one principal to the ACL matrix
    lengthened one test and widened the overlap, taking it from 0 failures in
    3 runs to 4 in 4. The race was always there; the change only made it
    likely. A latent flake that an unrelated change can wake up is one more
    argument for treating a red test as information rather than noise.

42. **A new principal must not need a test to be remembered.** (P1-T13.)
    `Service::Trowel` had to be added to the ACL, and the SAF-001 tests listed
    the other services by hand — so a service added to the enum and forgotten
    in those lists would never be checked against "only Heartwood may command
    a Stem", with nothing to say so. The lists now derive from
    `Service::all()`, and a test asserts that `all()` really is all of them
    (an exhaustive `match`, so a new variant stops it compiling, plus a count,
    so a variant missing from `all()` stops it passing).

43. **Nothing had ever run the deployment path, so everything on it was
    broken.** (P1-T15.) Every service had tests, the workspace was green, and
    a hub installed from the package could not have started. Four separate
    faults, found in the order a person installing one would hit them:
    * **Vein wrote its broker config where AppArmor forbids it.** The deployed
      layout was pinned by a test against `BrokerPaths::default_layout()`, and
      the binary called `BrokerPaths::under(TENDRIX_ETC, …)` — producing
      `/etc/tendrix/mosquitto/tendrix.conf`, which finding 22 is precisely
      about. The layout was asserted in one place and computed in another, and
      nothing compared them. There is now a `from_env` that both use.
    * **A fresh hub's broker could not start at all.** The rendered config
      always declared the device listener, whose `cafile` does not exist until
      devices are provisioned (P3-T04), and Mosquitto refuses to start when it
      cannot read one. So: no broker, therefore no local API, therefore no way
      to provision the certificates that would have fixed it. The listener is
      now omitted, with a comment in the file saying why.
    * **No service could authenticate.** Mosquitto runs with
      `allow_anonymous false` (PRO-033) and every binary read its token from
      `TENDRIX_MQTT_TOKEN` — which nothing set. Five services, all looping on
      "not authorised". Vein now writes one token file per principal and each
      unit takes it with `LoadCredential`, so systemd reads it as root and
      hands it to one service; sharing a file would let any service speak as
      any other, and the per-principal ACL is what keeps SAF-001.
    * **`trowel status` answered about the wrong broker.** Its `--port`
      defaulted to 1883 while the services honoured `TENDRIX_MQTT_PORT`, so on
      a development hub it connected to whatever Mosquitto the machine already
      had and reported a healthy garden as "Heartwood has published nothing".
      Confidently wrong, which is worse than an error.
    **What they share:** each was covered by a test that supplied something the
    deployment does not — certificates the fixture generates, an environment
    the test sets, a path only the test calls. `make dev` exists so that path
    is executed by a person, routinely, and not first discovered on a Pi.

44. **An end-to-end test that exercises nothing passes.** (P1-T15.) The first
    chaos test ran in ten seconds, killed seventy services, opened **no valve
    at all**, and was green. Cambium had no zones configured, and the real
    binaries run on the wall clock while the simulated world was racing ahead
    of them, so nothing ever watered.
    Fixing that was not enough either. With services killed and restarted
    inside the same second — which is what `Restart=always` does — Heartwood is
    never gone long enough for a Stem lease to matter, and a Devsim mutated to
    **ignore leases entirely** still passed. The test now has two phases: rapid
    kills for the systemd case, and one sustained outage longer than a lease
    for the case the lease exists for. With that, the mutation fails it.
    Both guards are now assertions rather than hopes — `ever_opened` and
    `lease_closed_an_output`. A test whose subject never happened should say so
    instead of reporting success.

45. **Depending on a package means inheriting its service.** (P1-T16a, found
    while preparing to rehearse the smoke test — before running it.) The
    `.deb` depends on `mosquitto` (DEC-023: Vein supervises a real one), and
    Debian's mosquitto package enables **its own** `mosquitto.service`, which
    is `WantedBy=multi-user.target` and binds 1883 — the port Vein's broker
    needs (HUB-030). Two brokers cannot share it, so a freshly installed hub
    would have had the stock one holding the port and `tendrix-vein`
    restart-looping against it, on a machine where the only symptom is "the
    hub does not work" and the cause is a service nobody installed on
    purpose.
    `tendrix-vein.service` now declares `Conflicts=mosquitto.service` and is
    ordered after it, postinst disables it, and postrm re-enables it on purge
    — taking the port is right for a dedicated appliance (HW-040), keeping it
    after the package is gone is not.
    **This is the fifth fault of the same family as finding 43**, and it was
    found the same way: by looking at what a real machine would do, rather
    than at what the tests arrange. Every test in the workspace starts its own
    broker on a free port, so not one of them could have seen it.

46. **Five bugs, one mistake: nobody had ever run the thing as installed.**
    (P1-T16a, five rounds of `hub-smoke-test.sh` on a real machine.) The
    workspace was green at 378 tests, `make e2e` passed, the `.deb` built and
    verified — and a hub installed from that package could not start. Each
    round found one layer:
    * **Vein could not write its own credentials.** Where a service keeps its
      state was written down twice — in the binary and in the unit's
      `ReadWritePaths` — and the two disagreed: binaries wrote flat into
      `/var/lib/tendrix`, units granted a per-service subdirectory. Under
      `ProtectSystem=strict` that is a permission error on start.
    * **`tendrix-vein check` was not read-only**, despite its own doc comment.
      It ran `load_or_create_credentials` before the `check_only` branch, so
      the obvious thing to do after editing `site.toml` — `sudo tendrix-vein
      check` — created `/var/lib/tendrix/vein` owned by **root**, after which
      the service could never write there again.
    * **The reason was invisible.** `tracing_journald` stores fields
      separately, so `error = ?e` never reached `journalctl -u …`; and
      `telemetry::init` preferred journald *unconditionally*, so a command
      run by hand printed nothing at all. `JOURNAL_STREAM` alone is not the
      test either — it is inherited — so it is now compared against the
      process's own stderr, which is what systemd documents.
    * **Heartwood started cleanly and was one valve from failing.** It
      persists only when something changes, and on an idle hub nothing does.
      "The service is running" was a vacuous pass for "the service works": it
      would have failed to save its first lockout (HUB-012). It now writes at
      startup, so the failure is immediate and loud.
    * **A paired token was refused.** `trowel pair` runs as root and wrote the
      table 0600 `root:root`; hub-api runs as `tendrix-api`. The same shape as
      the second bug — a root-run command leaving a file the service cannot
      use. The table is now 0640 and inherits its directory's group, which is
      safe for this file because it holds hashes, not tokens.
    **What they have in common** is not a kind of bug but a kind of blind
    spot: every one was covered by a test that supplied something the
    deployment does not — a tempdir instead of a sandbox, a test fixture's
    certificates, an environment variable the units never set, a broker on a
    free port. `hub_common::paths` now states the state layout once and a test
    compares it with the units, which closes the largest of them structurally.
    `make dev` and `scripts/hub-smoke-test.sh` exist so the rest are found by
    running the thing rather than by reasoning about it.
    **Cost of not having done this earlier:** none of it would have been
    visible until the hardware arrived, and all of it was findable on a
    laptop.

47. **An `#[ignore]`d test is a test that does not defend anything between
    CI runs.** (HUB-010, found by CI.) Moving the services' state into
    per-service directories (finding 46) broke the chaos test: it seeded
    zones at the old flat `var/cambium.db` while the binary had moved to
    `var/cambium/cambium.db`, so Cambium came up with no zones and nothing
    ever watered. `cargo test --workspace` compiled it and skipped it —
    391 green — and only `make e2e` in CI ran it.
    The test's own anti-vacuity guard is what reported it, which is the one
    cheerful part: "no valve ever opened" rather than a confident pass. The
    guard was added in P1-T15 for a different reason (finding 44) and paid
    for itself here.
    It is now derived from `hub_common::paths` like everything else, so that
    particular break cannot recur. The general point stands though: a slow
    test is still a test, and the gap between "the workspace is green" and
    "the system works" is exactly the width of the `#[ignore]` list. Run
    `make e2e` before believing a change to the hub's layout, paths or
    startup is safe.

48. **`-D warnings` in a workflow's global `env` reaches other people's
    code.** (P1-T16a, CI.) The `package` job installs `cross` to
    cross-compile the `.deb`, and `cargo install` inherited the workflow's
    `RUSTFLAGS: -D warnings` — so an unrelated project's
    `semicolon_in_expressions_from_non_local_macros` warnings became our
    build failure, in a job that had nothing to do with our lint policy.
    The install step now clears `RUSTFLAGS` and pins published versions
    rather than git HEAD, so the toolchain that produces a release artefact
    is one we chose rather than whatever landed on `main` that morning.

49. **Cross-compiling a `.deb` breaks the two things packaging does besides
    copying files.** (P1-T15, found when CI first built the aarch64 package.)
    The cross-build itself worked first time; what failed was `cargo deb`
    running on an amd64 host with aarch64 binaries.
    * **`depends = "$auto"` quietly produced nothing.** `$auto` runs
      `dpkg-shlibdeps`, which resolves a binary's `NEEDED` entries against
      libraries *installed on the packaging machine* — and there are no
      aarch64 libraries on an amd64 runner. It warned per binary and carried
      on, so the package would have declared **no library dependencies at
      all** and installed happily onto a system that could not run it. They
      are written out now: `libc6, libgcc-s1`.
    * **`strip` was fatal.** cargo-deb strips with the host's `strip`, which
      cannot read an aarch64 ELF. rustc can, because it knows the target, so
      `[profile.release] strip` does it and the Makefile passes `--no-strip`.
      First attempt used `strip = "debuginfo"`, which removed nothing — the
      profile sets no `debug` — and left two megabytes of symbol table that
      cargo-deb had been removing all along. `symbols` is what it was
      already doing, and the binaries come out smaller than before because
      rustc strips at link time rather than afterwards.
    Both are the same shape as finding 43: the packaging path had been
    exercised on one architecture, and the half that differs between
    architectures was the half nobody had run.

50. **`rust-version` had been wrong for months, because every CI job used
    `stable`.** (P3-T01, found when the Canopy image would not build.) The
    workspace claimed a minimum of 1.80. The Docker build pinned 1.83 to be
    safely above it and failed immediately: the lockfile resolves
    `hyper-util 0.1.21`, whose manifest needs edition 2024, which cargo 1.83
    cannot even parse. Checking the rest of the tree put the real minimum at
    **1.90** (`ordered-float 5.5.0`), and `tendrix-hub-api` — Phase 1, long
    since shipped — is in that subtree, so the claim had been false well
    before Canopy existed.

    Nothing caught it because nothing looked: every job used
    `dtolnay/rust-toolchain@stable`, so the only Rust the project had ever
    been built with was the newest one. The same shape as findings 43 and
    46 — a promise about an environment nobody had entered. `rust-version`
    is now 1.90, and the `msrv` job reads that number out of `Cargo.toml`
    and builds with exactly it, so the manifest cannot drift away from the
    truth again.

    Still unverified: the firmware repository states its own MSRV and
    consumes the shared crates by tag. That is its own task.

51. **Two of the six containers were wrong in the one way a compose file
    cannot show you.** (P3-T01, found by the first `docker compose up`.)
    `crates/canopy-common/tests/compose.rs` checks the stack against spec 07
    in fourteen ways, and every one of them passed on a file with two
    deployment faults in it.
    * **EMQX was permanently unhealthy.** `EMQX_NODE__NAME: emqx@emqx`
      names a node at a hostname a container does not resolve for itself, so
      `emqx ctl status` reported "not responding to pings" forever.
      `canopy-ingest` waits for EMQX to be healthy, so it never started at
      all — one wrong hostname took out two services, and the file looked
      correct. The node is `emqx@127.0.0.1` now: Canopy is a single node
      (DEC-015), so there is nothing to resolve.
    * **Caddy served nothing at `127.0.0.1`.** With
      `CANOPY_SITE_ADDRESS=http://localhost`, Caddy matches on the `Host`
      header and answers an empty 200 to anything else. That is correct — it
      is what keeps a VPS from serving its own IP address — and it was the
      *smoke test* that was wrong for asking at the wrong name. Worth the
      note because the symptom (an empty 200, not an error) is one that
      reads as success.

    The division of labour that came out of it: the compose test says the
    file is right, `scripts/canopy-smoke-test.sh` says what it describes
    comes up, and CI runs both. Neither one subsumes the other.

52. **A surviving mutation is not always a missing test; sometimes it is a
    line that should not be there.** (P3-T04.) The EMQX authorisation rule
    began with a blanket refusal of `+` and `#` in any topic — a sensible
    looking guard against `canopy/+/up/telemetry`, a subscription to every
    garden in Canopy. Deleting it broke no test, which by the usual reading
    means the tests were weak. They were, but chasing *why* found something
    better: the refusal did no work the site-prefix comparison was not
    already doing, because `+` is not a site identifier and never matches
    one. What it *did* do was deny a hub its own `canopy/<site>/down/#`,
    which is the only subscription the feature exists for, and nothing
    would have noticed until a hub was put in front of it.

    The line is gone and the tests now cover both halves — wildcards below
    the site allowed, a wildcard in the site segment refused. Worth
    recording because the instinct on a surviving mutation is to write a
    test that pins the behaviour, and here that instinct would have
    cemented a bug.

53. **One missing package, two failures, and the second one looked
    unrelated.** (P3-T06, found by CI on the first push.) The `canopy` job
    had no `mosquitto-clients`, so the site-boundary phase could not run —
    which it reported correctly. What it also did was take the REST API
    checks down with it, because those read a bearer token the *boundary*
    phase happened to have set. Two red lines, one cause, and the second
    one sent me looking at the API.

    Phases in a smoke test are read as independent, so they have to be
    independent. The token is captured where the login already happens, and
    the device phase keeps one under its own name. The job installs
    `mosquitto-clients` the way `check` and `e2e` already did — and the
    local reproduction was a `PATH` with the mosquitto binaries symlinked
    out of it, because "it passes here" was exactly the problem.

    The part that worked: the script refused to claim a pass it had not
    earned, in both places. "The REST API could not be tested" is a failure,
    not a skip, and so is a missing client — a refusal nobody tested is not
    evidence of a boundary (findings 44 and 47).

54. **Two tests guessed where Cargo puts things, and a new Cargo moved
    them.** (2026-12-06, found by the nightly run with no commit behind it.)
    `vein/tests/check_is_read_only.rs` and `devsim/tests/chaos.rs` found
    binaries by walking two directories up from `current_exe()`, which
    assumes `target/<profile>/deps/`. Newer stable Cargo builds test
    executables under `target/<profile>/build/<pkg>/<hash>/` (and `…/out/`),
    while final binaries still land in `target/<profile>/`. Both tests
    reported "not built" for binaries that were sitting right there.
    * `check_is_read_only` runs its own package's binary, so it now uses
      `env!("CARGO_BIN_EXE_tendrix-vein")` — Cargo builds it first and
      supplies the path.
    * `chaos` runs *other* crates' binaries, which `CARGO_BIN_EXE_*` cannot
      name, so it takes the nearest ancestor of the test executable that
      holds the binary. That works for both layouts; it would not if
      `build.build-dir` were moved outside the target directory.

    Local Cargo (1.98) still uses the old layout, so both fixes are verified
    to break nothing here but only CI can show they work under the new one.
    CI pins `stable`, not a version, so the toolchain changes underneath an
    unchanged tree — that is how a nightly with no commit went red. The
    nightly schedule is paused for now (`workflow_dispatch` runs it by hand).

55. **CI went red twice more with no code behind it.** (2026-12-07, on the
    finding-54 PR.) Both are outside inputs that move under an unchanged tree,
    like the toolchain in finding 54.
    * `cargo deny`: seven new RustSec entries. Six were semver-compatible
      `cargo update`s (ctutils, curve25519-dalek, rustls-webpki, tokio, url,
      and a yanked pin-project-lite). The seventh, RUSTSEC-2026-0459 (SQLite
      before 3.54, in libsqlite3-sys 0.30), is pinned by sqlx 0.8, and only
      sqlx 0.9 lifts it. It needs a less trusted party to write the `.db` and
      `-wal` pair, and Cambium and Rings open only files in the hub's own
      state dir, so it is **ignored in `deny.toml` until the sqlx 0.9 upgrade
      (six crates and `.sqlx/`)**, which removes the entry.
    * `buf format`: `buf-action` installs the latest buf, and 1.76 no longer
      accepts one-line messages. `hub.proto` was reformatted, with no
      change to the wire.
56. **A hub restart would have stopped all watering until someone
    power-cycled the Stem.** (2026-12-08, writing the site-1 Stem.) The
    `StemDriver` counted each Stem's `seq` from 1 in memory, while a Stem
    keeps the last `seq` it accepted for as long as it is powered and refuses
    anything not newer (PRO-021). Every `deploy-hub.sh`, crash or reboot of
    the Pi would therefore have had every command refused as stale. It fails
    closed, so it was invisible to every test: the fake Stems in `devsim` and
    `fake_stem.rs` start fresh with the hub, which is the one case where the
    bug cannot happen. `seq` is now floored at the clock × 1 000
    (`a_restarted_hub_sends_seqs_above_any_it_sent_before`). It holds unless
    the Pi's clock itself goes backwards, which is why the Pi needs NTP or an
    RTC battery before it waters.

    **Fixing it exposed what the bug had been hiding.** Once a restarted hub
    was heard again, the chaos test failed with output 1 open for 170 s
    against a 60 s `max_run_s` (SAF-002). Heartwood restores believing
    nothing is open, but the previous instance's open was still running on
    its lease, and the new run joined it. Before, the stale seqs had made the
    Stem ignore the new run, so the lease closed the old one, by accident.
    `StemDriver::start` now closes every output at startup and sends a Stem
    no open until it acknowledges those closes, or for one lease if it never
    does. A first attempt simply waited a lease after every start; the chaos
    test failed again, because every restart then stopped watering for 90 s.
    Waiting for the ack costs a round trip instead.
57. **Every command from Canopy was lost, and reported done.** (2026-12-11,
    P3-T07, the first time `tendrix-pollen` itself ran against Canopy.)
    `Downlink` routes to `hub/cambium/cmd` or `hub/cmd`, relative to the
    site, because it has no site; `pollen-svc` published that string as the
    topic. Vein's ACL allows Pollen only `tendrix/<site>/hub/…`, so Mosquitto
    dropped every forward — and **MQTT 3.1.1 acknowledges a publish the ACL
    refused**, so Pollen logged "forwarded", sent an `ok` outcome, and
    Canopy marked the command `done`. Each half was tested and right:
    `downlink`'s tests pin the relative name, `relay`'s never see a command,
    and `main.rs`, where they meet, has none. `relay::command_topic` now
    prefixes the site (two tests), and `make canopy-check` runs the real
    service against a real Vein, with **subscribers on the hub's command
    topics** as the evidence: under 3.1.1 nothing the publisher sees can
    tell a delivered command from a dropped one.
58. **The password-reset link answered 405.** (2026-12-13.) The mail carries
    a link, a browser opens it with GET, and the route existed for POST only.
    The tests called POST themselves, so nobody could reset a password and
    every test passed. Opening the link now shows a form; it does not use up
    the token, because mail scanners open links too.
59. **A signed command did not say who it was for.** (2026-12-13, DEC-030,
    found while writing the fuzz targets.) `SignedCommand.target` was outside
    the signature, and field 13 is `water_now` to Cambium and `reset_lockout`
    to Heartwood. Whoever controls the broker could redirect a genuine "water
    now" and clear a leak lockout nobody confirmed. The `downlink` fuzz target
    finds it within a minute when the fix is taken out.
60. **No temperature, humidity, light or CO2 from a hub reached Canopy, and
    every hub looked offline.** (2026-12-13, found while building the pilot
    dashboard.) Rings stores one row per value. Pollen sent each row as a
    frame of its own with NaN in the fields it did not have, and
    `canopy-ingest` refuses a frame with a NaN in it, which is right. The two
    were each tested against their own idea of the message. Pollen now puts a
    frame's rows back together, and its test decodes with Canopy's decoder.
    `last_seen` was only written when a message carried a battery or a signal,
    which a hub's never do; now any accepted message counts.
    **Still open:** battery and signal of sensors behind a hub are dropped,
    because on the wire they name no sensor and would land on the hub's own
    row.
61. **Canopy never showed what a hub was doing.** (2026-12-14, found while
    starting the app's home screen.) `GET /sites/{id}` returned the "nothing
    known" defaults for every zone and for safety, so a site locked out by a
    leak read as "unknown". Spec 06's `up/state` had a reader in
    `canopy-ingest` and no writer: Pollen did not subscribe to Cambium's zone
    state. Canopy now keeps the latest state on the zone and the site, updated
    in place, because a hub repeats it every minute and `event` is never
    trimmed. How old it is gets judged when somebody asks. In Pollen a state
    waits behind alarms, and only the newest per zone is kept.
62. **No zone edit made in Canopy had ever reached a hub.** (2026-12-26, found
    while building APP-043.) `canopy-api` stored a `set_zone_config` command
    from 9 December on, and `canopy-workers` had no case for that name, so it
    failed every one. Both sides had tests; the API's stopped at the stored
    row. The two meet in untyped JSON, so
    `canopy-workers/tests/downlink.rs` now starts from the type the API stores
    and ends at what the hub decodes. A new command needs a test there.
63. **A mode changed in the app came undone.** (2026-12-27, found while making
    zone windows editable.) `PUT …/mode` sent a command and never updated the
    `zone` row. The next edit of that zone in the Console sent the whole row,
    old mode included, so a zone set to Watch could go back to Auto. Canopy
    now stores the mode, and puts it into any zone command still on its way.
64. **Hold and Away never showed in Canopy.** (2026-12-27, found while building
    the app's settings.) `GET /sites/{id}` always answered `hold_until: null`
    and `away: false`. Both now come from the newest such command the hub
    confirmed. **Still open:** one set at the hub itself, by the app on the
    home network, is not reported to Canopy.
65. **On the hub's own API no command ever ended.** (2026-12-27, found by
    running the app's client against `make dev`.) hub-api sent every command
    without an id and did not listen on `hub/outcome`, so `GET /commands/{id}`
    stayed `pending`, except for a valve opening, which it guessed by valve
    number. Unit tests of both sides passed. It now sends the id, is allowed to
    read the topic, and repeats what Heartwood or Cambium answered.
66. **The longest radio frame allowed was refused.** (2026-12-27, found by the
    `radio` fuzz target.) The 512-byte limit is on the decoded frame and was
    applied to the COBS-encoded one, which is up to 3 bytes longer. No real
    frame is that long.

### Known simplifications

* Daily budgets are charged to the day a run started (a run across midnight
  counts toward the earlier day).
* Terrarium uses a perfect weather forecast and a single-layer soil model.
* One global "person" model: routine check every 3 days at 18:00, alert
  response in 4 h (leaks) and 12 h (tank).

## Phase 1 — supply chain and contracts

### P1-T01 (done)

Discharged the crates.io half of DEC-007. `serde` is an optional, non-default
feature on the three core crates and works under `--no-default-features`
(`no_std + alloc`), so the firmware is unaffected. `proptest` joins the in-house
PRNG sweep rather than replacing it: the sweep covers 600,000 events per run and
is far cheaper per event, while proptest shrinks a failure to something a person
can read. Both now drive the same `run_script` checker, so a guarantee added to
one is checked by both. `deny.toml` gates licences, advisories, banned crates and
sources (SEC-007).

Findings 12–15 above all came out of this task, and three of the four were only
visible because the tests were written first (DEC-022).

### P1-T05 (done)

Genome is now generated rather than hand-written. `crates/genome` holds the
generated `tendrix_genome::v1` and the conversions to and from the Seed domain
types; Seed itself stays proto-free, because it is the one crate the firmware,
the simulator and the app bindings all compile and it must not depend on a code
generator.

### P1-T04 (done)

The RISC-V build is confirmed, not just configured: `riscv32imac-unknown-none-elf`
was installed locally and all three core crates build for it with
`--no-default-features`, and again with `--features serde`. Finding 18 has the
size figures. Cambium's code size is identical with and without `serde` because
its own types are not serialized yet (P1-T09); the feature only forwards to Seed.

### P1-T06 (done)

`crates/hub-common` holds the impurity the core crates are not allowed to have:
files, sockets, clocks, signals. Findings 19–21 all came out of it, and 19 and 20
were both found by tooling rather than by reading the code — a flaky test and a
`cargo deny` run.

### P1-T07 (done)

Vein is Mosquitto (DEC-023), because `rumqttd` has no publish/subscribe
authorization hook and SAF-001 depends on one.

The thing worth noting is how little of this the model tests could have caught.
`vein::acl` was green long before the broker ran, and all three of findings
22–24 appeared within minutes of the first real start: a config the broker could
not read, a port it opened without being asked, and a fixture colliding with
itself. The rules were right; everything around them was wrong. That is the
argument for the Done-when box being an integration test rather than a unit
test.

`the_model_agrees_with_the_broker_on_every_case` now compares `Acl::allows`
against Mosquitto across 84 principal/topic pairs, so the fast model tests are
tied to what is actually enforced rather than to our reading of the manual.

### P1-T11 (done)

`crates/rings` is the library: schema, writes, queries, the hourly job, the
retention job and Pollen's upload cursors. The MQTT subscriber that feeds it is
left to P1-T15's wiring — the storage logic is testable on its own, and a
subscriber now would have nothing to subscribe to.

### P1-T08 (done)

`heartwood-svc` wraps the pure library in an event loop, a leased Stem driver
and a state file. The split that made it tractable: the driver returns commands
and events rather than performing I/O, so every timing rule in HUB-005…007 is a
fast unit test, and the broker-backed tests only have to prove the wiring.

Findings 27–29 came out of it. 27 and 28 are both about ordering and identity on
the wire being load-bearing rather than incidental.

### P1-T09 (done)

`cambium-svc` completes the hub's service set. Findings 30 and 31 both came from
the single Done-when test that checks the summary on the wire — the unit tests
around it were green throughout, which is the argument for that box being
phrased the way it is.

Findings 16 and 17 are the two that matter, and both are about the same thing:
the wire types are deliberately wider and more permissive than the domain types,
so the conversion *is* the validation boundary. Everything past it can assume a
`ValveId` means a real valve.

`protoc` is vendored by the build (`protoc-bin-vendored`), so no developer
machine or CI runner needs one installed and every build uses the same compiler.
`buf lint` and `buf breaking` run in CI against `main`: the `.proto` files are
consumed by four other repositories, so a breaking change has to be caught here
(PRO-003, PRO-005).

### P1-T12 (done)

`hub-api` is the hub's local REST API: HTTPS on `:8443`, mDNS `_tendrix._tcp`,
and the Canopy resource model under `/local/v1` (HUB-060…063, spec 07 §7.4).

The shape of the crate is the decision worth recording. **The router and its
state live in the library; TLS, mDNS and the MQTT connection live in the
binary.** So the contract tests drive the real handlers through the real
extractors with `tower::ServiceExt::oneshot` — no sockets, no certificate, no
broker — and 25 of them run in under a second. The parts that genuinely need a
socket are the parts that have no logic in them.

The DTOs in `dto.rs` exist *instead of* serializing the domain types, and that
is deliberate: `seed::Mode` serializes as `"Auto"` where the API promises
`"auto"`, and `msg::Alarm` as `{"Leak":{…}}` where the app wants
`{"kind":"leak",…}`. Binding the wire to the domain types would let a refactor
in `seed` — a crate with no idea this API exists — break the phone in someone's
pocket. **Canopy depends on this module in Phase 3** rather than redefining the
shapes, which is what HUB-062 actually asks for.

Three things the tests pin down, each mutation-checked:

* every endpoint but `/health` refuses an unauthenticated request, and the
  refusal is identical whatever went wrong;
* a lockout clears only with `checklist_confirmed` (SAF-021);
* a manual run outside 1–15 minutes is refused, not clamped (PRD-011).

The fourth — the e2e — is in `crates/devsim/tests/hub.rs`, because that is
where a whole hub already runs against simulated devices. A `POST .../water`
reaches the simulated Stem's output in well under a second, through Cambium and
Heartwood over a real broker, and the test also asserts hub-api published to
`hub/cambium/cmd` **and nowhere else**: the valve opening proves the path
works, and only the second assertion proves it did not take a shortcut past the
rules engine.

Still owed from this task: nothing, but `trowel pair` (P1-T13) is what writes
the first token. Until then a freshly installed hub refuses every request and
says so in its log, which is the correct posture but worth knowing before
debugging one.

### P1-T13 (done)

`crates/trowel` is the installer's CLI: `status`, `pair`, `flow-test`, `logs`
and `bundle` (HUB-070…073). 25 tests.

Trowel runs **on** the hub as the service user and reads the hub's own files
rather than going through the local API — `pair` is what creates the first API
token, so requiring one would be circular. It still actuates nothing:
`flow-test` publishes a `WaterNow` on `hub/cambium/cmd` and the water arrives
because Cambium and Heartwood agreed to it (SAF-033). `Service::Trowel` in the
ACL may write that one topic and read what `status` reports, and nothing else
— in particular not `hub/cmd`, because clearing a lockout needs a person who
has confirmed the checklist (SAF-021), which is the app's job and not a
command-line flag's.

**`bundle` is the part that needed the care.** A diagnostic archive exists to
be sent to someone, so it has two defences in order: an **allowlist** of files,
then redaction of what is allowed through. The allowlist is the one that
matters — redacting a swept-up directory fails in the direction where a file
nobody anticipated (`pollen-refresh-token`, say) ships because no pattern
matched it, while an allowlist fails the other way and costs "support asks for
one more file". Files that are entirely secret — the DER key, the token table,
Mosquitto's password file — are not redacted but excluded, because redacting a
private key would mean deciding which of its bytes are secret. The databases
are left out too: they say where the garden is and when the house is empty
(SEC-020). The tests plant six real-shaped secrets and assert none survives,
and — the half a secrets test cannot imply — that what is left still parses
and is still worth sending.

**`flow-test` refuses to guess.** `expected_lpm` is a safety input: SAF-025
scales both `no_flow_lpm` and `unexpected_flow_lpm` by it, so too high a value
means a blocked line still looks like it is flowing and too low means every
run trips an alarm. The measurement therefore excludes the fill period, uses
the median rather than the mean, and reports *inconclusive* — writing nothing
— when the line is dead, unsteady, or under-sampled. Against devsim it lands
within 5 % of the simulated bed's true rate.

One thing the e2e needed: the devsim harness steps a simulated minute at a
time, which makes a 60-second flow test exactly one reading. That test runs
the simulator at the 5 s cadence a Stem really reports flow at while an output
is on (FW-056).

### P1-T15 (done)

End-to-end harness and packaging: the `Makefile`, the systemd units, one
`.deb`, the chaos test, and the Rings service P1-T11 deferred.

**One package, not five.** The services are always installed together, so five
`.deb`s would mean five sets of inter-dependencies for no benefit to anyone
installing it. `crates/hub-package` exists only to carry that metadata.
`trowel` ships with them: an installer needs it on the hub, and `trowel pair`
is what makes the local API usable at all.

**The units are tested.** A unit file only runs on a real hub, which is the
worst place to discover a missing `WatchdogSec` or a service running as root,
and nothing else in the workspace would catch either. `crates/hub-common/tests/units.rs`
reads the files and compares them to spec 02 §2.5 and SEC-006 — including that
each service may write *only* its own state directory, because one able to
write Heartwood's saved state could corrupt it, and a corrupt file starts the
hub locked out (HUB-012).

**`make dev` runs the whole hub on this machine**, in `target/dev`, on free
ports, against a copy of Mosquitto (finding 22). That target is what found
every fault in finding 43 — the deployment path had never been executed by
anything.

Still deliberately absent: Pollen and Graft units, which are later phases, and
the device listener until P3-T04 provisions a certificate authority.

### P1-T16a (done)

`scripts/hub-smoke-test.sh` installs the package on a real machine and checks
51 things about the result: the users and their shells, each service's state
directory and owner, the units and that nothing starts before `site.toml`
exists, that the shipped examples validate, that Vein writes per-principal
tokens, that every service authenticates, the systemd sandbox, `trowel
status` reporting a published safety state, pairing, the API answering on
:8443 and refusing an unauthenticated request, and that neither the token
file nor a diagnostic bundle leaks the token.

It found five bugs in five rounds (finding 46), all of which would otherwise
have waited for the Pi.

Two things about the script itself are deliberate. It compares the machine's
architecture against the **package's** rather than hardcoding `arm64`, so it
can be rehearsed on a development machine first — which is how all five were
found without any hardware. And every check is gated on its subject having
happened: two of them originally passed while the hub was down, which is the
failure mode the whole exercise is about.

Numbers from a development machine, as a sanity check and not as NFR
evidence: 37 MB resident across the five services against NFR-001's 150 MB,
and 12 s from broker start to all five up against NFR-002's 30 s. Both are
one-way — this board is slower than a CM5 in CPU and storage, so passing here
makes passing there likely but does not record it. P1-T16b does that.

## Phase 3 — Canopy

### P3-T01 (done)

`infra/canopy/docker-compose.yml` is the deployment: EMQX, PostgreSQL +
TimescaleDB, three Rust services and Caddy. `crates/canopy-common` holds what
the three share — environment configuration, `/healthz`, `/metrics` — and the
services check their own health by running their own binary with `health`, so
the image needs no `curl` and the check cannot drift from the server.

Two test layers, and findings 50 and 51 are why both exist.
`crates/canopy-common/tests/compose.rs` reads the compose file against spec 07
§7.1; `scripts/canopy-smoke-test.sh` starts the stack. Every one of the
fourteen file checks passed on a stack with two containers misconfigured.

Secrets are blank in `.env.example`, so a VPS that forgets one fails to start
rather than sharing a password with every other Canopy ever deployed;
`scripts/canopy-env.sh` generates them for local work.

### P3-T02 (done)

`crates/canopy-db` is the schema, the migrations and the queries over them.
`canopy-api` applies the migrations on start (CLD-007), and the other two wait
for the schema rather than crash-loop against tables that are not there yet —
a crash loop during the first ten seconds of a deployment looks exactly like a
code fault, and it is the thing an owner would see first.

Four things are worth writing down.

**The tests use a real PostgreSQL, one database each.** Hypertables, a
continuous aggregate, retention jobs and `on delete cascade` across a
hypertable are all behaviour of the *server*; a fake would be a statement of
what I believe TimescaleDB does, which is the thing actually in question.
Same position as the Vein tests and a real broker (DEC-023), and they fail
with an instruction rather than skipping. A database per test means nothing
has to be ordered or cleaned up; the container is disposable.

**`reading_kind` is a table because two stores have to agree.** The hub keeps
a reading's kind as a small integer (`tendrix-rings`) and Canopy keeps the
same integer. Nothing in either repository would notice if one of them
renumbered — they are different databases, in different crates, written
months apart — so the test reads both and compares. It is a dev-dependency on
`tendrix-rings` for exactly one test, and worth it: the symptom of drift
would be a chart of soil moisture labelled "flow".

**Retention is as much about what has no policy as what does.** CLD-020 says
raw readings for ninety days and aggregates and events kept while the site
exists. The first half is one line and obvious. The second half is the
dangerous one: a retention policy copied onto `event` or `reading_hourly`
would delete somebody's watering history three months after it happened and
report nothing, so the test asserts that `reading` is the *only* table with
one.

**`/healthz` checks the database now, and the smoke test proves it can
fail.** The healthcheck was liveness-only at P3-T01, which was honest while
the services depended on nothing. They hold a pool now, and a service that
cannot reach its database is not healthy however well its own event loop is
turning — otherwise `docker compose ps` shows six green containers around a
dead PostgreSQL. `scripts/canopy-smoke-test.sh` stops PostgreSQL and requires
the container to go unhealthy, then starts it and requires recovery. A
healthcheck nobody has watched fail is findings 44 and 47 again.

Deferred on purpose: CLD-008 also asks for a Terrarium-driven simulated hub
feeding the demo site. That needs Pollen (P3-T08). `canopy-api seed-demo`
writes a still photograph — three zones, seven devices, three days of
readings — and says so rather than pretending to be live.

### P3-T03 (done)

`/v1/auth/*`: register, verify, log in, refresh, log out, reset. Caddy
proxies `/v1/*` to `canopy-api` now that there is something behind it.

**The JWT is written out rather than taken from a library, and that is a
security decision as much as a dependency one.** Most of the famous JWT
failures are a verifier doing what the *token* told it: `alg: none`, or
`alg: HS256` against a key meant for RSA. A library has to support that
negotiation because its callers need every algorithm; Canopy issues and
verifies its own tokens with one algorithm and one key, so the flexibility
is pure liability. The verifier rejects anything whose header is not exactly
`EdDSA`, and there is no code path that could use another. The dependency
argument points the same way: `jsonwebtoken`'s pure-Rust backend pulls in
`rsa`, which carries RUSTSEC-2023-0071 and would fail `cargo deny`.
`ed25519-dalek` does the cryptography; what is hand-written is base64 and
JSON.

**No endpoint says whether an address has an account**, which is now
CLD-015 in the spec because it is the property most of the endpoints are
shaped by. Registration with a taken address returns the same 202 and the
same body as a new one — the owner is told by email, where only they can
read it. Login hashes the submitted password even when the address is
unknown, because returning early makes the response measurably faster and a
stopwatch is then an account-enumeration tool. Password reset always answers
202.

**Two of my own tests contradicted each other, and the contradiction was the
interesting part.** One said a noisy address must not lock a legitimate user
out; the other said a single account must not be brute-forceable from many
addresses. Both cannot hold: a per-account limit *is* a way to lock that
account out for a minute, and that is the trade CLD-013 chose when it asked
for both halves. The tests now pin what is actually defensible — the blast
radius stays on the targeted account, bystanders are unaffected, and the
window lifts — and the window is a minute rather than an hour for exactly
this reason.

**The rate limiter reads `X-Forwarded-For`, which is only safe because of
the deployment.** `canopy-api` publishes no port; Caddy is the only thing
that can reach it. Without the header every request would appear to come
from Caddy's container address and "ten a minute" would be the limit for the
whole internet. The compose test that keeps the API unpublished is what
holds that reasoning up, which is a nice illustration of two tests in
different crates defending one property between them.

**A mutation survived, and closing it was worth more than the fix.** Deleting
`revoke_family` from `logout` broke no test: spending the refresh token
already stops a refresh, because the next presentation comes back as a
replay and revokes the family on the way past. The behaviour is still worth
having — a replay is Canopy's only evidence that somebody copied a session,
and if every ordinary logout produced one the real ones would be buried — so
the gap was in the tests, not the code. There is now one that says logging
out leaves no live row in the family.

SMTP was deferred here and came on 27 Dec (`mail::SmtpMailer`). **CLD-012 (TOTP) is priority S** and is not in
this task's list.

### P3-T04 (done)

The Tendrix device CA (CLD-002), claim tokens (PRO-051), enrolment, and the
mTLS boundary at EMQX (spec 06 §6.7). Canopy's command-signing key (CLD-003)
is created here too and handed to each device at enrolment, which is the one
moment a hub learns what to pin.

**Three rules the issuing path follows**, and each is a test that reads the
certificate rather than the parameters it was given. The device chooses its
key and *Canopy* chooses its name — a CA that signs the subject it was asked
for is not an authority over anything. A leaf cannot sign, or a device could
mint its neighbours' identities. The intermediate is `pathlen:0`, so it
cannot delegate further.

The first version of the subject test compared the bookkeeping strings
Canopy fills in beside the certificate, and passed happily against an
`issue` that copied the requested subject straight through. It reads the DER
now. A test that checks the struct rather than the artefact is checking the
thing that cannot be wrong.

**Authorisation is a hook, not a file of rules.** EMQX asks `canopy-api`
about every connection and every topic. A file ACL would have to be
regenerated and reloaded on every enrolment, and a device deleted at four
o'clock would keep its access until somebody noticed; the hook asks the
database, where the answer already lives. `no_match = deny`, so a
`canopy-api` that is merely unreachable does not become an open broker, and
`site_of` returns `None` on a database error for the same reason.

**Two deployment faults that no unit test could see**, both found by the
first `docker compose up` — finding 43's shape for the fourth time. A fresh
named volume arrives owned by root, so `ca-init` running as a non-root user
could not write a byte of it; the Dockerfile creates `/canopy-ca` with the
right owner, because Docker copies a new volume's ownership from the image.
And EMQX runs as a different user from a different upstream image, so the
server key it has to read cannot be 0600 — the signing material still is,
which is the division that matters, and a test now pins both halves.

Mounting `emqx.conf` *replaces* the image's configuration rather than adding
to it, so the settings EMQX requires before it will boot have to be repeated
there. Its own logs said which.

**My smoke test was poisoned by a control working correctly.** Everything in
it reaches `canopy-api` through Caddy from one host, so it is all one client
to the rate limiter — and the CLD-013 burst locked out the enrolment phase
that followed. The fix is the order, not a weaker limit. It also confirmed
something worth having a check for: Caddy *appends* the real peer to
`X-Forwarded-For` and `canopy-api` reads the last entry, so a client that
sets its own header is still counted as itself. The smoke test asserts that
now.

And once more: five refusal checks passed while the device had no
certificate at all. "Cannot publish to another site" is free when nothing
can publish anywhere. They are gated on the matching positive case now
(findings 44 and 47).

The honest compromise in CLD-002: `ca-init` writes `root.key` to disk,
because a program cannot take a key offline for you. It says so in those
words, `canopy-api` never reads that file again, and it warns at every
startup for as long as the file is still there.

### P3-T05 (done, except a measurement only the VPS can make)

Ingest. EMQX's rule engine forwards every `canopy/+/up/#` message to
`canopy-ingest` over the Compose network; it decodes the protobuf, writes
readings and events, and counts what it refuses.

**The spec contradicted itself and the resolution was a dependency
argument.** §7.1's `emqx` row said "rule engine forwarding to ingest"; its
`canopy-ingest` row said the service subscribes with `rumqttc`. The listener
is mTLS-only, so a client of its own needs a TLS stack — and `rumqttc` 0.24
pins a `rustls` carrying five open advisories, two of them a TLS downgrade
and a CRL-validation failure. `cargo deny` refuses it, rightly. Adding a
second, older TLS stack to re-establish a connection the broker is already
holding is the worse trade, so the broker forwards. That is CLD-009 now, with
the reasoning in the spec rather than only here.

What it costs is MQTT's delivery guarantee between broker and ingest. EMQX's
HTTP action buffers and retries in its place, bounded by `max_buffer_bytes`,
and a message it abandons is counted. Worth knowing rather than discovering.

**Refusals are 400, never 5xx.** EMQX retries a 5xx, and retrying a payload
that will never decode is a loop that outlives the device that sent it. A
database that is merely down *does* get a 5xx, because that one is worth
retrying — the distinction is the whole of `Refusal`.

**The validation that matters is the quiet kind.** A single NaN reaching a
`double precision` column poisons that sensor's hourly average for the life
of the site, because `avg()` over a NaN is NaN and nothing downstream
reports it. A reading from a device whose clock was never set lands in a
chunk fifty years back, where the retention policy drops it on sight and the
person sees a gap nobody can explain. Both are refused. Telemetry is lenient
about individual items and strict about structure — one bad reading in a
backlog of a thousand must not discard the other nine hundred and
ninety-nine — and the dropped ones are counted separately from refused
messages.

**My first capacity test measured the wrong thing twice.** It reused
timestamps across messages, and because a resend *replaces* rather than adds
(FW-003), 80,000 rows deduplicated to 2,560 — it was measuring how fast
PostgreSQL discards a duplicate. And it sent one request at a time, where
EMQX pipelines a hundred. Fixed, it reports 2,265 msg/s for single-reading
messages and 36,865 rows/s for 20-reading batches on a development machine.

That number does not tick the box. CLD-032 names the reference VPS, and a
figure from anywhere else is not evidence for it — the same line P1-T16a
draws between an architecture-portable check and a measurement filed against
hardware. P3-T12 takes it.

**And once more, the container.** `canopy-ingest` now depends on `genome`,
whose build script reads `genome/tendrix/v1/*.proto` — a directory
`.dockerignore` excluded. It built locally, where the files are there, and
failed only inside the container. Finding 43 for the fifth time, and the
fifth different directory.

EMQX's `peer_cert_as_clientid` belongs in the `mqtt` block. It is not an
`ssl_options` key and not a listener key; EMQX refuses to boot for either,
and only its own log says which. Two cycles, each several minutes, for one
line of configuration — the cost of a component whose configuration is only
validated at runtime.

### P3-T06 (done)

Spec 07 §7.4's table, served. Sites, zones, members, profiles, history,
the six commands, and the OpenAPI document.

**The shared shapes moved to a crate of their own** (`tendrix-wire`,
DEC-025 amended). `canopy-api` would otherwise have depended on the whole
hub API to reach four hundred lines of structs, dragging mDNS and a TLS
listener into a cloud container. `hub-api` re-exports it as `dto`, so
nothing on the hub side changed and its contract tests still guard the same
file.

**A site the caller has no part in is 404, not 403.** Site identifiers turn
up in links people share, and 403 confirms one exists. Inside a site, where
the caller already knows it exists, insufficient role *is* 403 — there is
nothing left to conceal.

**Commands answer 202 and never "done".** Canopy does not open valves. It
records what somebody asked for, and a hub that may be asleep, offline or
holding a safety lockout decides what happens. Answering 200 would be
Canopy claiming an authority it does not have, and the only thing worse
than water not arriving is an app that says it did. Nothing here goes near
Heartwood's limits: the daily budget, the lockout and the lease are on the
other side of the link, where no cloud outage can weaken them.

**The OpenAPI document is checked against the router, both ways.** `utoipa`
derives the schemas from the structs the handlers return, so those cannot
drift. The *paths* are a list, and a list rots — so a test reads
`routes.rs` and compares. It found `GET /v1/auth/verify` missing from the
document on its first run, which is exactly the failure a hand-written
document has and exactly what CLD-030 is for.

**Two tests of mine could not fail, and one of them I only found by
mutation.** `a_history_query_is_capped` asserted `len <= MAX_POINTS`
against a fixture of twenty-four readings: true however broken the cap was.
It now inserts more than a page. And three role tests were failing for the
wrong reason — the rate limiter, because a fixture that sets up four people
from one address is a test lying about the scenario, not a limit being too
strict. Four people are four clients, and the harness gives each its own.

Three things are deliberately unfinished and will look like bugs if
nobody knows:

* `Site.utc_offset_s` was `0` until 27 Dec. PostgreSQL knows the time zones,
  so migration 0008 works the offset out when a site is read.
* `Safety` and `ZoneStateView` are the "nothing known" defaults until a hub
  has sent some (`up/event` and `up/state`, finding 61). `ZoneStateView::default()` has
  `moisture_stale: true`, not false — a zone Canopy has never had a reading
  for is exactly as unsafe to water on as one whose sensor went quiet two
  hours ago, and `#[derive(Default)]` would have said the opposite.
* **`wire::Event.body_b64` is a real gap in HUB-063.** The hub puts
  protobuf in it; Canopy puts base64 of JSON, because that is what its
  `event` table holds. A client cannot decode both the same way, which is
  precisely what HUB-063 says must not happen. Carrying the JSON is more
  honest than inventing a protobuf Canopy does not have, but the two sides
  need to agree on one encoding — a decision, not a patch.

### P3-T07 (done)

Canopy signs a command, EMQX carries it, the hub will check it. The loop
from a tap in an app to a row marked `done` is closed.

**The refusal that is not in the Done-when is the one that matters.** The
task asks for unsigned, tampered and expired to be rejected. All three are,
and all three are the obvious cases. The fourth is a command that is
*correctly signed* and valid for a year: nothing about the signature is
wrong, Canopy really did sign it. A hub that reads `not_after` out of the
message and trusts it because the signature covers it has enforced nothing
— SEC-005's sixty seconds is a rule about the system, not a field — and a
Canopy that has been taken over could mint commands that never expire. The
hub knows the rule and applies it to what it is handed.

**A test that derives its expected value from the code under test cannot
fail, and it took three attempts to notice.** The domain-separator test
builds a signature over "the same fields without the prefix" and asserts it
is refused. Version one also dropped the length prefixes, so it was testing
those instead and deleting the domain separator broke nothing. Version two
sliced the prefix off whatever `signing_input` returned — which moves in
lockstep with the mutation, so it still could not fail. Only version three,
which writes the encoding out independently, catches it. Worth remembering:
if a test computes its expectation by calling the thing it is checking,
it is checking that the function equals itself.

**Published through EMQX's HTTP API, not an MQTT client**, for the reason
CLD-009 already records — and it reuses the forty lines of HTTP client
`canopy-common` had for its healthcheck rather than adding a client crate
for plaintext traffic that never leaves the host.

**Commands are not retained.** A retained command is delivered to a hub
that reconnects next week, long past its deadline. It would be refused —
but it would also be the first thing that hub saw on every restart, for
ever.

Two faults found by running it, neither visible to any unit test:

* **Mounting `emqx.conf` replaces the image's defaults, and one of them was
  the dashboard listener.** The management API simply was not there. EMQX
  logged no error — it did not start a listener nobody had asked it to —
  and the only symptom was "connection refused" in a *different*
  container's log. This is the second default lost the same way; the first
  was `node.data_dir` in P3-T05.
* **A library function reaching into `std::env`.** `castore::init` grew a
  read of `EMQX_API_SECRET`, and two CA tests stopped being callable
  without arranging a process-wide variable. The codebase has a pattern for
  exactly this — `from_vars` takes a lookup — and the fix was to pass the
  pair in. The tests caught it immediately, which is the system working.

Deliberately not done: **deduplicating a replayed command inside its
sixty-second window.** The bound the spec chose is the window; narrowing it
to once-only needs somewhere to remember which ids have been seen, which is
hub state. `Verifier::verify` takes the id so P3-T08 can.

### P3-T08 (in progress — both decision halves, and a transport settled)

**The third time an MQTT crate wanted to bring its own TLS, it became a
rule.** `canopy-ingest` dodged it with the broker's rule engine (CLD-009)
and `canopy-workers` with the broker's HTTP API, but Pollen cannot dodge
it: HUB-050 is explicit about MQTT over TLS 1.3 with a client certificate,
and a hub has to hold a subscription. `rumqttc` 0.25 was checked and is no
better than 0.24 — both pin a `rustls` carrying five open advisories.

DEC-027 is the general form: **the protocol crate supplies the protocol
and we supply the transport.** `mqtt-protocol-core` is sans-I/O, runs over
the `rustls` 0.23 the hub API already uses, and passes `cargo deny`. The
cost is that reconnection, keepalive and session state are ours to write.
The compensation is that they become testable against a fake transport
rather than a container and a packet filter — which, for the code holding
a hub's long-lived connection to the internet, is the better side of the
trade.

**The replay memory had to be bounded without reopening the window.** The
hub remembers command ids so a captured command cannot be replayed inside
its sixty seconds. A device that runs for years cannot remember all of
them, and the naive fix — a cap, or an LRU — is wrong: dropping an id
whose deadline has not passed makes that command replayable again. So
entries are dropped by *deadline*, never by count. Once `not_after` is
past, a replay is refused by the expiry check and there is nothing left to
remember. Two thousand commands leave fewer than a hundred ids in memory,
and the test that says so is paired with one that sends five hundred other
commands and checks the first is still remembered.

**The order of the replay check matters as much as the check.** Ids are
recorded *after* the signature is verified. The other way round, anybody
who could reach the hub's downlink would block a genuine command by
sending its id first — the real, correctly signed one would then arrive
and be refused as a replay of a forgery. I wrote that in a comment and
only noticed there was no test for it while listing the mutations.

**Unoptimised cryptography made the test suite 280× slower than it needed
to be.** One honest test — two thousand signed commands, to show the
replay memory stays bounded — took 73 seconds, because debug-build
Ed25519 is roughly thirty times slower than optimised. Optimising the six crypto crates
in the dev profile and leaving our own alone brought it to 0.26 s, and
every argon2 and CA test in the workspace got faster too. A test suite
slow enough to avoid running is a test suite that stops being run.

The first version of that change read `[profile.dev.package."*"]`, which
optimises *every* dependency — three hundred of them — and a CI runner
with less memory than this machine was killed partway through
`cargo test`. All of the speed came from the six. `debug = false` still
applies to `"*"`, because unlike `opt-level`, leaving debug info out
costs nothing at compile time or in memory.

**`cmd | grep -q` is unsound under `set -o pipefail`, and it was holding
up two security checks.** One CI run failed `the verification link is
written to the log`, passed everywhere else, and would not reproduce
locally on a fresh stack. The link was in the log every time. `grep -q`
exits the instant it matches; `docker compose logs` is then killed by
SIGPIPE; `pipefail` makes the pipeline's status 141; and the `if` reads
that as "not found". Whether it happens depends on whether the producer
still has data to write when grep leaves — so a short log passes and a
long one fails, which is exactly the difference between this machine and
a loaded runner.

For a positive check that is a false alarm. For a negative one it is the
other way round, and both SEC-008 checks were negative:

```sh
if "${COMPOSE[@]}" logs canopy-api 2>&1 | grep -qF "$PASSWORD"; then
    no "the password is not in canopy-api's log (SEC-008)"
else
    ok "the password is not in canopy-api's log (SEC-008)"
```

If the password *is* in the log and anything follows it, grep matches,
exits, SIGPIPE, status 141, `else` — **"the password is not in the
log", reported as a pass, because it was there.** The more output after
the secret, the likelier. Demonstrated with a two-million-line fixture
before it was fixed.

The replacement captures the output and searches it with a here-string.
A pipe will not do, even from `printf`: the first fix piped the captured
text into `grep -q` and reproduced the bug exactly, because the shape
was unchanged. Nothing upstream of a here-string can be killed, so the
status is grep's alone.

Both checks were also bare absence checks with no positive control — an
empty log satisfied them. Each is now gated on something that must be
present (the address just registered), so "nothing found" is reported as
"could not be searched" rather than as a pass.

**`cargo run` inside a timeout, in a job with no toolchain.** The
HUB-050 check was `timeout 90 cargo run --example connect`, which is
fine on a machine that has built this workspace and useless on the one
that had not: `canopy-check` is the only CI job that starts containers
and the only one that had no `rust-toolchain` step and no cargo cache,
because until now it compiled nothing. The ninety seconds went on
building rustls, tokio and sqlx from scratch, and the kill produced no
output at all — `cargo run -q` prints nothing until something goes
wrong, so the failure read as "the hub could not reach the broker" with
an empty note underneath.

Two fixes, because the cause was two things. The script builds the
example before anything is timed and then runs the binary, so the
timeouts bound a connection rather than a compile; and the job gets a
toolchain, a cache and a named build step, so a compile error reads as
one. The same run also reproduced the older lesson: it was verified
after `cargo clean -p tendrix-pollen`, because the previous green run
proved only that an already-built binary works.

**A cache republished on a schedule is a forecast that never ages.**
HUB-027 was fixed by making Cambium age the outlook by the `at` inside
the message. P3-T09 is where that could have been undone: `down/weather`
is retained, so the obvious worker — fetch hourly, publish what you
have — would restamp a cached forecast every hour and make it
permanently young. A Canopy that lost its internet connection for a week
would keep telling every hub "rain expected, as of five minutes ago",
and nothing would be watered. So an outage publishes nothing and an
unchanged forecast publishes nothing; the retained message keeps its own
time, which is the whole of the Done-when's second box.

**And the sweep's period is not the fetch's period.** The first version
swept every site hourly, which `make canopy-check` caught immediately: a
site created a minute after a sweep had no outlook for fifty-nine of
them, and a hub with no outlook waters as though the forecast were
unknown. The sweep now runs every minute and asks about each site once
an hour — a site nobody has asked about yet is asked on the next pass. A
failed fetch still counts for the hour, so an Open-Meteo outage is one
request per site per hour rather than sixty.

**A negative test handed the thing under test a valid answer.** The
check that Pollen refuses a broker signed by another authority passed
`device.crt` as the root store, on the reasoning that the device's own
certificate is obviously not Canopy's root. It is not — it is the leaf
*plus its chain*, so the file contained the real intermediate, Pollen
was handed a genuine trust anchor, and the connection succeeded exactly
as it should have. The check was asserting nothing.

It failed loudly rather than passing, which is the only reason it was
noticed: the run reported `stage=session delivered=5 of 5` where a
refusal was expected. Had the negative check been written the usual way
— "any failure means refused" — a mistyped path would have made it green
for ever. Reporting which stage the attempt reached is what turned a
false pass into a visible one, and the fix is a genuinely unrelated CA
made with `openssl req -x509`.

**The weather outlook is the only input that can stop watering
altogether, and the hub had no guard on it.** `RainExpected` is a hold,
so an outlook that says rain and never expires is a garden that is never
watered — and "never expires" is exactly what a timestamp in the future
means, because staleness is measured against it. HUB-054 is three lines
of plumbing and one decision: what not to pass on. Stale, dated in the
future, or not newer than what is held.

Writing it found a defect further down the chain. `cambium-svc` stamps
the outlook with its own receive time and discards the `at` Canopy set
— `seed::decide::WeatherOutlook` has no timestamp field at all — so
HUB-027's six hours measures how long Cambium has had the message, not
how old the forecast is. On its own that is defensible. With
`hub/weather` retained it is not: every Cambium restart re-stamps
whatever is sitting there as fresh, so a forecast from a Canopy that
went quiet last week is treated as current, for ever.

Pollen refusing stale outlooks closed the common case and not that one,
so the timestamp now travels. `Incoming::weather()` returns
`(outlook, Option<Ts>)` and `publish_weather` takes the forecast time as
an argument.

**The conversion is deleted rather than corrected.**
`From<WeatherOutlook> for v1::WeatherOutlook` filled in `at: 0`, because
the domain type has no timestamp and a `From` has nowhere else to get
one. Two wrongs were cancelling: every outlook claimed to be from 1970,
and the receiver ignored the claim and substituted its own clock. Fixing
either alone would have broken the system; an impl that can only invent
a field should not exist, so it does not, and callers state the time.

Two cases the fix had to decide rather than inherit. An outlook with no
`at` cannot be aged at all, and HUB-027 is a rule about age — it is
unknown, not fresh. And one dated ahead of the hub's clock never ages,
because `Ts::since` saturates at zero: five minutes of skew is ordinary
between two machines, and beyond that a "rain expected" would hold
watering until the clock caught up.

The property test could not survive the deletion either, which was the
tell that it had been testing the wrong thing: `survives::<S, W>` needs
`From<S> for W`, so the roundtrip it checked was the one that threw the
timestamp away. It now round-trips the wire message, where `at` is real.

**Three bugs in the I/O driver, all of which stall rather than break.**
The loop that joins the session to a socket was written last and was
wrong three times, and every failure had the same shape: the hub stays
up, reports itself healthy, and silently stops uploading. Rings keeps
the readings throughout, so nothing is lost and nothing complains.

*A clock that does not advance.* `pump` started a fresh `Instant` on
every call, so the uplink's pacer was always told the time was zero. It
set its next slot twenty milliseconds after an instant that never
arrived and published nothing, for ever.

*A message polled and then refused.* `Uplink::poll` hands a message over
and forgets it. The driver polled first and asked the session second, so
in the gap between SUBSCRIBE and SUBACK a batch was taken out of the
queue and dropped — and because `Replay` will not read a second batch
while one is unconfirmed, and that confirmation was never coming, the
link then did nothing at all. This is what `Session::publish` returning
`Result` was for, and it still took a test to find: the type made the
refusal visible, not the ordering. The fix is `is_ready()` asked
*before* anything is polled.

*One packet per read.* `Connection::recv` takes a single packet per call
and the driver handed it the buffer once. TCP is a byte stream: a busy
broker puts the SUBACK and the first command in one segment, and the
command was discarded with the rest of the cursor. Invisible until the
broker is loaded enough to coalesce, which is to say invisible in
development and routine in production.

**Two mutation checks survived because the library already did the
work.** `mqtt-protocol-core` raises `RequestClose` when a PINGRESP times
out, so the branch in `Session::timer_fired` that also closed was a
second copy of a decision already made — deleting it changed no test.
That is the useful answer: the code went, the test stayed, and what the
test pins is the requirement rather than the implementation.

The other survivor was not redundant, it was untestable, and fixing that
changed the API. `Session::publish` returned an empty action list when
the session was not ready, which is the same value as "sent, nothing to
do" — and what the caller does after publishing is `Replay::sent`, which
advances the Rings cursor. A silent empty list read as success marks a
batch of history uploaded that was never uploaded. It now returns
`Result<_, NotReady>`, which can only be ignored on purpose.

**A cursor that can move backwards re-uploads the history.** Rings'
reading cursor is `(ts, sensor, kind)`, and the obvious way to advance
it is to the last row of each batch. That is correct until a batch comes
entirely from the backfill queue, which ends on an *old* reading:
writing that position back rewinds the stream and re-sends everything
after it. The refusal belongs in the store rather than in a comment on
the caller, so `set_reading_cursor` is monotonic — an earlier position
clears the backfill and leaves the cursor alone. A test caught this; the
design did not.

**The cursor must move after the broker takes the batch, never before.**
`Replay::top_up` queues a batch and `Replay::sent` records it, as two
calls rather than one, because every cheaper arrangement loses data to a
badly-timed restart and no test of the happy path can tell the
difference. The mutation that advances the cursor at queue time passes
every ordering and duplication check and fails only
`an_unconfirmed_batch_is_offered_again_after_a_restart`, which opens the
database twice on purpose.

Two more surfaced the same way. A second batch read while one is
unconfirmed is a second copy of the *same* readings, since nothing has
moved the cursor past the first. And a dropped connection leaves batches
nobody will ever confirm, so `connection_lost` puts them back — without
it the replay waits for ever for a session that no longer exists. The
emptiest-looking case was the last to be caught: an empty backlog that
still recorded a batch in flight would answer "nothing to send" on every
later poll with a full database behind it. A hub that quietly stops
uploading, found by asking a test that already passed to also assert
nothing was owed.

**A token bucket is not a rate limit, if the requirement means what it
says.** HUB-052 caps replay at fifty messages a second, and the obvious
implementation is a bucket of fifty refilling at fifty a second. The
twenty-four-hour replay test refused it: a full bucket releases fifty at
once, so fifty at the end of one second and the steady fifty of the next
put **eighty-seven** inside a sliding second. There is no reading of
"fifty a second" under which eighty-seven is fifty. A fixed 20 ms gap
cannot burst, and it costs nothing in the case the bucket was meant to
help — an idle hub has no recent send, so its first alarm still goes at
once. The test was written from the requirement and the implementation
lost, which is the order DEC-022 asks for.

**No conformant MQTT library will encode the packet HUB-055 is about.**
The requirement is that Pollen has no permission to publish to
`dev/+/cmd`. MQTT 5 §3.3.2.1 forbids a wildcard in a PUBLISH topic, so
`rumqttc` refuses to queue one and `mqtt-protocol-core`'s builder returns
`MalformedPacket`. Both are right, and both make the wrong instrument:
the question is what the *broker* does when a client sends one anyway,
and a compromised Pollen is not using a library that checks. The probe
therefore writes CONNECT and PUBLISH by hand over a plain socket.

That carries its own trap, and it sprang on the first run. Malformed
bytes get the socket closed, which the probe cannot tell apart from a
refusal — so a broken encoder reads as a pass, and every assertion in the
test would have been vacuous. The control that publishes to a topic
Pollen *is* allowed, through the same encoder, caught it immediately: a
QoS 1 PUBLISH with nobody subscribed returns PUBACK reason 16,
`NoMatchingSubscribers`, and the first draft read any non-zero reason as
a refusal. Without the control the test would have passed, proved
nothing, and ticked a Done-when box.

**The test database container had 608 databases in it.** Every test makes
its own and none drops it, which is right — the container is disposable
and per-test cleanup would be ceremony. What that missed is that the
container is *not* disposed of between runs: after a few days PostgreSQL
was holding 1.6 GB and the test suite started getting itself OOM-killed.
`scripts/canopy-test-db.sh` now sweeps databases nothing is connected to,
on every invocation. Swept there rather than in each harness's `Drop`,
because dropping a database needs a connection and `Drop` cannot await
one — and because three harnesses would have needed three copies.

## Keeping the build small and the machine alive

`target/` reached **41.5 GiB** and the test suite was being OOM-killed on
a 14 GB machine. Both were avoidable, and the causes are different.

### Why `target/` grew to 41 GB

Not one build — **a dozen**. Cargo keys artifacts by profile, target
triple *and* toolchain, and this project legitimately uses several of
each:

| Axis | Values in use here |
|---|---|
| Profile | `dev`, `release` (the `.deb`), `test` |
| Target | host, `aarch64-unknown-linux-gnu` (the Pi package), `riscv32imac-unknown-none-elf` (the ESP32-C6) |
| Toolchain | `stable`, `1.90.0` (the MSRV job) |

Every combination is a full set of artifacts, and they multiply. Running
`cargo +1.90.0 check` does not reuse anything `stable` built.

### What is configured, and what it is worth

Measured on a full `cargo test --workspace --no-run`, test binaries over
1 MB:

| | Size |
|---|---|
| `debug = true` (Cargo's default for dev) | **12,710 MB** |
| `debug = "line-tables-only"` + no dependency debug info | **2,146 MB** |

Nearly six times smaller, for something nobody misses: panics,
backtraces and test failures still name the file and the line. What goes
is the per-variable information a *step debugger* uses, and the
dependency debug info nobody steps into. For a session with `gdb` or
`rust-lldb`, set `debug = true` in `[profile.dev]` for as long as it
takes.

Beside it, `[profile.dev.package."*"] opt-level = 2` compiles
dependencies optimised while leaving our own crates alone. That is about
speed, not space — unoptimised Ed25519 and argon2 are roughly thirty
times slower, and it turned one test into seventy-three seconds.

A full test build is **~3.7 GB** with these settings, of which ~1.4 GB is
the incremental cache.

### What belongs in `~/.cargo/config.toml`, not here

Machine-specific limits must not follow the repository onto a CI runner
with different hardware:

```toml
[build]
# Parallel rustc processes. Cargo defaults to one per core, and on a
# 14 GB machine with a browser open that is how a build gets OOM-killed.
jobs = 6

# One target directory for all five Tendrix repositories, so the shared
# dependencies are built once rather than five times.
target-dir = "/home/you/.cache/cargo-target"
```

A shared `target-dir` is the single biggest win across five repos that
share `tokio`, `serde` and `rustls`.

### Periodic cleanup

`cargo clean` is a sledgehammer — the next build starts from nothing.
`cargo sweep` removes only what is stale:

```sh
cargo install cargo-sweep
cargo sweep --time 14          # artifacts untouched for a fortnight
cargo sweep --installed        # artifacts from toolchains no longer installed
```

The second one matters here: every toolchain this project has ever used
left a full set of artifacts behind.

### Toolchains

`~/.rustup/toolchains` was 6.3 GB across six toolchains, of which two
were the same version twice (`1.85` and `1.85.0`). Only `stable` and
`1.90.0` (the MSRV job) are needed:

```sh
rustup toolchain uninstall 1.83.0 1.85 1.85.0 1.88.0
```

### The memory side, which is not the same problem

Disk and RAM failed for unrelated reasons. The OOM kills came from
PostgreSQL: every test makes its own database and none drops it, which
is right per test and wrong per week — the container had **608**
databases and was holding 1.6 GB. `scripts/canopy-test-db.sh` now sweeps
databases nothing is connected to, on every invocation.

The other half is `jobs` above. Optimised dependency builds need more
memory per rustc than unoptimised ones, so the `opt-level = 2` change
made the default job count less survivable on this machine.

## Next steps

See [`docs/plan/`](plan/README.md).
