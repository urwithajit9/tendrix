//! A whole hub running against simulated devices (P1-T10 Done-when).
//!
//! Vein, Heartwood and Cambium, unmodified, talking over a real broker to
//! devices that exist only in a Terrarium world. This is the first test where
//! the services meet each other rather than a fixture, so it is the first that
//! can catch a disagreement between them — a topic one publishes and the other
//! does not read, a decision that never becomes a command, a valve that opens
//! and is never closed.
//!
//! The comparison against Terrarium is the real check. Terrarium runs the same
//! Cambium and Heartwood *in process*, with no broker and no message loss. If
//! the distributed version waters materially differently, something in the
//! wiring is dropping or reordering what the logic decided.

// Test-harness helpers: `allow-expect-in-tests` and friends only cover `#[test]`
// functions, not the helpers they call.
#![allow(clippy::expect_used, clippy::panic, clippy::cast_precision_loss)]

use std::time::Duration;

use tendrix_cambium::{Cambium, SiteConfig as CambiumSite};
use tendrix_cambium_svc::quiet::{NotificationQueue, QuietHours};
use tendrix_cambium_svc::service::Service as CambiumService;
use tendrix_cambium_svc::store::Store;
use tendrix_devsim::{publish_all, Devsim, Inject};
use tendrix_heartwood::{Config, Heartwood, Supply};
use tendrix_heartwood_svc::service::{Service as HeartwoodService, SilentAlarm};
use tendrix_heartwood_svc::state::StateFile;
use tendrix_hub_common::bus::{Bus, BusConfig, Inbox, Qos};
use tendrix_hub_common::config::{HeartwoodSetup, OutputRef, ValveWiring};
use tendrix_hub_common::Topics;
use tendrix_seed::time::{Secs, Ts, MINUTE};
use tendrix_seed::{Almanac, SensorId, ValveId};
use tendrix_terrarium::run::run_tendrix;
use tendrix_terrarium::scenarios;

mod broker;

/// The length of the scenario under comparison.
fn sc_days() -> u64 {
    scenarios::by_key("balcony-summer").expect("scenario").days
}

const SITE: &str = "home-1";
const STEM: &str = "stem-a";
const STEP_S: Secs = MINUTE;
/// Consecutive millisecond rounds with nothing arriving before the harness
/// accepts that the bus is idle. Three is enough for a loopback round trip and
/// cheap enough for a fortnight of simulated minutes.
const QUIET_ROUNDS: u32 = 3;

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

/// A whole hub, wired the way `heartwood.toml` would wire it.
struct Hub {
    heartwood: HeartwoodService,
    cambium: CambiumService,
    hw_bus: Bus,
    cb_bus: Bus,
    hw_inbox: Inbox,
    cb_inbox: Inbox,
    stem_inbox: Inbox,
    devsim_bus: Bus,
    /// Zone valves in the order they are wired to outputs 1..n.
    valves: Vec<ValveId>,
    master_output: u32,
}

async fn setup(port: u16, scenario_key: &str, dir: &std::path::Path) -> (Hub, Devsim) {
    setup_with_step(port, scenario_key, dir, STEP_S).await
}

/// The same, with the simulated clock's step chosen by the caller.
///
/// A minute a step is right for a fortnight of watering, and wrong for a
/// 60-second flow test: the whole run would be one step. HUB-071's test needs
/// the 5 s cadence a Stem actually reports flow at while an output is on
/// (FW-056).
async fn setup_with_step(
    port: u16,
    scenario_key: &str,
    dir: &std::path::Path,
    step_s: Secs,
) -> (Hub, Devsim) {
    let sc = scenarios::by_key(scenario_key).expect("scenario");
    let topics = Topics::new(SITE).expect("site");

    let valves: Vec<ValveId> = sc.zones.iter().map(|z| z.valve).collect();
    let supply = match sc.supply {
        tendrix_terrarium::model::SupplyKind::MainsWithMaster => Supply::Mains {
            has_master_valve: true,
        },
        tendrix_terrarium::model::SupplyKind::MainsNoMaster => Supply::Mains {
            has_master_valve: false,
        },
        tendrix_terrarium::model::SupplyKind::Pump { .. } => Supply::Pump,
    };
    let mut cfg = Config::new(valves.clone(), supply);
    cfg.frost_guard_c = sc.frost_guard_c;
    cfg.guards = sc.beds.iter().map(|b| b.leak_sensor).collect();
    cfg.expected_lpm = sc
        .zones
        .iter()
        .zip(&sc.beds)
        .map(|(z, b)| (z.valve, b.drip_lpm))
        .collect();

    let master_output = sc.beds.len() as u32 + 1;
    let setup = HeartwoodSetup {
        config: cfg.clone(),
        valves: valves
            .iter()
            .enumerate()
            .map(|(i, v)| ValveWiring {
                valve: *v,
                stem: STEM.to_owned(),
                output: i as u32 + 1,
            })
            .collect(),
        master: Some(OutputRef {
            stem: STEM.to_owned(),
            output: master_output,
        }),
    };

    let hw_bus = bus(port, "heartwood").await;
    let cb_bus = bus(port, "cambium").await;
    let devsim_bus = bus(port, "radio").await;

    let heartwood = HeartwoodService::new(
        Heartwood::new(cfg),
        &setup,
        StateFile::at(dir.join("heartwood.state")),
        topics.clone(),
        Box::new(SilentAlarm),
    );
    let store = Store::open(&dir.join("cambium.db")).await.expect("store");
    let cambium = CambiumService::new(
        Cambium::new(CambiumSite::default(), Almanac::builtin(), sc.zones.clone())
            .expect("cambium"),
        store,
        // Quiet hours off: this test is about watering, and holding
        // notifications would only obscure it.
        NotificationQueue::new(QuietHours::none(), 0),
        topics.clone(),
    );

    let hw_inbox = hw_bus
        .subscribe_many(&heartwood.subscriptions(), Qos::AtLeastOnce)
        .await
        .expect("heartwood subscribes");
    let cb_inbox = cb_bus
        .subscribe_many(&cambium.subscriptions(), Qos::AtLeastOnce)
        .await
        .expect("cambium subscribes");

    let mut sim = Devsim::from_scenario(&sc, topics.clone(), STEM, step_s);
    if let Ok(v) = std::env::var("DEVSIM_REPORT_S") {
        if let Ok(secs) = v.parse() {
            sim.set_report_interval(secs);
        }
    }
    let stem_inbox = devsim_bus
        .subscribe(&sim.cmd_topic(), Qos::AtLeastOnce)
        .await
        .expect("stem subscribes");

    (
        Hub {
            heartwood,
            cambium,
            hw_bus,
            cb_bus,
            hw_inbox,
            cb_inbox,
            stem_inbox,
            devsim_bus,
            valves,
            master_output,
        },
        sim,
    )
}

/// Delivers whatever has already arrived, once.
///
/// No waiting and no guessing: callers that need to know everything has
/// settled use [`settle`], which has an actual condition to wait on.
async fn pump(hub: &mut Hub, sim: &mut Devsim, now: Ts) -> bool {
    let mut moved = false;

    while let Some(msg) = hub.stem_inbox.try_recv() {
        moved = true;
        if let Some(ack) = sim.on_valve_command(&msg) {
            use prost::Message as _;
            let topic = Topics::new(SITE).expect("site").device_ack(STEM);
            hub.devsim_bus
                .publish_raw(&topic, ack.encode_to_vec(), Qos::AtLeastOnce, false)
                .await
                .expect("ack");
        }
    }

    while let Some(msg) = hub.hw_inbox.try_recv() {
        moved = true;
        for event in hub.heartwood.ack_from(&msg) {
            hub.heartwood
                .handle(&hub.hw_bus, now, event)
                .await
                .expect("link event");
        }
        if let Some(event) = hub.heartwood.event_from(&msg) {
            hub.heartwood
                .handle(&hub.hw_bus, now, event)
                .await
                .expect("event");
        }
    }

    while let Some(msg) = hub.cb_inbox.try_recv() {
        moved = true;
        if std::env::var("DEVSIM_TRACE").is_ok() {
            if let Ok(a) = msg.action() {
                if matches!(a, tendrix_seed::msg::Action::Alarm(_)) {
                    println!("ALARM t={} {:?}", now.0, a);
                }
                if let tendrix_seed::msg::Action::CloseValve {
                    valve,
                    reason,
                    ran_s,
                } = a
                {
                    println!("CLOSE t={} {valve} {reason:?} ran={ran_s}", now.0);
                }
            }
        }
        let _ = hub.cambium.absorb(now, &msg);
    }

    moved
}

/// Whether the simulated Stem's outputs match what Heartwood believes.
///
/// This is the condition the whole harness turns on. Terrarium calls the
/// services directly, so a decision and its effect are simultaneous; over a
/// broker they are not. Stepping the world while a command is still in flight
/// leaves the world flowing when Heartwood thinks everything is shut, and
/// Heartwood correctly reads that as a stuck valve (SAF-022) — a lockout the
/// harness invented (DEVELOPMENT.md finding 32).
fn outputs_match_intent(hub: &Hub, sim: &Devsim) -> bool {
    let open: Vec<ValveId> = hub.heartwood.heartwood.open_valves();
    for (index, valve) in hub.valves.iter().enumerate() {
        let wanted = open.contains(valve);
        let output = index as u32 + 1;
        if sim.output_open(output) != wanted {
            return false;
        }
    }
    if sim.output_open(hub.master_output) != hub.heartwood.heartwood.supply_on() {
        return false;
    }
    // And nothing may still be waiting for an acknowledgement. Heartwood's ACK
    // timeout is three seconds; this clock jumps a minute per step, so a
    // command left outstanding across a step looks like a Stem that has gone
    // silent and earns a spurious StemUnreachable.
    hub.heartwood.driver.awaiting_acks() == 0
}

/// Pumps messages until the Stem has caught up with Heartwood, or gives up.
///
/// Waiting on a real condition rather than a timeout is what makes a simulated
/// week deterministic. The earlier version drained until two quiet
/// milliseconds had passed, which looked settled but could finish in the middle
/// of a chain — command out, ack back, action published — and the world would
/// step with a valve in the wrong state.
async fn settle(hub: &mut Hub, sim: &mut Devsim, now: Ts) {
    // Two conditions, and both are needed.
    //
    // *Outputs match* catches a valve command still in flight. On its own it is
    // not enough: a flow reading or an ack in flight changes no output, so a
    // settle that stopped there would return before delivering them — and
    // Heartwood would see a valve open with no flow (a spurious NoFlow latch)
    // and a Stem that never answered (a spurious StemUnreachable). Both were
    // observed before this loop required quiet too.
    //
    // *Quiet rounds* is the general condition: nothing has arrived for several
    // real milliseconds, so nothing is still crossing the broker.
    let mut quiet = 0;
    for _ in 0..1_000 {
        if pump(hub, sim, now).await {
            quiet = 0;
        } else {
            quiet += 1;
            if quiet >= QUIET_ROUNDS && outputs_match_intent(hub, sim) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }
    panic!(
        "the Stem never caught up with Heartwood: heartwood open={:?} supply={} \
         sim outputs open={}",
        hub.heartwood.heartwood.open_valves(),
        hub.heartwood.heartwood.supply_on(),
        sim.open_outputs()
    );
}

/// Runs the hub and devsim for `days` of simulated time.
async fn run_for(hub: &mut Hub, sim: &mut Devsim, days: u64) {
    let mut faults_seen = 0_usize;
    let hub_faults = &mut faults_seen;
    let steps = days * 24 * 60;
    for n in 0..steps {
        let now = sim.now();

        // The order is the whole trick (DEVELOPMENT.md finding 32):
        //
        //   1. let every pending command reach the Stem, so the world is about
        //      to evolve under the valve states the hub actually asked for;
        //   2. step the world;
        //   3. report what happened, and let the services read it;
        //   4. decide.
        //
        // Doing any of this out of order makes the world and the hub disagree,
        // and Heartwood is built to notice exactly that.

        settle(hub, sim, now).await;

        sim.step();
        let after = sim.now();

        publish_all(&hub.devsim_bus, sim.telemetry())
            .await
            .expect("telemetry");
        settle(hub, sim, after).await;

        // Cambium decides every minute; Heartwood ticks every second in
        // production, but once per simulated minute is all that is observable
        // when the step is a minute.
        hub.cambium.tick(&hub.cb_bus, after).await.expect("cambium");
        settle(hub, sim, after).await;
        hub.heartwood
            .tick(&hub.hw_bus, after)
            .await
            .expect("heartwood");
        settle(hub, sim, after).await;

        // Cambium's heartbeat, which Heartwood's watchdog needs (SAF-009).
        if n % 10 == 0 {
            hub.cambium.heartbeat(&hub.cb_bus, after).await;
            settle(hub, sim, after).await;
        }

        if std::env::var("DEVSIM_TRACE").is_ok() && *hub_faults < 30 {
            let open = hub.heartwood.heartwood.open_valves();
            let faulted = hub.heartwood.heartwood.snapshot(after).faulted;
            if !open.is_empty() || !faulted.is_empty() {
                *hub_faults += 1;
                println!(
                    "TRACE t={} open={:?} supply={} flow={:.3} sim_out={} faulted={:?}",
                    after.0,
                    open,
                    hub.heartwood.heartwood.supply_on(),
                    sim.world().flow_lpm(),
                    sim.open_outputs(),
                    faulted,
                );
            }
        }
    }
}

/// The Done-when: a hub driving simulated devices keeps the garden as well as
/// Terrarium does, on no more water.
///
/// The criterion is plant health plus a water ceiling, not a ±10 % match on
/// volume (DEC-024, finding 34). A volume match assumes the distributed hub
/// behaves identically to an in-process simulator, and that equivalence does
/// not survive a message bus: a decision reaches Heartwood a tick later, and
/// with `max_concurrent = 1` that changes which zone wins a watering window.
/// What it changes is *how much water*, not *whether the plants are looked
/// after* — so the test asserts the thing the product is actually about, and
/// keeps a ceiling so a regression towards waste still fails.
#[tokio::test(flavor = "multi_thread")]
async fn a_fortnight_of_hub_and_devsim_keeps_the_garden_on_no_more_water() {
    let port = broker::start().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut hub, mut sim) = setup(port, "balcony-summer", dir.path()).await;

    // The scenario's full length, not an arbitrary week. `balcony-summer` is
    // 14 days containing a 3-day heatwave and three rain events, so a 7-day run
    // compared against a 14-day average is not the same garden — the heatwave
    // lifts Terrarium's mean well above its first week.
    run_for(&mut hub, &mut sim, sc_days()).await;
    // Terrarium's own run of the same scenario and the same logic, in process.
    let sc = scenarios::by_key("balcony-summer").expect("scenario");
    let reference = run_tendrix(&sc);
    if std::env::var("DEVSIM_TRACE").is_ok() {
        for (i, (h, r)) in sim.world().stats.iter().zip(&reference.beds).enumerate() {
            println!(
                "bed {i}: hub={:.2} L dry={} s | terrarium={:.2} L dry={} s",
                h.irrigated_l, h.dry_stress_s, r.irrigated_l, r.dry_stress_s
            );
        }
    }

    // 1. Plant health, per zone. A total would let one parched zone hide
    //    behind three healthy ones, and the person with the dead basil does
    //    not care about the average.
    for (i, (hub_bed, ref_bed)) in sim.world().stats.iter().zip(&reference.beds).enumerate() {
        assert!(
            hub_bed.dry_stress_s <= ref_bed.dry_stress_s,
            "zone {i} was left dry for {} s against Terrarium's {} s",
            hub_bed.dry_stress_s,
            ref_bed.dry_stress_s
        );
        assert!(
            hub_bed.waterlogged_s <= ref_bed.waterlogged_s,
            "zone {i} was waterlogged for {} s against Terrarium's {} s",
            hub_bed.waterlogged_s,
            ref_bed.waterlogged_s
        );
    }

    // 2. No more water than Terrarium, and no more waste. Using *less* is a
    //    good outcome; using more for the same plant health is not.
    let hub_drained: f32 = sim.world().stats.iter().map(|s| s.drained_l).sum();
    let reference_drained: f32 = reference.beds.iter().map(|s| s.drained_l).sum();
    assert!(
        hub_drained <= reference_drained + 0.5,
        "the hub drained {hub_drained:.2} L against Terrarium's {reference_drained:.2} L"
    );

    // 3. And nothing went wrong along the way: an all-quiet fortnight is only
    //    meaningful if the hub was actually healthy while it happened.
    assert!(
        hub.heartwood.heartwood.lockout().is_none(),
        "the hub finished locked out: {:?}",
        hub.heartwood.heartwood.lockout()
    );
    assert!(
        hub.heartwood
            .heartwood
            .snapshot(sim.now())
            .faulted
            .is_empty(),
        "valves finished latched as faulted: {:?}",
        hub.heartwood.heartwood.snapshot(sim.now()).faulted
    );

    let hub_water: f32 = sim.world().stats.iter().map(|s| s.irrigated_l).sum();
    let reference_water: f32 = reference.beds.iter().map(|s| s.irrigated_l).sum();

    println!(
        "hub+devsim: {hub_water:.2} L over {} days; terrarium: {reference_water:.2} L",
        sc.days
    );

    assert!(
        hub_water > 0.0,
        "the hub watered nothing — the services are not talking"
    );
    assert!(
        hub_water <= reference_water,
        "the hub used {hub_water:.2} L against Terrarium's {reference_water:.2} L; \
         using more water for the same plant health is a regression"
    );
    // A floor as well: watering a tenth of what is needed would also keep a
    // short run out of dry stress, and that must not read as success.
    assert!(
        hub_water >= reference_water * 0.5,
        "the hub used only {hub_water:.2} L against Terrarium's {reference_water:.2} L. \
         Plant health passed, but this is far enough below the simulator to mean \
         something changed rather than improved — investigate before relaxing it"
    );

    // And no zone should have been left dry, as in Terrarium's own run.
    let dry: Secs = sim.world().stats.iter().map(|s| s.dry_stress_s).sum();
    assert_eq!(dry, 0, "zones were left too dry for {dry} s");
}

/// Each fault endpoint triggers the alarm it should, end to end.
#[tokio::test(flavor = "multi_thread")]
async fn an_injected_leak_locks_the_hub_out() {
    let port = broker::start().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut hub, mut sim) = setup(port, "balcony-summer", dir.path()).await;

    run_for(&mut hub, &mut sim, 1).await;
    assert!(
        hub.heartwood.heartwood.lockout().is_none(),
        "locked out before any fault was injected"
    );

    sim.inject(Inject::Leak);
    run_for(&mut hub, &mut sim, 2).await;

    assert!(
        hub.heartwood.heartwood.lockout().is_some(),
        "a leak did not lock the hub out (SAF-020)"
    );
    assert!(
        hub.heartwood.heartwood.open_valves().is_empty(),
        "a valve is still open during a lockout"
    );
    assert!(
        !hub.heartwood.heartwood.supply_on(),
        "the supply is still on during a lockout"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_offline_stem_lets_the_lease_close_the_valve() {
    let port = broker::start().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut hub, mut sim) = setup(port, "balcony-summer", dir.path()).await;

    run_for(&mut hub, &mut sim, 1).await;
    sim.inject(Inject::StemOffline);
    run_for(&mut hub, &mut sim, 1).await;

    assert_eq!(
        sim.open_outputs(),
        0,
        "an output is still on after the Stem went offline; the lease did not close it"
    );
    assert!(
        hub.heartwood.heartwood.open_valves().is_empty(),
        "Heartwood still counts a valve as open on an unreachable Stem (HUB-007)"
    );
}

/// SAF-023: a valve that sticks open is caught by close verification.
#[tokio::test(flavor = "multi_thread")]
async fn a_stuck_valve_is_caught() {
    let port = broker::start().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut hub, mut sim) = setup(port, "balcony-summer", dir.path()).await;

    run_for(&mut hub, &mut sim, 1).await;
    sim.inject(Inject::StuckValve);
    run_for(&mut hub, &mut sim, 3).await;

    assert!(
        hub.heartwood.heartwood.lockout().is_some(),
        "a stuck valve was not caught (SAF-023)"
    );
}

/// Nothing should alarm on a healthy garden: a false leak alarm every week
/// would train someone to ignore the real one.
#[tokio::test(flavor = "multi_thread")]
async fn a_healthy_garden_raises_no_lockout() {
    let port = broker::start().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut hub, mut sim) = setup(port, "balcony-summer", dir.path()).await;
    run_for(&mut hub, &mut sim, 3).await;
    assert!(
        hub.heartwood.heartwood.lockout().is_none(),
        "a healthy garden locked out: {:?}",
        hub.heartwood.heartwood.lockout()
    );
    assert_eq!(sim.world().leaked_l, 0.0, "water was spilled with no fault");
}

/// A Guard that has never reported must stop watering (SAF-026). Checked here
/// because it is the one safety rule that depends on devices being *absent*.
#[tokio::test(flavor = "multi_thread")]
async fn watering_needs_at_least_one_live_guard() {
    let port = broker::start().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut hub, mut sim) = setup(port, "balcony-summer", dir.path()).await;

    // Never deliver any Guard telemetry: step the world and tick the services
    // without publishing.
    for _ in 0..(3 * 24 * 60_u64) {
        let now = sim.now();
        hub.cambium.tick(&hub.cb_bus, now).await.expect("cambium");
        settle(&mut hub, &mut sim, now).await;
        hub.heartwood
            .tick(&hub.hw_bus, now)
            .await
            .expect("heartwood");
        settle(&mut hub, &mut sim, now).await;
        sim.step();
    }
    assert_eq!(
        sim.open_outputs(),
        0,
        "watering happened with no Guard ever reporting (SAF-026)"
    );
    let _ = SensorId(0);
}

// ---------------------------------------------------------------------------
// P1-T12 Done-when: a water-now through the local API reaches the hardware
// ---------------------------------------------------------------------------

/// The second Done-when of P1-T12: **water-now via the API opens the fake
/// Stem's valve within 1 s**.
///
/// This is the only test that exercises the whole chain a person's tap travels:
///
/// ```text
/// POST /local/v1/.../water  →  hub/cambium/cmd  →  Cambium
///                           →  hub/cmd          →  Heartwood
///                           →  dev/stem-a/cmd   →  the Stem's output
/// ```
///
/// Every hop is a real message over a real broker, and every service is the
/// one that ships. What it is really protecting is the *shape* of that chain:
/// hub-api must not reach a valve any other way. If someone later "optimises"
/// the API by writing `cambium.db` directly or publishing an `OpenValve`
/// itself, this test still passes — but the ACL (`vein::acl`) refuses it, and
/// Heartwood never applies a limit it should have. So the assertion below is
/// paired with one that the API published to Cambium and nowhere else.
#[tokio::test(flavor = "multi_thread")]
async fn a_water_now_through_the_api_opens_the_valve_within_a_second() {
    use tendrix_cambium_svc::commands::SiteCommand;
    use tendrix_hub_api::{ApiState, Outbox, SiteIdentity, Tokens};

    const TOKEN: &str = "an-e2e-token-long-enough-to-be-real";

    let port = broker::start().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut hub, mut sim) = setup(port, "balcony-summer", dir.path()).await;
    let topics = Topics::new(SITE).expect("site");

    // A day first, so the leak guards are alive and the tank has reported:
    // Heartwood refuses to water without them (SAF-010), and a refusal here
    // would look exactly like the API failing to reach it.
    run_for(&mut hub, &mut sim, 1).await;
    assert!(
        hub.heartwood.heartwood.lockout().is_none(),
        "locked out before the API was used"
    );

    // hub-api, wired as the service would be: its own store and history, and
    // an outbox that goes onto the same broker.
    let sc = scenarios::by_key("balcony-summer").expect("scenario");
    let api_store = tendrix_cambium_svc::Store::open(&dir.path().join("api.db"))
        .await
        .expect("api store");
    for zone in &sc.zones {
        api_store.save_zone(zone).await.expect("zone");
    }
    let rings = tendrix_rings::Rings::open(&dir.path().join("rings.db"))
        .await
        .expect("rings");
    let (outbox, mut outbox_rx) = Outbox::new();
    let state = ApiState::new(
        SiteIdentity {
            id: SITE.to_owned(),
            name: "Balcony".to_owned(),
            lat: 37.56,
            lon: 126.98,
            utc_offset_s: 0,
        },
        api_store,
        rings,
        Tokens::with(&[TOKEN]),
        outbox,
        std::sync::Arc::new(tendrix_hub_common::SystemClock),
    )
    .expect("api state");

    let zone = sc.zones.first().expect("a zone").id;
    let valve = sc.zones.first().expect("a zone").valve;
    assert!(
        !sim.output_open(output_for(&hub, valve)),
        "the valve was already open before the request"
    );

    // The request a phone would make.
    let started = std::time::Instant::now();
    let request = axum::http::Request::builder()
        .method(axum::http::Method::POST)
        .uri(format!("/local/v1/sites/{SITE}/zones/{}/water", zone.0))
        .header(axum::http::header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(axum::http::header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(r#"{"duration_s":300}"#))
        .expect("request");
    let response = tower::ServiceExt::oneshot(tendrix_hub_api::router(state.clone()), request)
        .await
        .expect("response");
    assert_eq!(
        response.status(),
        axum::http::StatusCode::ACCEPTED,
        "the API refused a valid water-now"
    );

    // What it published, and *only* what it published. hub-api may write
    // `hub/cambium/cmd` and `hub/cmd`; anything else is a shortcut past the
    // rules engine, and the broker would refuse it in production (SAF-033).
    let published = outbox_rx.drain();
    assert_eq!(
        published.len(),
        1,
        "expected one message, got {published:?}"
    );
    let sent = published.first().expect("a message");
    assert_eq!(
        sent.topic,
        topics.cambium_cmd(),
        "hub-api published somewhere it has no business writing"
    );

    // Put it on the bus the way the service task would, then let Cambium act.
    let api_bus = bus(port, "hub-api").await;
    api_bus
        .publish_raw(&sent.topic, sent.payload.clone(), Qos::AtLeastOnce, false)
        .await
        .expect("publish");

    let now = sim.now();
    let mut opened = false;
    for _ in 0..1_000 {
        // Cambium reads its command topic in the same loop as everything else.
        while let Some(msg) = hub.cb_inbox.try_recv() {
            if let Some(command) = tendrix_cambium_svc::service::command_from(&topics, &msg) {
                assert!(
                    matches!(command, SiteCommand::WaterNow { .. }),
                    "the API sent {command:?}, not a water-now"
                );
                hub.cambium
                    .apply(&hub.cb_bus, now, command)
                    .await
                    .expect("cambium applies the command");
            } else {
                let _ = hub.cambium.absorb(now, &msg);
            }
        }
        pump(&mut hub, &mut sim, now).await;
        if sim.output_open(output_for(&hub, valve)) {
            opened = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }

    let took = started.elapsed();
    assert!(
        opened,
        "the valve never opened: heartwood open={:?} supply={} sim outputs={}",
        hub.heartwood.heartwood.open_valves(),
        hub.heartwood.heartwood.supply_on(),
        sim.open_outputs()
    );
    assert!(
        took < Duration::from_secs(1),
        "a water-now took {took:?} to reach the valve; HUB-060's budget is 1 s"
    );
}

/// Which Stem output a valve is wired to, as `setup` wired them.
fn output_for(hub: &Hub, valve: ValveId) -> u32 {
    hub.valves
        .iter()
        .position(|v| *v == valve)
        .map(|i| i as u32 + 1)
        .expect("the valve is wired to an output")
}

// ---------------------------------------------------------------------------
// P1-T13 Done-when: a flow test against devsim lands within ±5 %
// ---------------------------------------------------------------------------

/// `trowel flow-test <zone>` measures a zone and writes `expected_lpm`
/// (HUB-071), and the number has to be right to within ±5 %.
///
/// Why that tolerance is not arbitrary: SAF-025 scales Heartwood's flow
/// thresholds by `expected_lpm`. Too high and a blocked line still looks like
/// it is flowing, so SAF-024's no-flow latch never fires. Too low and every
/// ordinary run trips an unexpected-flow alarm and locks the hub out. The
/// simulated bed's `drip_lpm` is the truth the measurement is checked against.
///
/// Trowel is also not allowed to open the valve itself. It publishes a
/// `WaterNow` on `hub/cambium/cmd` and the water arrives because Cambium and
/// Heartwood agreed to it — the same path the app takes (SAF-033).
#[tokio::test(flavor = "multi_thread")]
async fn a_flow_test_against_devsim_measures_the_zone_within_five_percent() {
    use tendrix_cambium_svc::service::command_from;
    use tendrix_trowel::flow::{self, Measurement};

    let port = broker::start().await;
    let dir = tempfile::tempdir().expect("tempdir");
    // Five seconds a step: a 60 s flow test needs more than one reading, and
    // 5 s is what a Stem reports flow at while an output is on (FW-056).
    let (mut hub, mut sim) = setup_with_step(port, "balcony-summer", dir.path(), 5).await;
    let topics = Topics::new(SITE).expect("site");
    let sc = scenarios::by_key("balcony-summer").expect("scenario");

    // Warm up first, so the guards are alive and the tank has reported.
    // Heartwood refuses to water without them (SAF-010), and that refusal
    // would read here as a flow meter that never saw anything.
    run_for(&mut hub, &mut sim, 1).await;

    let zone = sc.zones.first().expect("a zone").id;
    let valve = sc.zones.first().expect("a zone").valve;
    let truth = sc.beds.first().expect("a bed").drip_lpm;
    let output = output_for(&hub, valve);

    // Trowel's own request, byte for byte.
    let opened_at = sim.now();
    let api_bus = bus(port, "trowel").await;
    api_bus
        .publish_raw(
            &topics.cambium_cmd(),
            flow::water_request(zone, opened_at, flow::RUN_S),
            Qos::AtLeastOnce,
            false,
        )
        .await
        .expect("publish");

    // Collect flow telemetry while the zone runs. The clock steps a minute at
    // a time, so the run is one step; the samples come from the Stem's flow
    // reports, decoded by Trowel's own `sample_from`.
    let mut samples = Vec::new();
    let mut flow_inbox = api_bus
        .subscribe(&topics.any_device_telemetry(), Qos::AtLeastOnce)
        .await
        .expect("subscribe");

    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let mut simulated = opened_at;
    while samples.len() < 12 && std::time::Instant::now() < deadline {
        while let Some(msg) = hub.cb_inbox.try_recv() {
            if let Some(command) = command_from(&topics, &msg) {
                hub.cambium
                    .apply(&hub.cb_bus, simulated, command)
                    .await
                    .expect("cambium applies the request");
            } else {
                let _ = hub.cambium.absorb(simulated, &msg);
            }
        }
        pump(&mut hub, &mut sim, simulated).await;

        if sim.output_open(output) {
            // One reporting interval of water.
            sim.step();
            simulated = sim.now();
            publish_all(&hub.devsim_bus, sim.telemetry())
                .await
                .expect("telemetry");
        }
        while let Some(msg) = flow_inbox.try_recv() {
            if let Some(s) = flow::sample_from(&topics, &msg, simulated) {
                samples.push(s);
            }
        }
        // Heartwood still has to renew the lease and close the valve when the
        // run is up; without its tick this would be a flow test the hub was
        // not supervising.
        hub.heartwood
            .tick(&hub.hw_bus, simulated)
            .await
            .expect("heartwood");
        pump(&mut hub, &mut sim, simulated).await;
        tokio::time::sleep(Duration::from_millis(2)).await;
    }

    let measurement = flow::measure(&samples, opened_at);
    let Measurement::Measured { lpm, .. } = measurement else {
        panic!(
            "the flow test was inconclusive against a healthy simulated line: \
             {measurement} ({} samples, zone {zone} on output {output})",
            samples.len()
        );
    };

    let error = (lpm - truth).abs() / truth;
    assert!(
        error <= 0.05,
        "measured {lpm:.3} L/min against a true {truth:.3} — {:.1} % out, \
         and `expected_lpm` scales Heartwood's flow thresholds (SAF-025)",
        error * 100.0
    );

    // And the measurement is written where Heartwood will read it.
    let config = format!(
        "supply = \"mains_master\"\n\n[[valve]]\nid = {}\nstem = \"stem-a\"\noutput = {output}\n\n[master]\nstem = \"stem-a\"\noutput = 99\n",
        valve.0
    );
    let written = flow::set_expected_lpm(&config, valve, lpm).expect("write");
    let parsed = tendrix_hub_common::config::parse_heartwood(&written).expect("valid");
    let stored = parsed
        .config
        .expected_lpm
        .get(&valve)
        .copied()
        .expect("expected_lpm was not written");
    assert!(
        (stored - lpm).abs() < 0.01,
        "wrote {lpm}, read back {stored}"
    );
}

// ---------------------------------------------------------------------------
// HUB-010: a reload waits for the valve to close
// ---------------------------------------------------------------------------

/// Rule 3 of HUB-010, which only a hub with a genuinely open valve can test.
///
/// The valve map can change between versions of `heartwood.toml`, so applying
/// one mid-run would leave Heartwood's idea of what is open disagreeing with
/// the hardware — the exact condition SAF-022 and SAF-023 exist to notice.
/// A hub that reloaded while watering would be manufacturing its own alarms.
#[tokio::test(flavor = "multi_thread")]
async fn a_configuration_reload_waits_for_the_valve_to_close() {
    use tendrix_cambium_svc::service::command_from;
    use tendrix_hub_common::config::parse_heartwood;
    use tendrix_trowel::flow;

    let port = broker::start().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut hub, mut sim) = setup_with_step(port, "balcony-summer", dir.path(), 5).await;
    let topics = Topics::new(SITE).expect("site");
    let sc = scenarios::by_key("balcony-summer").expect("scenario");

    run_for(&mut hub, &mut sim, 1).await;

    let zone = sc.zones.first().expect("a zone").id;
    let valve = sc.zones.first().expect("a zone").valve;
    let output = output_for(&hub, valve);
    let before = hub.heartwood.heartwood.config().max_run_s;

    // The same wiring the hub is already running, with one limit changed —
    // so that "was it applied?" is a single number.
    let mut toml = format!(
        "supply = \"mains_master\"\nmax_run_s = {}\nmax_daily_s = 7200\nmax_concurrent = 1\n",
        before + 123
    );
    for (i, z) in sc.zones.iter().enumerate() {
        toml.push_str(&format!(
            "\n[[valve]]\nid = {}\nstem = \"{STEM}\"\noutput = {}\n",
            z.valve.0,
            i + 1
        ));
    }
    toml.push_str(&format!(
        "\n[master]\nstem = \"{STEM}\"\noutput = {}\n",
        sc.beds.len() + 1
    ));
    let new_setup = parse_heartwood(&toml).expect("the new configuration is valid");

    // Start watering.
    let api_bus = bus(port, "reload-driver").await;
    api_bus
        .publish_raw(
            &topics.cambium_cmd(),
            flow::water_request(zone, sim.now(), flow::RUN_S),
            Qos::AtLeastOnce,
            false,
        )
        .await
        .expect("publish");

    // Hand the command to Cambium before anything else touches the inbox.
    // `pump` drains this same inbox into `Cambium::absorb`, which ignores
    // the command topic — so a single `settle` between the publish and this
    // loop is enough to swallow the water-now and leave the test watching a
    // hub that was never asked to do anything.
    let mut delivered = false;
    for _ in 0..500 {
        while let Some(msg) = hub.cb_inbox.try_recv() {
            if let Some(command) = command_from(&topics, &msg) {
                hub.cambium
                    .apply(&hub.cb_bus, sim.now(), command)
                    .await
                    .expect("cambium applies the request");
                delivered = true;
            } else {
                let _ = hub.cambium.absorb(sim.now(), &msg);
            }
        }
        if delivered {
            break;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert!(delivered, "Cambium never received the water-now");

    let mut asked = false;
    let mut deferred_at_least_once = false;
    let mut applied = false;
    let deadline = std::time::Instant::now() + Duration::from_secs(90);

    while std::time::Instant::now() < deadline {
        let now = sim.now();

        // Commands first, and *before* `settle`. `pump` drains this same
        // inbox straight into `Cambium::absorb`, which ignores anything on
        // the command topic — so settling first silently eats the water-now
        // and nothing ever opens.
        while let Some(msg) = hub.cb_inbox.try_recv() {
            if let Some(command) = command_from(&topics, &msg) {
                hub.cambium
                    .apply(&hub.cb_bus, now, command)
                    .await
                    .expect("cambium applies the request");
            } else {
                let _ = hub.cambium.absorb(now, &msg);
            }
        }

        // Then let the hub and the simulated hardware agree before looking
        // at either: without this the test samples a close that is still
        // crossing the broker and sees Heartwood "quiet" while an output is
        // open — the skew findings 32 and 33 are about.
        settle(&mut hub, &mut sim, now).await;

        // Heartwood's own view is what the rule turns on, and after `settle`
        // the hardware agrees with it.
        let watering = !hub.heartwood.heartwood.open_valves().is_empty();
        if watering {
            assert!(
                sim.output_open(output),
                "Heartwood believes valve {valve} is open but the Stem's \
                 output {output} is not"
            );
        }

        if watering && !asked {
            hub.heartwood.request_reload(new_setup.clone());
            asked = true;
        }

        if asked {
            let _ = hub.heartwood.poll_reload(now);
            let now_applied = hub.heartwood.heartwood.config().max_run_s != before;
            if watering {
                assert!(
                    !now_applied,
                    "the configuration was applied while valve {valve} was open — \
                     the valve map can change, and Heartwood would stop agreeing \
                     with the hardware (HUB-010)"
                );
                deferred_at_least_once = true;
            } else if now_applied {
                assert_eq!(
                    sim.open_outputs(),
                    0,
                    "the reload was applied while the Stem still had outputs open"
                );
                applied = true;
                break;
            }
        }

        sim.step();
        let after = sim.now();
        publish_all(&hub.devsim_bus, sim.telemetry())
            .await
            .expect("telemetry");
        settle(&mut hub, &mut sim, after).await;
        hub.cambium.tick(&hub.cb_bus, after).await.expect("cambium");
        settle(&mut hub, &mut sim, after).await;
        hub.heartwood
            .tick(&hub.hw_bus, after)
            .await
            .expect("heartwood");
        settle(&mut hub, &mut sim, after).await;
    }

    // Both halves, or the test proves only that nothing happened.
    assert!(
        asked,
        "no valve ever opened, so the deferral was never exercised"
    );
    assert!(
        deferred_at_least_once,
        "the reload was never observed waiting while the valve was open"
    );
    assert!(
        applied,
        "the reload was deferred and then never applied once the valve closed"
    );
    assert_eq!(
        hub.heartwood.heartwood.config().max_run_s,
        before + 123,
        "the applied configuration is not the one that was requested"
    );
}
