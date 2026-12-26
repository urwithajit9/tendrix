//! What Mosquitto actually refuses (P1-T07 Done-when, SAF-001, PRO-030…033).
//!
//! `tests/acl.rs` checks the *model*. This file checks the *enforcement*, by
//! running a real broker with the generated configuration and trying to break
//! the rules. Only this file can fail in the way that matters: a rule that reads
//! correctly but is not applied — a typo'd `acl_file` path, a missing
//! `per_listener_settings`, an ACL Mosquitto parses differently than we assumed.
//!
//! It also cross-checks the two: every (principal, topic, access) in the matrix
//! must get the same verdict from `Acl::allows` as from the broker, so the fast
//! model tests cannot drift from reality.
//!
//! **Requires the `mosquitto` binary.** On Debian or Ubuntu:
//!
//! ```sh
//! sudo apt install mosquitto
//! ```
//!
//! The tests fail with that message rather than skipping. A test that quietly
//! passes when its dependency is absent proves nothing (DEVELOPMENT.md finding
//! 14), and this file is the traceability entry for SAF-001.

// Test-harness helpers: `allow-expect-in-tests` and friends only cover `#[test]`
// functions, not the helpers they call.
#![allow(clippy::expect_used, clippy::panic)]

use std::time::Duration;

use tendrix_vein::acl::{Access, Acl, Principal, Service};

mod mosquitto;

use mosquitto::{Broker, Outcome};

const SITE: &str = "home-1";

/// Long enough for a local broker to answer, short enough that a hang fails.
const PATIENCE: Duration = Duration::from_secs(10);

fn acl() -> Acl {
    Acl::for_site(SITE).expect("site id")
}

// ---------------------------------------------------------------------------
// The three cases the task names
// ---------------------------------------------------------------------------

/// SAF-001, the central one. Cambium is the service that decides watering, so if
/// anything is going to try to shortcut Heartwood it is this. The broker must
/// refuse.
#[tokio::test(flavor = "multi_thread")]
async fn cambium_cannot_publish_a_valve_command() {
    let broker = Broker::start(SITE).await;
    let acl = acl();
    let topic = acl.topics().device_cmd("stem-7c21");

    let outcome = broker
        .try_publish(&Principal::Service(Service::Cambium), &topic)
        .await;
    assert_eq!(
        outcome,
        Outcome::Refused,
        "Cambium published to {topic}: SAF-001 is not enforced"
    );

    // And Heartwood must still be able to, or the hub cannot water at all.
    let outcome = broker
        .try_publish(&Principal::Service(Service::Heartwood), &topic)
        .await;
    assert_eq!(
        outcome,
        Outcome::Allowed,
        "Heartwood cannot command a Stem: nothing would ever water"
    );
}

/// PRO-031. A compromised Root must not be able to forge a Guard's report; a
/// "leak sensor dry" message is a step towards clearing a lockout.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_cannot_publish_to_another_devices_topics() {
    let broker = Broker::start(SITE).await;
    let acl = acl();
    let t = acl.topics();
    let root = Principal::Device("root-3f9a".to_owned());

    assert_eq!(
        broker
            .try_publish(&root, &t.device_telemetry("root-3f9a"))
            .await,
        Outcome::Allowed,
        "a device must be able to publish its own telemetry"
    );
    for foreign in [
        t.device_telemetry("guard-01"),
        t.device_info("guard-01"),
        t.device_ack("stem-7c21"),
        t.device_cmd("stem-7c21"),
    ] {
        assert_eq!(
            broker.try_publish(&root, &foreign).await,
            Outcome::Refused,
            "root-3f9a published to {foreign}"
        );
    }
}

/// PRO-033.
#[tokio::test(flavor = "multi_thread")]
async fn an_anonymous_client_is_rejected() {
    let broker = Broker::start(SITE).await;
    assert_eq!(
        broker.try_connect_anonymous().await,
        Outcome::Refused,
        "the broker accepted a client with no credentials"
    );
}

/// A correct username with the wrong token must be refused too — otherwise the
/// ACL's notion of identity means nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_token_is_rejected() {
    let broker = Broker::start(SITE).await;
    assert_eq!(
        broker
            .try_connect_with("heartwood", "not-the-right-token")
            .await,
        Outcome::Refused,
        "the broker accepted heartwood with a wrong token"
    );
}

// ---------------------------------------------------------------------------
// Model against reality
// ---------------------------------------------------------------------------

/// Every verdict in the model must match the broker's. If these disagree, the
/// fast tests in `acl.rs` are measuring something other than what is enforced,
/// and the SAF-001 traceability entry is worthless.
#[tokio::test(flavor = "multi_thread")]
async fn the_model_agrees_with_the_broker_on_every_case() {
    let broker = Broker::start(SITE).await;
    let acl = acl();
    let t = acl.topics();

    let principals = [
        Principal::Service(Service::Heartwood),
        Principal::Service(Service::Cambium),
        Principal::Service(Service::Rings),
        Principal::Service(Service::Pollen),
        Principal::Service(Service::HubApi),
        Principal::Service(Service::Graft),
        Principal::Service(Service::Radio),
        Principal::Service(Service::Trowel),
    ];
    let topics = [
        t.hub_cmd(),
        t.hub_action(),
        t.outcome(),
        t.cambium_cmd(),
        t.cambium_heartbeat(),
        t.notify(),
        t.weather(),
        t.safety_state(),
        t.zone_state(tendrix_seed::ZoneId(1)),
        t.device_cmd("stem-7c21"),
        t.device_telemetry("root-3f9a"),
        t.device_ack("stem-7c21"),
        t.device_info("root-3f9a"),
    ];

    let mut checked = 0;
    let mut disagreements = Vec::new();
    for who in &principals {
        for topic in &topics {
            let expected = if acl.allows(who, topic, Access::Write) {
                Outcome::Allowed
            } else {
                Outcome::Refused
            };
            let actual = broker.try_publish(who, topic).await;
            if actual != expected {
                disagreements.push(format!(
                    "{who:?} write {topic}: model says {expected:?}, broker says {actual:?}"
                ));
            }
            checked += 1;
        }
    }
    assert!(
        disagreements.is_empty(),
        "the model and the broker disagree on {} of {checked} cases:\n{}",
        disagreements.len(),
        disagreements.join("\n")
    );
    assert!(checked >= 80, "the matrix only covered {checked} cases");
}

/// HUB-055, against the real broker: **Pollen has no ACL permission to
/// publish to `dev/+/cmd`.**
///
/// The matrix above already shows Pollen cannot reach one named device.
/// This is the other half — it cannot reach every device at once either.
/// Both go over a hand-rolled socket because no conformant MQTT library
/// will put a wildcard in a PUBLISH topic (MQTT 5 §3.3.2.1), and the
/// question is what the broker does when something does it anyway.
///
/// The first assertion is the control and is not optional. A malformed
/// packet gets the socket closed, which this probe cannot tell apart
/// from a refusal — so without a legal publish succeeding through the
/// same encoder, every assertion below would pass against bytes the
/// broker never understood.
#[tokio::test(flavor = "multi_thread")]
async fn pollen_cannot_publish_to_a_device_however_it_is_addressed() {
    let broker = Broker::start(SITE).await;
    let acl = acl();
    let t = acl.topics();
    let pollen = Service::Pollen;

    assert_eq!(
        broker.try_publish_raw(pollen, &t.hub_cmd()),
        Outcome::Allowed,
        "control: the hand-rolled encoder must reach a topic Pollen is \
         allowed, or the refusals below prove nothing about the ACL"
    );

    for topic in [
        t.device_cmd("stem-7c21"),
        format!("{}/dev/+/cmd", t.prefix()),
        format!("{}/dev/#", t.prefix()),
        "#".to_owned(),
    ] {
        assert_eq!(
            broker.try_publish_raw(pollen, &topic),
            Outcome::Refused,
            "Pollen published to {topic}; SAF-001 says only Heartwood opens a valve"
        );
    }
}

// ---------------------------------------------------------------------------
// HUB-032 — capacity. Shortened by default; the full run is opt-in.
// ---------------------------------------------------------------------------

/// The shape of HUB-032's load test at a size that fits a normal test run: a
/// fleet connects, publishes QoS 1 traffic, is disconnected all at once, and
/// reconnects. Nothing the broker **acknowledged** may be lost.
///
/// "Acknowledged" is the load-bearing word, and the earlier version of this
/// test did not honour it — it counted messages the client had merely queued,
/// which made it fail on a busy machine for reasons that had nothing to do
/// with Mosquitto (DEVELOPMENT.md finding 40). What is asserted now is the
/// property HUB-032 actually needs: once the broker says it has a message, it
/// delivers it, across a disconnect.
///
/// The full requirement — 200 clients, 50 msg/s, 10 minutes — runs as
/// `cargo test -p tendrix-vein --test enforcement -- --ignored load`, because ten
/// minutes does not belong in every push.
#[tokio::test(flavor = "multi_thread")]
async fn a_reconnect_storm_does_not_lose_acknowledged_messages() {
    let broker = Broker::start(SITE).await;
    let report = broker.load_test(40, 10, Duration::from_secs(6)).await;
    // The whole report, because the three numbers say which end lost them and
    // a bare count does not: see `LoadReport`.
    assert_eq!(
        report.lost, 0,
        "{} of {} acknowledged QoS 1 messages were lost ({:?})",
        report.lost, report.acknowledged, report
    );
    assert!(
        report.acknowledged > 100,
        "the load test barely ran: {} messages",
        report.acknowledged
    );
    assert_eq!(report.connect_failures, 0, "clients failed to reconnect");
    assert_eq!(
        report.reconnects, 40,
        "only {} of 40 clients published again after being cut off",
        report.reconnects
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "HUB-032 in full: 200 clients for 10 minutes. Run with --ignored."]
async fn load_hub_032_full() {
    let broker = Broker::start(SITE).await;
    let report = broker.load_test(200, 50, Duration::from_secs(600)).await;
    assert_eq!(report.lost, 0, "QoS 1 messages lost under full load");
    assert_eq!(report.connect_failures, 0);
    println!(
        "HUB-032: {} acknowledged, {} lost, {} reconnects in {:?}",
        report.acknowledged, report.lost, report.reconnects, report.elapsed
    );
}

/// Keeps `PATIENCE` meaningful to the helper module.
#[allow(dead_code)]
fn _patience() -> Duration {
    PATIENCE
}
