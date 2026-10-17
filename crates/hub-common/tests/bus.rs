//! Two services exchanging a Genome message through an embedded broker
//! (P1-T06 Done-when, spec 02 §2.4).
//!
//! This is the first test in the project where a message leaves a process. It
//! exercises the whole path a `Command` takes from Cambium to Heartwood:
//! domain type → Genome → protobuf bytes → MQTT → bytes → Genome → domain type.
//! Everything up to now has been in-process, so this is where a wrong topic, a
//! lost retain flag or a QoS mistake would first show up.

// Test-harness helpers: `allow-expect-in-tests` and friends only cover `#[test]`
// functions, not the helpers they call.
#![allow(clippy::expect_used, clippy::panic)]

use std::time::Duration;

use tendrix_hub_common::bus::{Bus, BusConfig, Qos};
use tendrix_hub_common::Topics;
use tendrix_seed::msg::{Action, CloseReason, Command, CommandSource};
use tendrix_seed::time::MINUTE;
use tendrix_seed::ValveId;

mod broker;

/// Anything that has not happened within this long has not happened. Generous,
/// because CI runners are slow, but bounded so a hang fails rather than stalls.
const PATIENCE: Duration = Duration::from_secs(10);

async fn bus(port: u16, id: &str) -> Bus {
    Bus::connect(BusConfig {
        client_id: id.to_owned(),
        host: "127.0.0.1".to_owned(),
        port,
        keep_alive: Duration::from_secs(5),
        credentials: None,
    })
    .await
    .expect("connect to the embedded broker")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_survives_the_trip_between_two_services() {
    let port = broker::start().await;
    let topics = Topics::new("home-1").expect("site id");

    // Heartwood's side: subscribe before anything is published.
    let heartwood = bus(port, "heartwood").await;
    let mut inbox = heartwood
        .subscribe(&topics.hub_cmd(), Qos::AtLeastOnce)
        .await
        .expect("subscribe to hub/cmd");

    // Cambium's side: publish a command.
    let cambium = bus(port, "cambium").await;
    let sent = Command::OpenValve {
        valve: ValveId(2),
        duration_s: 4 * MINUTE,
        source: CommandSource::Automation,
    };
    cambium
        .publish_command(&topics.hub_cmd(), &sent, Qos::AtLeastOnce, false)
        .await
        .expect("publish a command");

    let got = tokio::time::timeout(PATIENCE, inbox.recv())
        .await
        .expect("a command should arrive")
        .expect("the bus should still be open");

    assert_eq!(got.topic, topics.hub_cmd());
    assert_eq!(
        got.command().expect("decode the command"),
        sent,
        "the command changed between the two services"
    );
}

/// Heartwood publishes `Action`s the other way, and Cambium keeps its view of
/// the garden in sync from them (spec 02 §2.4).
#[tokio::test(flavor = "multi_thread")]
async fn an_action_survives_the_trip_back() {
    let port = broker::start().await;
    let topics = Topics::new("home-1").expect("site id");

    let cambium = bus(port, "cambium-2").await;
    let mut inbox = cambium
        .subscribe(&topics.hub_action(), Qos::AtLeastOnce)
        .await
        .expect("subscribe to hub/action");

    let heartwood = bus(port, "heartwood-2").await;
    let sent = Action::CloseValve {
        valve: ValveId(2),
        reason: CloseReason::Completed,
        ran_s: 4 * MINUTE,
    };
    heartwood
        .publish_action(&topics.hub_action(), &sent, Qos::AtLeastOnce, false)
        .await
        .expect("publish an action");

    let got = tokio::time::timeout(PATIENCE, inbox.recv())
        .await
        .expect("an action should arrive")
        .expect("bus open");
    assert_eq!(got.action().expect("decode the action"), sent);
}

/// Several topics in spec 06 §6.2 are retained (`hub/weather`,
/// `hub/zone/<id>/state`, `hub/safety/state`, `dev/<id>/info`) precisely so a
/// service that starts late learns the current state instead of waiting for the
/// next change. A lost retain flag would leave a restarted Cambium with no
/// weather outlook, which HUB-027 then treats as unknown: no rain skip, no heat
/// boost.
#[tokio::test(flavor = "multi_thread")]
async fn a_retained_message_reaches_a_subscriber_that_arrives_afterwards() {
    let port = broker::start().await;
    let topics = Topics::new("home-1").expect("site id");

    let publisher = bus(port, "pollen").await;
    let outlook = tendrix_seed::decide::WeatherOutlook {
        rain_next_12h_mm: 6.0,
        max_temp_next_24h_c: Some(31.0),
    };
    let forecast_at = tendrix_seed::time::Ts(1_792_000_000);
    publisher
        .publish_weather(
            &topics.weather(),
            &outlook,
            forecast_at,
            Qos::AtLeastOnce,
            true,
        )
        .await
        .expect("publish retained weather");

    // Subscribe only now, after the publish.
    let late = bus(port, "cambium-late").await;
    let mut inbox = late
        .subscribe(&topics.weather(), Qos::AtLeastOnce)
        .await
        .expect("subscribe");

    let got = tokio::time::timeout(PATIENCE, inbox.recv())
        .await
        .expect("a retained message should be delivered on subscribe")
        .expect("bus open");
    let (got_outlook, got_at) = got.weather().expect("decode weather");
    assert_eq!(got_outlook, outlook);
    // The timestamp is the point of a retained outlook. A subscriber
    // arriving late has no idea how long the message has been sitting
    // there, so the only thing that can tell it is the message, and
    // HUB-027 is the rule that reads it.
    assert_eq!(
        got_at,
        Some(forecast_at),
        "a retained outlook must say when it was forecast"
    );
}

/// A subscriber must not be handed messages from topics it did not ask for.
#[tokio::test(flavor = "multi_thread")]
async fn a_subscriber_only_receives_its_own_topics() {
    let port = broker::start().await;
    let topics = Topics::new("home-1").expect("site id");

    let heartwood = bus(port, "heartwood-3").await;
    let mut inbox = heartwood
        .subscribe(&topics.hub_cmd(), Qos::AtLeastOnce)
        .await
        .expect("subscribe");

    let other = bus(port, "other").await;
    other
        .publish_action(
            &topics.hub_action(),
            &Action::SupplyOn,
            Qos::AtLeastOnce,
            false,
        )
        .await
        .expect("publish elsewhere");
    other
        .publish_command(
            &topics.hub_cmd(),
            &Command::CloseAll,
            Qos::AtLeastOnce,
            false,
        )
        .await
        .expect("publish to the subscribed topic");

    // The first thing to arrive must be the hub/cmd message, not the action.
    let got = tokio::time::timeout(PATIENCE, inbox.recv())
        .await
        .expect("a message should arrive")
        .expect("bus open");
    assert_eq!(got.topic, topics.hub_cmd());
    assert_eq!(got.command().expect("decode"), Command::CloseAll);
}

/// A wildcard subscription is how Heartwood and Cambium read telemetry from
/// every device (`dev/+/telemetry`), and the sender is identified by the topic.
#[tokio::test(flavor = "multi_thread")]
async fn a_wildcard_subscription_identifies_the_sender_by_topic() {
    let port = broker::start().await;
    let topics = Topics::new("home-1").expect("site id");

    let hub = bus(port, "rings").await;
    let mut inbox = hub
        .subscribe(&topics.any_device_telemetry(), Qos::AtLeastOnce)
        .await
        .expect("subscribe to dev/+/telemetry");

    let device = bus(port, "root-3f9a").await;
    device
        .publish_command(
            &topics.device_telemetry("root-3f9a"),
            &Command::CloseAll,
            Qos::AtLeastOnce,
            false,
        )
        .await
        .expect("publish telemetry topic");

    let got = tokio::time::timeout(PATIENCE, inbox.recv())
        .await
        .expect("should arrive")
        .expect("bus open");
    assert_eq!(
        topics.device_in(&got.topic),
        Some("root-3f9a"),
        "the sender must be recoverable from the topic"
    );
}

/// Garbage on a topic must not take a service down. A hub service that panics
/// on a malformed payload restarts, and a restart loop is a denial of service
/// against the safety supervisor.
#[tokio::test(flavor = "multi_thread")]
async fn a_malformed_payload_is_an_error_not_a_panic() {
    let port = broker::start().await;
    let topics = Topics::new("home-1").expect("site id");

    let heartwood = bus(port, "heartwood-4").await;
    let mut inbox = heartwood
        .subscribe(&topics.hub_cmd(), Qos::AtLeastOnce)
        .await
        .expect("subscribe");

    let other = bus(port, "attacker").await;
    other
        .publish_raw(
            &topics.hub_cmd(),
            vec![0xff, 0xff, 0xff, 0xff],
            Qos::AtLeastOnce,
            false,
        )
        .await
        .expect("publish garbage");

    let got = tokio::time::timeout(PATIENCE, inbox.recv())
        .await
        .expect("should arrive")
        .expect("bus open");
    assert!(
        got.command().is_err(),
        "garbage must not decode into a command"
    );
}

/// `subscribe` must not return until the broker has confirmed the subscription.
///
/// Returning as soon as the packet is queued leaves a window in which a publish
/// reaches the broker first, and on a non-retained topic that message is lost
/// for good with nothing logged. It was a coin flip in practice: this test
/// caught it about half the time as a single exchange, so it does twenty on
/// fresh subscriptions, which turns "sometimes" into "always".
#[tokio::test(flavor = "multi_thread")]
async fn subscribe_does_not_return_before_the_broker_has_confirmed() {
    let port = broker::start().await;
    let topics = Topics::new("home-1").expect("site id");
    let publisher = bus(port, "publisher").await;

    for round in 0..20 {
        let subscriber = bus(port, &format!("subscriber-{round}")).await;
        let mut inbox = subscriber
            .subscribe(&topics.hub_cmd(), Qos::AtLeastOnce)
            .await
            .expect("subscribe");

        // No delay, no retain: if the subscription were not live yet, this is
        // gone.
        publisher
            .publish_command(
                &topics.hub_cmd(),
                &Command::CloseAll,
                Qos::AtLeastOnce,
                false,
            )
            .await
            .expect("publish");

        let got = tokio::time::timeout(PATIENCE, inbox.recv())
            .await
            .unwrap_or_else(|_| panic!("round {round}: message lost — subscription was not live"))
            .expect("bus open");
        assert_eq!(got.command().expect("decode"), Command::CloseAll);
    }
}

/// A service listens on several topics and wants one stream, not several to
/// race. Every filter must reach the same inbox, and each must be live before
/// `subscribe_many` returns — the same guarantee `subscribe` gives.
#[tokio::test(flavor = "multi_thread")]
async fn one_inbox_can_serve_several_filters() {
    let port = broker::start().await;
    let topics = Topics::new("home-1").expect("site id");

    let heartwood = bus(port, "heartwood-many").await;
    let mut inbox = heartwood
        .subscribe_many(
            &[
                topics.hub_cmd(),
                topics.any_device_telemetry(),
                topics.cambium_heartbeat(),
            ],
            Qos::AtLeastOnce,
        )
        .await
        .expect("subscribe to several");

    let other = bus(port, "sender-many").await;
    for topic in [
        topics.hub_cmd(),
        topics.device_telemetry("root-1"),
        topics.cambium_heartbeat(),
    ] {
        other
            .publish_command(&topic, &Command::CloseAll, Qos::AtLeastOnce, false)
            .await
            .expect("publish");
    }

    let mut seen = Vec::new();
    for _ in 0..3 {
        let got = tokio::time::timeout(PATIENCE, inbox.recv())
            .await
            .expect("all three should arrive")
            .expect("bus open");
        seen.push(got.topic);
    }
    seen.sort();
    let mut want = vec![
        topics.hub_cmd(),
        topics.device_telemetry("root-1"),
        topics.cambium_heartbeat(),
    ];
    want.sort();
    assert_eq!(seen, want);
}
