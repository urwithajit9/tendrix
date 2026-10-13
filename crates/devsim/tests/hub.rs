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

const SITE: &str = "home-1";
const STEM: &str = "stem-a";
const STEP_S: Secs = MINUTE;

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
}

async fn setup(port: u16, scenario_key: &str, dir: &std::path::Path) -> (Hub, Devsim) {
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

    let sim = Devsim::from_scenario(&sc, topics.clone(), STEM, STEP_S);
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
        },
        sim,
    )
}

/// Lets every queued message be delivered and acted on.
///
/// The services are driven by hand rather than by their own loops, so the test
/// controls time. Draining between steps is what keeps a simulated week
/// deterministic instead of a race.
async fn drain(hub: &mut Hub, sim: &mut Devsim, now: Ts) {
    // Messages genuinely round-trip through the broker, so a yield is not
    // enough to see them — `try_recv` would report an empty inbox and the step
    // would end with the valve command still in flight. Two consecutive quiet
    // rounds, each after a real millisecond, is the cheapest reliable way to
    // know everything has landed. Getting this wrong cost an afternoon: the
    // command arrived a step late, flow appeared a step after that, and the
    // no-flow detector fired at exactly its grace period
    // (DEVELOPMENT.md finding 32).
    let mut quiet_rounds = 0;
    for _ in 0..40 {
        let mut moved = false;
        tokio::time::sleep(Duration::from_millis(1)).await;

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
            let _ = hub.cambium.absorb(now, &msg);
        }

        if moved {
            quiet_rounds = 0;
        } else {
            quiet_rounds += 1;
            if quiet_rounds >= 2 {
                break;
            }
        }
    }
}

/// Runs the hub and devsim for `days` of simulated time.
async fn run_for(hub: &mut Hub, sim: &mut Devsim, days: u64) {
    let steps = days * 24 * 60;
    for n in 0..steps {
        let now = sim.now();

        // Order matters, and getting it wrong is subtle: the services act, the
        // world then evolves under those valve states, and only then do the
        // devices report what happened. Publishing telemetry *before* stepping
        // makes every reading one step stale — and a one-step-stale flow
        // reading while a valve is open is exactly what the no-flow detector
        // is looking for, so every zone latches as faulted on its first run
        // (DEVELOPMENT.md finding 32).

        // Cambium decides every minute; Heartwood ticks every second in
        // production, but once per simulated minute is enough here — the step
        // is a minute, so nothing finer is observable.
        hub.cambium.tick(&hub.cb_bus, now).await.expect("cambium");
        drain(hub, sim, now).await;
        hub.heartwood
            .tick(&hub.hw_bus, now)
            .await
            .expect("heartwood");
        drain(hub, sim, now).await;
        // One more, so a valve opened by that tick is applied by the Stem
        // before the world evolves under it.
        drain(hub, sim, now).await;

        // Cambium's heartbeat, which Heartwood's watchdog needs (SAF-009).
        if n % 10 == 0 {
            hub.cambium.heartbeat(&hub.cb_bus, now).await;
            drain(hub, sim, now).await;
        }

        sim.step();

        // Devices report the world as it now is.
        publish_all(&hub.devsim_bus, sim.telemetry())
            .await
            .expect("telemetry");
        drain(hub, sim, sim.now()).await;
    }
}

/// The Done-when: a week of hub + devsim must water like Terrarium does.
///
/// **Currently failing, and the cause is this harness rather than the hub**
/// (DEVELOPMENT.md finding 32). The loop lets a close command lag one
/// simulated step behind the world, so the world is still flowing when
/// Heartwood believes every valve is shut — which is precisely what close
/// verification exists to detect (SAF-022, DEC-017). The hub locks out on
/// `UnexpectedFlow` and waters about a tenth of what Terrarium does. The fix is
/// to apply every pending command before stepping the world; left failing
/// rather than hidden, because the number it reports is the one that matters.
#[tokio::test(flavor = "multi_thread")]
async fn a_week_of_hub_and_devsim_matches_terrarium() {
    let port = broker::start().await;
    let dir = tempfile::tempdir().expect("tempdir");
    let (mut hub, mut sim) = setup(port, "balcony-summer", dir.path()).await;

    run_for(&mut hub, &mut sim, 7).await;
    // Terrarium's own run of the same scenario and the same logic, in process.
    let sc = scenarios::by_key("balcony-summer").expect("scenario");
    let reference = run_tendrix(&sc);

    let hub_water: f32 = sim.world().stats.iter().map(|s| s.irrigated_l).sum();
    // Terrarium runs the full 14 days; compare the rate rather than the total.
    let reference_water: f32 = reference.beds.iter().map(|s| s.irrigated_l).sum();
    let reference_per_day = reference_water / sc.days as f32;
    let hub_per_day = hub_water / 7.0;

    println!(
        "hub+devsim: {hub_per_day:.2} L/day over 7 days; terrarium: {reference_per_day:.2} L/day over {} days",
        sc.days
    );

    assert!(
        hub_water > 0.0,
        "the hub watered nothing in a week — the services are not talking"
    );
    let ratio = hub_per_day / reference_per_day;
    assert!(
        (0.9..=1.1).contains(&ratio),
        "hub+devsim used {hub_per_day:.2} L/day against Terrarium's \
         {reference_per_day:.2} L/day (ratio {ratio:.2}); the Done-when allows ±10 %"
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
        drain(&mut hub, &mut sim, now).await;
        hub.heartwood
            .tick(&hub.hw_bus, now)
            .await
            .expect("heartwood");
        drain(&mut hub, &mut sim, now).await;
        sim.step();
    }
    assert_eq!(
        sim.open_outputs(),
        0,
        "watering happened with no Guard ever reporting (SAF-026)"
    );
    let _ = SensorId(0);
}
