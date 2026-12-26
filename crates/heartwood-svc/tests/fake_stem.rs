//! Heartwood against a fake Stem (P1-T08 Done-when, HUB-005…007, SAF-010).
//!
//! The driver's timing is unit-tested in `driver.rs`; this file checks the
//! service actually wires it to a broker — that commands land on
//! `dev/<stem>/cmd`, that acks come back through, and that a restart mid-run
//! behaves. A unit test cannot catch a command published to the wrong topic.

// Test-harness helpers: `allow-expect-in-tests` and friends only cover `#[test]`
// functions, not the helpers they call.
#![allow(clippy::expect_used, clippy::panic)]

use std::time::Duration;

use prost::Message as _;
use tendrix_genome::v1;
use tendrix_heartwood::Event;
use tendrix_heartwood_svc::service::{Service, SilentAlarm};
use tendrix_heartwood_svc::state::{Restored, StateFile};
use tendrix_hub_common::bus::{Bus, BusConfig, Inbox, Incoming, Qos};
use tendrix_hub_common::{config, Topics};
use tendrix_seed::msg::{Command, CommandSource};
use tendrix_seed::time::{Ts, MINUTE};
use tendrix_seed::{SensorId, ValveId};

mod broker;

const PATIENCE: Duration = Duration::from_secs(10);
const SITE: &str = "home-1";

const SETUP: &str = r#"
supply = "mains_master"
guards = [50]
[[valve]]
id = 1
stem = "stem-a"
output = 1
[master]
stem = "stem-a"
output = 7
"#;

async fn bus(port: u16, id: &str) -> Bus {
    Bus::connect(BusConfig {
        client_id: id.to_owned(),
        host: "127.0.0.1".to_owned(),
        port,
        keep_alive: Duration::from_secs(5),
        credentials: None,
    })
    .await
    .expect("connect")
}

/// A Stem that listens on its command topic. It does not answer unless asked:
/// the tests decide when it is healthy and when it has gone quiet.
async fn fake_stem(port: u16, topics: &Topics) -> Inbox {
    let b = bus(port, "fake-stem").await;
    b.subscribe(&topics.device_cmd("stem-a"), Qos::AtLeastOnce)
        .await
        .expect("stem subscribes")
}

async fn next_command(inbox: &mut Inbox) -> v1::ValveCommand {
    let msg = tokio::time::timeout(PATIENCE, inbox.recv())
        .await
        .expect("a valve command should arrive")
        .expect("bus open");
    v1::ValveCommand::decode(msg.payload.as_slice()).expect("decode ValveCommand")
}

fn service(dir: &std::path::Path, topics: &Topics) -> (Service, StateFile) {
    let setup = config::parse_heartwood(SETUP).expect("config");
    let state = StateFile::at(dir.join("heartwood.state"));
    let Restored::Fresh { heartwood } =
        state.restore(setup.config.clone(), Ts(0)).expect("restore")
    else {
        panic!("expected a fresh start");
    };
    (
        Service::new(
            heartwood,
            &setup,
            state.clone(),
            topics.clone(),
            Box::new(SilentAlarm),
        ),
        state,
    )
}

/// Everything Heartwood needs before it will open anything: a live Guard, a
/// fresh temperature and a heartbeat from Cambium.
async fn warm_up(svc: &mut Service, b: &Bus, now: Ts) {
    for e in [
        Event::GuardHeartbeat {
            sensor: SensorId(50),
        },
        Event::AirTemp { c: 20.0 },
        Event::EngineHeartbeat,
    ] {
        svc.handle(b, now, e).await.expect("warm up");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_open_command_reaches_the_stem_with_a_lease() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let mut stem = fake_stem(port, &topics).await;
    let b = bus(port, "heartwood").await;
    let (mut svc, _state) = service(dir.path(), &topics);

    let now = Ts(1_000);
    warm_up(&mut svc, &b, now).await;
    svc.handle(
        &b,
        now,
        Event::Command(Command::OpenValve {
            valve: ValveId(1),
            duration_s: 5 * MINUTE,
            source: CommandSource::Automation,
        }),
    )
    .await
    .expect("open");

    // The supply opens before the zone valve (SAF-005), so two commands.
    let first = next_command(&mut stem).await;
    let second = next_command(&mut stem).await;
    assert_eq!(first.output, 7, "the master must open first (SAF-005)");
    assert_eq!(second.output, 1, "then the zone valve");
    for c in [&first, &second] {
        assert!(c.open);
        assert_eq!(c.lease_s, 90, "HUB-005");
    }
    assert!(second.seq > first.seq, "seq must increase (PRO-021)");
}

/// Every action is published to `hub/action` before the hardware moves
/// (HUB-003), so nothing can happen that no other service saw.
#[tokio::test(flavor = "multi_thread")]
async fn actions_are_published_for_the_rest_of_the_hub() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");

    let watcher = bus(port, "cambium").await;
    let mut actions = watcher
        .subscribe(&topics.hub_action(), Qos::AtLeastOnce)
        .await
        .expect("subscribe");

    let b = bus(port, "heartwood-2").await;
    let (mut svc, _state) = service(dir.path(), &topics);
    let now = Ts(1_000);
    warm_up(&mut svc, &b, now).await;
    svc.handle(
        &b,
        now,
        Event::Command(Command::OpenValve {
            valve: ValveId(1),
            duration_s: 5 * MINUTE,
            source: CommandSource::Automation,
        }),
    )
    .await
    .expect("open");

    let msg = tokio::time::timeout(PATIENCE, actions.recv())
        .await
        .expect("an action should be published")
        .expect("bus open");
    assert_eq!(msg.topic, topics.hub_action());
    msg.action().expect("the action must decode");
}

/// HUB-005: an open valve is renewed, so the Stem's lease never lapses while
/// Heartwood still wants it open.
#[tokio::test(flavor = "multi_thread")]
async fn an_open_valve_is_renewed_over_the_bus() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let mut stem = fake_stem(port, &topics).await;
    let b = bus(port, "heartwood-3").await;
    let (mut svc, _state) = service(dir.path(), &topics);

    let t0 = Ts(1_000);
    warm_up(&mut svc, &b, t0).await;
    svc.handle(
        &b,
        t0,
        Event::Command(Command::OpenValve {
            valve: ValveId(1),
            duration_s: 10 * MINUTE,
            source: CommandSource::Automation,
        }),
    )
    .await
    .expect("open");

    // Acknowledge both opens so nothing is a retry.
    for _ in 0..2 {
        let c = next_command(&mut stem).await;
        ack(&b, &topics, c.seq, c.output, true).await;
    }

    // A tick 30 s later must renew.
    svc.tick(&b, Ts(1_030)).await.expect("tick");
    let renewal = next_command(&mut stem).await;
    assert!(renewal.open, "the renewal must keep the output on");
    assert_eq!(renewal.lease_s, 90);
}

async fn ack(b: &Bus, topics: &Topics, seq: u64, output: u32, is_open: bool) {
    let ack = v1::ValveAck {
        at: 0,
        seq,
        output,
        is_open,
        fault: None,
    };
    b.publish_raw(
        &topics.device_ack("stem-a"),
        ack.encode_to_vec(),
        Qos::AtLeastOnce,
        false,
    )
    .await
    .expect("publish ack");
}

/// HUB-007: a Stem that stops answering is reported, and Heartwood stops
/// counting the valve as open. The lease closes it physically.
#[tokio::test(flavor = "multi_thread")]
async fn a_silent_stem_is_reported_and_the_valve_is_given_up() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let _stem = fake_stem(port, &topics).await; // listens, never acks
    let b = bus(port, "heartwood-4").await;
    let (mut svc, _state) = service(dir.path(), &topics);

    let t0 = Ts(1_000);
    warm_up(&mut svc, &b, t0).await;
    svc.handle(
        &b,
        t0,
        Event::Command(Command::OpenValve {
            valve: ValveId(1),
            duration_s: 10 * MINUTE,
            source: CommandSource::Automation,
        }),
    )
    .await
    .expect("open");
    assert!(
        !svc.heartwood.open_valves().is_empty(),
        "setup: the valve should be open"
    );

    // Tick past the retries without ever acking.
    for step in 1..=12_u64 {
        svc.tick(&b, Ts(1_000 + step * 4)).await.expect("tick");
    }
    assert!(
        svc.heartwood.open_valves().is_empty(),
        "a valve on a silent Stem is still counted as open"
    );
}

/// SAF-010: a restart mid-run comes back with nothing open and the spent
/// budget intact.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_mid_run_reopens_nothing_and_keeps_the_budget() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let b = bus(port, "heartwood-5").await;
    let setup = config::parse_heartwood(SETUP).expect("config");

    // Run a valve for four minutes, then "crash".
    let (mut svc, state) = service(dir.path(), &topics);
    let t0 = Ts(1_000);
    warm_up(&mut svc, &b, t0).await;
    svc.handle(
        &b,
        t0,
        Event::Command(Command::OpenValve {
            valve: ValveId(1),
            duration_s: 10 * MINUTE,
            source: CommandSource::Automation,
        }),
    )
    .await
    .expect("open");
    let crash_at = Ts(1_000 + 4 * MINUTE);
    svc.handle(&b, crash_at, Event::Tick).await.expect("tick");
    drop(svc);

    // Come back.
    let restored = state
        .restore(setup.config.clone(), Ts(crash_at.0 + 5))
        .expect("restore");
    let Restored::Resumed { heartwood, .. } = restored else {
        panic!("expected a resumed hub");
    };
    assert!(
        heartwood.open_valves().is_empty(),
        "a valve came back open after a restart"
    );
    assert!(!heartwood.supply_on(), "the supply came back on");

    let used = heartwood
        .snapshot(Ts(crash_at.0 + 5))
        .usage
        .iter()
        .find(|u| u.valve == ValveId(1))
        .map(|u| u.used_s)
        .unwrap_or(0);
    assert!(
        used >= 4 * MINUTE,
        "the spent budget was forgotten: {used} s charged, expected at least {}",
        4 * MINUTE
    );
}

/// The lockout must survive too, or a restart is a way to clear one.
#[tokio::test(flavor = "multi_thread")]
async fn a_leak_lockout_survives_a_restart() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let b = bus(port, "heartwood-6").await;
    let setup = config::parse_heartwood(SETUP).expect("config");

    let (mut svc, state) = service(dir.path(), &topics);
    let t0 = Ts(1_000);
    warm_up(&mut svc, &b, t0).await;
    svc.handle(
        &b,
        t0,
        Event::Leak {
            sensor: SensorId(1),
            wet: true,
        },
    )
    .await
    .expect("leak");
    assert!(svc.heartwood.lockout().is_some(), "setup: should be locked");
    drop(svc);

    let Restored::Resumed { heartwood, .. } =
        state.restore(setup.config, Ts(2_000)).expect("restore")
    else {
        panic!("expected a resumed hub");
    };
    assert!(
        heartwood.lockout().is_some(),
        "the lockout was cleared by a restart"
    );
}

/// CLD-031, over the bus: the answer carries the id the command came with,
/// and a command nobody is waiting on gets none.
#[tokio::test(flavor = "multi_thread")]
async fn a_command_with_an_id_is_answered_under_that_id() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let mut outcomes = bus(port, "pollen")
        .await
        .subscribe(&topics.outcome(), Qos::AtLeastOnce)
        .await
        .expect("subscribe");
    let b = bus(port, "heartwood-3").await;
    let (mut svc, _state) = service(dir.path(), &topics);
    let now = Ts(1_000);
    warm_up(&mut svc, &b, now).await;

    let open = |id: &str| Incoming {
        topic: topics.hub_cmd(),
        payload: v1::Command {
            command_id: id.to_owned(),
            ..v1::Command::from(Command::OpenValve {
                valve: ValveId(1),
                duration_s: 5 * MINUTE,
                source: CommandSource::User,
            })
        }
        .encode_to_vec(),
    };
    // Opens the valve; automation's own command, so nobody is told.
    svc.receive(&b, now, &open("")).await.expect("automation");
    // The same valve, asked for by a person while it is already open.
    svc.receive(&b, now, &open("cmd-1")).await.expect("person");

    let msg = tokio::time::timeout(PATIENCE, outcomes.recv())
        .await
        .expect("an outcome should be published")
        .expect("bus open");
    let got = v1::CommandOutcome::decode(msg.payload.as_slice()).expect("decode");
    assert_eq!(got.command_id, "cmd-1");
    assert!(!got.ok);
    assert_eq!(got.reason.as_deref(), Some("already_open"));
}
