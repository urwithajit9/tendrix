//! The chaos test (P1-T15 Done-when): kill services at random, violate nothing.
//!
//! Every other end-to-end test in this workspace runs the services as objects
//! in one process. That is fast and deterministic and it cannot answer the
//! question this one asks: **what happens when a service dies mid-run?**
//!
//! So here the hub is the real binaries — the ones the `.deb` installs —
//! talking over a real Mosquitto, with simulated hardware on the other end.
//! They are `SIGKILL`ed at random while a valve is open and restarted the way
//! systemd would (`Restart=always`), and the properties below must hold
//! throughout:
//!
//! * **FW-050 / SAF-007** — when Heartwood stops renewing, the Stem closes the
//!   output by itself within the lease. This is the one that makes a hub crash
//!   survivable at all: nothing in the hub can be the last line of defence,
//!   because the hub is what keeps dying.
//! * **SAF-002** — no output stays open past `max_run_s` plus one lease.
//! * **SAF-003 / HUB-012** — the daily budget survives a restart. A hub that
//!   forgot it could water all day by crashing repeatedly.
//! * Water never flows while every output is shut (the shape of a stuck
//!   valve, which a just-killed hub cannot be the thing to notice).
//!
//! `kill -9` rather than a clean stop, deliberately: a clean stop runs
//! shutdown code, and shutdown code is what a power cut does not run.
//!
//! ## Why this test runs in real time
//!
//! The other end-to-end tests drive a simulated clock as fast as the CPU
//! allows. These are separate processes using `SystemClock`, so they cannot
//! be fast-forwarded — Heartwood renews a lease on a wall-clock timer, and a
//! simulated world racing ahead of it would see every lease expire instantly.
//! The world therefore steps once per real second, and watering is started by
//! an explicit "water now" rather than by waiting for Cambium's minute tick.
//! The first version of this test did neither, ran in ten seconds, opened no
//! valve at all, and passed — which is the failure mode an end-to-end test is
//! most prone to and the reason [`assert_watered`] exists.

#![allow(clippy::expect_used, clippy::panic, clippy::cast_precision_loss)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use prost::Message as _;
use tendrix_devsim::{publish_all, Devsim};
use tendrix_genome::v1;
use tendrix_hub_common::bus::{Bus, BusConfig, Inbox, Qos};
use tendrix_hub_common::Topics;
use tendrix_seed::time::Secs;
use tendrix_seed::{ValveId, ZoneId};
use tendrix_terrarium::scenarios;

mod broker;

const SITE: &str = "home-1";
const STEM: &str = "stem-a";
/// One simulated second per real second, so the Stem's leases and
/// Heartwood's wall-clock renewals are talking about the same seconds.
const STEP_S: Secs = 1;
/// `max_run_s` in the test's `heartwood.toml`, and the length of each manual
/// run. 60 s is the shortest PRD-011 allows, which keeps the test short.
const RUN_S: Secs = 60;
/// FW-050: a Stem closes an output this long after the last renewal, so this
/// is the longest one may stay open once Heartwood has died.
const LEASE_S: Secs = 90;
/// How long the whole thing may take before it gives up.
const BUDGET: Duration = Duration::from_secs(300);

// ---------------------------------------------------------------------------
// A hub made of real processes
// ---------------------------------------------------------------------------

struct Service {
    name: &'static str,
    binary: PathBuf,
    child: Child,
    env: Vec<(String, String)>,
    alive: bool,
    /// Ticks remaining before `Restart=always` brings it back. One for the
    /// systemd case; a whole lease for the outage that FW-050 is for.
    down_for: u32,
}

impl Service {
    fn start(name: &'static str, binary: PathBuf, env: &[(String, String)]) -> Self {
        let child = spawn(&binary, env);
        Self {
            name,
            binary,
            child,
            env: env.to_vec(),
            alive: true,
            down_for: 0,
        }
    }

    /// `SIGKILL`, and stay down for `ticks` seconds. Nothing is asked and
    /// nothing is cleaned up — a clean stop runs shutdown code, which is
    /// exactly what a power cut does not run.
    fn kill_for(&mut self, ticks: u32) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.alive = false;
        self.down_for = ticks.max(1);
    }

    /// What `Restart=always` does for us in production (spec 02 §2.5).
    fn restart(&mut self) {
        self.child = spawn(&self.binary, &self.env);
        self.alive = true;
        self.down_for = 0;
    }

    /// One second of being down. Returns true when it is time to come back.
    fn tick_down(&mut self) -> bool {
        self.down_for = self.down_for.saturating_sub(1);
        self.down_for == 0
    }

    fn exited(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn(binary: &Path, env: &[(String, String)]) -> Child {
    let mut cmd = Command::new(binary);
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap_or_else(|e| panic!("starting {}: {e}", binary.display()))
}

/// Where cargo put the binaries, so the test runs the same profile it was
/// built under.
///
/// The nearest ancestor of this test's executable that holds `name`: two up
/// in the old `target/<profile>/deps/` layout, four up in the newer
/// `target/<profile>/build/<pkg>/<hash>/out/` one.
// shortcut: assumes build-dir is inside the target dir (Cargo's default); if
// `build.build-dir` is ever moved out, pass the binaries' directory in an env var.
fn binary(name: &str) -> PathBuf {
    let exe = std::env::current_exe().expect("current exe");
    exe.ancestors()
        .skip(1)
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
        .unwrap_or_else(|| {
            panic!(
                "{name} is not built near {}. This test runs the real binaries: \
                 `cargo build --workspace` first (`make e2e` does).",
                exe.display()
            )
        })
}

// ---------------------------------------------------------------------------
// The world, and what must never happen in it
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct Violations(Vec<String>);

impl Violations {
    fn note(&mut self, what: String) {
        self.0.push(what);
    }
}

/// Tracks, per output, how long it has been continuously open and how long
/// Heartwood has been dead while it was.
#[derive(Debug, Default)]
struct Watch {
    open_for: BTreeMap<u32, Secs>,
    unheld_for: BTreeMap<u32, Secs>,
    ever_opened: bool,
    /// Set when an output was observed open with Heartwood dead and then
    /// closed with Heartwood still dead — i.e. the Stem's own lease did it.
    /// Without this the lease assertion can pass by never being reached.
    lease_closed_an_output: bool,
    /// The longest any output was left open after Heartwood died.
    worst_unheld: Secs,
}

impl Watch {
    fn observe(
        &mut self,
        sim: &Devsim,
        outputs: &[u32],
        heartwood_alive: bool,
        v: &mut Violations,
    ) {
        for output in outputs {
            if !sim.output_open(*output) {
                // Closed while nothing was renewing it: that was the lease,
                // which is the property this whole test exists for.
                if !heartwood_alive && self.unheld_for.get(output).copied().unwrap_or(0) > 0 {
                    self.lease_closed_an_output = true;
                }
                self.open_for.insert(*output, 0);
                self.unheld_for.insert(*output, 0);
                continue;
            }
            self.ever_opened = true;

            let open = self.open_for.entry(*output).or_insert(0);
            *open = open.saturating_add(STEP_S);
            if *open > RUN_S + LEASE_S {
                v.note(format!(
                    "output {output} has been open {open} s — past max_run_s ({RUN_S}) \
                     and a full lease ({LEASE_S}) (SAF-002)"
                ));
            }

            // FW-050 is the property that makes a crash survivable: with
            // nothing renewing the lease, the Stem must shut the output by
            // itself. Measured from the moment Heartwood stopped, with a
            // couple of seconds' slack for the renewal that was in flight.
            let unheld = self.unheld_for.entry(*output).or_insert(0);
            if heartwood_alive {
                *unheld = 0;
            } else {
                *unheld = unheld.saturating_add(STEP_S);
                self.worst_unheld = self.worst_unheld.max(*unheld);
                if *unheld > LEASE_S + 5 {
                    v.note(format!(
                        "output {output} stayed open {unheld} s after Heartwood died; \
                         the lease ({LEASE_S} s) should have closed it (FW-050, SAF-007)"
                    ));
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Setup
// ---------------------------------------------------------------------------

fn write_config(dir: &Path, valves: &[ValveId], master_output: u32) {
    let etc = dir.join("etc");
    std::fs::create_dir_all(&etc).expect("etc");
    std::fs::write(
        etc.join("site.toml"),
        format!(
            "site_id = \"{SITE}\"\nname = \"Chaos\"\nlat = 35.68\nlon = 139.65\n\
             utc_offset_s = 0\n"
        ),
    )
    .expect("site.toml");

    let mut hw = format!(
        "supply = \"mains_master\"\nmax_run_s = {RUN_S}\nmax_daily_s = 600\n\
         max_concurrent = 1\nhas_flow_meter = true\nguards = [50]\n"
    );
    for (i, v) in valves.iter().enumerate() {
        hw.push_str(&format!(
            "\n[[valve]]\nid = {}\nstem = \"{STEM}\"\noutput = {}\n",
            v.0,
            i + 1
        ));
    }
    hw.push_str(&format!(
        "\n[master]\nstem = \"{STEM}\"\noutput = {master_output}\n"
    ));
    std::fs::write(etc.join("heartwood.toml"), hw).expect("heartwood.toml");
}

/// Cambium reads its zones from `cambium.db`, so they have to be there before
/// it starts. Without this the hub comes up, logs "no zones configured", and
/// every water-now is for a zone it has never heard of — which is how the
/// first version of this test watered nothing and passed.
async fn seed_zones(var: &Path, sc: &scenarios::Scenario) {
    // Through `paths`, not a literal — this test seeded a flat
    // `var/cambium.db` while the service had moved to a per-service
    // directory, so Cambium came up with no zones at all and nothing ever
    // watered. The test still passed its own startup checks and only the
    // anti-vacuity guard caught it (finding 47).
    let store = tendrix_cambium_svc::Store::open(&tendrix_hub_common::paths::cambium_db(var))
        .await
        .expect("cambium.db");
    for zone in &sc.zones {
        store.save_zone(zone).await.expect("zone");
    }
}

async fn bus(port: u16, id: &str) -> Bus {
    Bus::connect(BusConfig {
        client_id: id.to_owned(),
        host: "127.0.0.1".to_owned(),
        port,
        keep_alive: Duration::from_secs(30),
        credentials: None,
    })
    .await
    .expect("connect")
}

/// The Stem's whole job: apply the commands that arrived and acknowledge them
/// (PRO-020…022).
async fn drain_stem(sim: &mut Devsim, bus: &Bus, inbox: &mut Inbox, topics: &Topics) {
    while let Some(msg) = inbox.try_recv() {
        if let Some(ack) = sim.on_valve_command(&msg) {
            let _ = bus
                .publish_raw(
                    &topics.device_ack(STEM),
                    ack.encode_to_vec(),
                    Qos::AtLeastOnce,
                    false,
                )
                .await;
        }
    }
}

fn water_now(zone: ZoneId, at: u64) -> Vec<u8> {
    v1::CambiumCommand {
        at,
        command_id: String::new(),
        kind: Some(v1::cambium_command::Kind::WaterNow(
            v1::cambium_command::WaterNow {
                zone: Some(v1::ZoneId {
                    value: u32::from(zone.0),
                }),
                duration_s: RUN_S,
            },
        )),
    }
    .encode_to_vec()
}

/// The anti-vacuity guard. An end-to-end test that exercises nothing passes,
/// and this one did exactly that before it was rewritten.
fn assert_watered(watch: &Watch, kills: u32) {
    assert!(
        watch.ever_opened,
        "no valve ever opened, so nothing about crashing was actually tested \
         (the hub may not have started, or the zones may not be configured)"
    );
    assert!(kills >= 3, "only {kills} services were killed");
}

// ---------------------------------------------------------------------------
// The test
// ---------------------------------------------------------------------------

/// A hub of real processes, killed while watering, keeps every safety limit.
///
/// Ignored by default and run by `make e2e`: it starts a broker and three
/// processes and takes a few minutes of real time, which does not belong in
/// every `cargo test`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "P1-T15 chaos test: real binaries, real time. Run with --ignored, or `make e2e`."]
async fn killing_services_while_watering_violates_no_safety_limit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");

    let sc = scenarios::by_key("balcony-summer").expect("scenario");
    let valves: Vec<ValveId> = sc.zones.iter().map(|z| z.valve).collect();
    let master_output = sc.beds.len() as u32 + 1;
    let outputs: Vec<u32> = (1..=valves.len() as u32).collect();
    let var = dir.path().join("var");
    std::fs::create_dir_all(&var).expect("var");
    write_config(dir.path(), &valves, master_output);
    seed_zones(&var, &sc).await;

    let env: Vec<(String, String)> = vec![
        (
            "TENDRIX_ETC".into(),
            dir.path().join("etc").display().to_string(),
        ),
        ("TENDRIX_VAR".into(), var.display().to_string()),
        ("TENDRIX_MQTT_PORT".into(), port.to_string()),
        ("RUST_LOG".into(), "warn".into()),
    ];

    // Vein is not among them: the fixture already runs the broker it would
    // have started, on a port and in a directory a test may use.
    let mut services = vec![
        Service::start("heartwood", binary("tendrix-heartwood"), &env),
        Service::start("cambium", binary("tendrix-cambium"), &env),
        Service::start("rings", binary("tendrix-rings"), &env),
    ];

    // The hardware: in-process, because the Stem and the battery nodes are
    // what is being stood in for, not what is under test.
    let mut sim = Devsim::from_scenario(&sc, topics.clone(), STEM, STEP_S);
    let sim_bus = bus(port, "radio").await;
    let mut stem_inbox = sim_bus
        .subscribe(&sim.cmd_topic(), Qos::AtLeastOnce)
        .await
        .expect("stem subscribes");
    let driver = bus(port, "chaos-driver").await;

    let mut watch = Watch::default();
    let mut violations = Violations::default();
    let mut kills = 0_u32;
    let mut seed = 0x5eed_u64;
    let mut sustained_done = false;
    let mut sustained_at = 0_u32;
    let started = Instant::now();

    // One real second per iteration, so the simulated clock and the
    // services' wall clock stay together.
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    let mut n = 0_u32;
    while started.elapsed() < BUDGET {
        tick.tick().await;
        n += 1;

        drain_stem(&mut sim, &sim_bus, &mut stem_inbox, &topics).await;
        sim.step();
        publish_all(&sim_bus, sim.telemetry())
            .await
            .expect("telemetry");
        drain_stem(&mut sim, &sim_bus, &mut stem_inbox, &topics).await;

        let heartwood_alive = services.first_mut().is_some_and(|s| s.alive && !s.exited());
        watch.observe(&sim, &outputs, heartwood_alive, &mut violations);

        if sim.open_outputs() == 0 && sim.world().flow_lpm() > 0.2 {
            violations.note(format!(
                "{:.2} L/min with every output shut (SAF-023)",
                sim.world().flow_lpm()
            ));
        }

        // 20 s in, the guards have reported and the hub is settled: start
        // asking for water, and keep asking as each run finishes.
        if n >= 20 && n.is_multiple_of(40) {
            let zone = sc.zones.first().expect("a zone").id;
            let _ = driver
                .publish_raw(
                    &topics.cambium_cmd(),
                    water_now(zone, sim.now().0),
                    Qos::AtLeastOnce,
                    false,
                )
                .await;
        }

        // Two phases, because they test different things.
        //
        // **Rapid kills** are the systemd case: `Restart=always`,
        // `RestartSec=1`. They test that coming back does not re-open a
        // valve, lose the daily budget, or leave the world and the hub
        // disagreeing.
        //
        // **One sustained outage** is what the Stem lease is actually for
        // (FW-050). A hub that is killed and restarted within a second never
        // makes its lease matter — the first version of this test did only
        // that, and a Stem mutated to ignore leases entirely still passed it.
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        let watering = sim.open_outputs() > 0;

        if n > 25 && n.is_multiple_of(23) && watering && !sustained_done {
            let victim = (seed >> 33) as usize % services.len();
            if let Some(s) = services.get_mut(victim) {
                s.kill_for(1);
                kills += 1;
            }
        }

        // Once, in the second half and with a valve open: take Heartwood away
        // and leave it away for longer than a lease. Nothing in the hub is
        // then holding the valve, so only the Stem can close it.
        if !sustained_done && started.elapsed() > BUDGET / 2 && watering {
            if let Some(hw) = services.first_mut() {
                hw.kill_for(u32::try_from(LEASE_S).unwrap_or(90) + 20);
                kills += 1;
                sustained_done = true;
                sustained_at = n;
            }
        }

        // Bring back whatever is due, as `Restart=always` would.
        for s in &mut services {
            if !s.alive {
                if s.tick_down() {
                    s.restart();
                }
            } else if s.exited() {
                violations.note(format!("{} exited on its own", s.name));
                s.restart();
            }
        }
    }

    assert_watered(&watch, kills);
    assert!(
        sustained_done,
        "Heartwood was never taken away for longer than a lease, so FW-050 \
         was not tested (no valve was open in the second half of the run)"
    );
    assert!(
        watch.lease_closed_an_output,
        "no output was ever closed by the Stem's own lease, so the property \
         that makes a hub crash survivable went unexercised (FW-050, SAF-007)"
    );

    for s in &mut services {
        assert!(
            !s.exited(),
            "{} did not come back from being killed",
            s.name
        );
    }

    let water: f32 = sim.world().stats.iter().map(|s| s.irrigated_l).sum();
    println!(
        "chaos: {kills} kills over {n} s, {water:.2} L; sustained outage at t={sustained_at}s, \
         worst unheld-open {} s (lease {LEASE_S} s), lease closed an output: {}",
        watch.worst_unheld, watch.lease_closed_an_output
    );

    assert!(
        violations.0.is_empty(),
        "{kills} kills produced {} safety violations:\n  {}",
        violations.0.len(),
        violations.0.join("\n  ")
    );

    // A hub that reset its daily budget on every restart would water far
    // more than `max_daily_s` allows (SAF-003, HUB-012). The budget is 600 s
    // across all of this, and the scenario's beds draw about 1.6 L/min.
    assert!(
        water < 25.0,
        "{water:.1} L — more than the daily budget allows, so a restart is \
         forgetting it (SAF-003, HUB-012)"
    );
}
