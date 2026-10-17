//! The MQTT session Pollen holds open to Canopy (P3-T08, HUB-050…055).
//!
//! DEC-027 made reconnection, keepalive and session state ours to write
//! rather than inherited, because every MQTT client crate that brings
//! its own TLS brings a `rustls` that `cargo deny` refuses. This is the
//! bill for that decision, and the compensation: the session owns no
//! socket and no clock, so a reconnect storm, a broker that answers
//! CONNACK with a refusal, and a PINGRESP that never comes are each a
//! few lines here rather than a container and a packet filter.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use tendrix_pollen::session::{Action, Phase, Session, TimerKind, KEEPALIVE_S, MAX_BACKOFF_MS};
use tendrix_pollen::uplink::Stream;

const SITE: &str = "yjj-home";
const NOW: u64 = 1_792_000_000_000;

fn session() -> Session {
    Session::new(SITE, "hub-3f9a").expect("a valid site id")
}

/// The bytes the session asked to be written.
fn written(actions: &[Action]) -> Vec<u8> {
    actions
        .iter()
        .filter_map(|a| match a {
            Action::Send(bytes) => Some(bytes.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

fn asked_to_close(actions: &[Action]) -> bool {
    actions.iter().any(|a| matches!(a, Action::Close))
}

fn timer_set(actions: &[Action], want: TimerKind) -> Option<u64> {
    actions.iter().find_map(|a| match a {
        Action::SetTimer { kind, ms } if *kind == want => Some(*ms),
        _ => None,
    })
}

// --- HUB-050: connecting -------------------------------------------------

#[test]
fn opening_sends_a_connect() {
    let mut s = session();
    let actions = s.open(NOW);

    let bytes = written(&actions);
    assert_eq!(bytes.first(), Some(&0x10), "a CONNECT packet");
    assert!(
        String::from_utf8_lossy(&bytes).contains("hub-3f9a"),
        "carrying the hub's client id"
    );
    assert_eq!(s.phase(), Phase::Connecting);
}

/// Clean start, every time.
///
/// The hub's durability is Rings and its upload cursor (HUB-052). A
/// broker-held session would duplicate that badly: its queue has no idea
/// which readings the cursor has already covered, so a hub returning
/// from a day offline would be handed back messages it has provably
/// delivered, on top of the backlog it is about to replay.
#[test]
fn the_connect_asks_for_a_clean_session() {
    let mut s = session();
    let bytes = written(&s.open(NOW));

    // CONNECT: … "MQTT", version, connect-flags. Bit 1 is Clean Start.
    let at = bytes
        .windows(4)
        .position(|w| w == b"MQTT")
        .expect("a CONNECT names the protocol");
    assert_eq!(bytes.get(at + 4), Some(&5), "MQTT 5, as DEC-027 settled");
    let flags = bytes.get(at + 5).copied().expect("connect flags");
    assert_eq!(flags & 0x02, 0x02, "clean start is set");
}

#[test]
fn a_good_connack_subscribes_to_the_downlink() {
    let mut s = session();
    s.open(NOW);
    let actions = s.received(&connack(0), NOW);

    let bytes = written(&actions);
    assert_eq!(bytes.first(), Some(&0x82), "a SUBSCRIBE packet");
    assert!(
        String::from_utf8_lossy(&bytes).contains("canopy/yjj-home/down/cmd"),
        "for this site's downlink and no other"
    );
    assert_eq!(s.phase(), Phase::Subscribing);
}

#[test]
fn a_refused_connack_closes_rather_than_retrying_on_the_same_socket() {
    let mut s = session();
    s.open(NOW);
    // 0x87, Not authorized: the certificate is not one Canopy accepts.
    let actions = s.received(&connack(0x87), NOW);

    assert!(asked_to_close(&actions));
    assert_eq!(s.phase(), Phase::Closed);
}

#[test]
fn the_session_is_not_ready_until_the_subscription_is_acknowledged() {
    let mut s = session();
    s.open(NOW);
    s.received(&connack(0), NOW);
    assert_ne!(s.phase(), Phase::Ready);

    s.received(&suback(), NOW);
    assert_eq!(s.phase(), Phase::Ready);
}

/// HUB-053 and HUB-054 are one round trip, so a broker cannot leave the
/// session subscribed to one and not the other while looking fine.
#[test]
fn the_subscribe_names_both_downlinks() {
    let mut s = session();
    s.open(NOW);
    let bytes = written(&s.received(&connack(0), NOW));

    let text = String::from_utf8_lossy(&bytes).to_string();
    assert!(text.contains("canopy/yjj-home/down/cmd"), "{text}");
    assert!(text.contains("canopy/yjj-home/down/weather"), "{text}");
}

/// Granting one and refusing the other is the case a single return code
/// cannot express and a careless check would miss. A hub subscribed to
/// commands but not weather waters on a schedule for ever and looks
/// entirely healthy doing it.
#[test]
fn a_subscription_granted_only_in_part_closes_the_session() {
    let mut s = session();
    s.open(NOW);
    s.received(&connack(0), NOW);

    let actions = s.received(&suback_partly_refused(), NOW);
    assert!(asked_to_close(&actions));
    assert_ne!(s.phase(), Phase::Ready);
}

#[test]
fn an_outlook_on_the_weather_topic_is_handed_up() {
    let mut s = session();
    ready(&mut s);

    let actions = s.received(
        &publish_to("canopy/yjj-home/down/weather", b"an outlook"),
        NOW,
    );
    let delivered: Vec<&[u8]> = actions
        .iter()
        .filter_map(|a| match a {
            Action::Weather(bytes) => Some(bytes.as_slice()),
            _ => None,
        })
        .collect();
    assert_eq!(delivered, vec![b"an outlook".as_slice()]);
}

#[test]
fn an_outlook_is_not_mistaken_for_a_command() {
    let mut s = session();
    ready(&mut s);

    let actions = s.received(
        &publish_to("canopy/yjj-home/down/weather", b"an outlook"),
        NOW,
    );
    assert!(
        !actions.iter().any(|a| matches!(a, Action::Command(_))),
        "nothing from the weather topic reaches the verifier"
    );
}

/// A broker can accept the certificate and still refuse the
/// subscription: the ACL is a separate decision. A hub that read that as
/// success would publish happily for ever and never receive a command,
/// which from the outside looks like a hub that is working.
#[test]
fn a_refused_subscription_closes_the_session() {
    let mut s = session();
    s.open(NOW);
    s.received(&connack(0), NOW);

    let actions = s.received(&suback_refused(), NOW);
    assert!(asked_to_close(&actions));
    assert_ne!(s.phase(), Phase::Ready);
}

// --- publishing ----------------------------------------------------------

#[test]
fn nothing_is_published_before_the_session_is_ready() {
    let mut s = session();
    s.open(NOW);

    let refused = s.publish(Stream::Telemetry, b"x".to_vec(), NOW);
    assert!(
        refused.is_err(),
        "a publish before CONNACK would be answered with a disconnect"
    );
    // An `Err`, not an empty action list. The caller's next move after
    // publishing is `Replay::sent`, which advances the Rings cursor —
    // "nothing was written" read as "sent" marks history uploaded that
    // was never uploaded.
    assert_eq!(refused.unwrap_err().phase, Phase::Connecting);
}

#[test]
fn a_ready_session_publishes_under_its_own_site() {
    let mut s = session();
    ready(&mut s);

    let bytes = written(
        &s.publish(Stream::Telemetry, b"payload".to_vec(), NOW)
            .expect("ready"),
    );
    assert_eq!(bytes.first().map(|b| b & 0xF0), Some(0x30), "a PUBLISH");
    assert!(String::from_utf8_lossy(&bytes).contains("canopy/yjj-home/up/telemetry"));
}

#[test]
fn events_go_to_the_event_topic() {
    let mut s = session();
    ready(&mut s);

    let bytes = written(
        &s.publish(Stream::Event, b"payload".to_vec(), NOW)
            .expect("ready"),
    );
    assert!(String::from_utf8_lossy(&bytes).contains("canopy/yjj-home/up/event"));
}

/// HUB-055 is enforced by the broker's ACL, which is where it has to be.
/// This is the near side of the same rule: the session has no way to name
/// a topic outside its own site, so a bug upstream cannot ask it to.
#[test]
fn the_session_can_only_name_its_own_sites_uplink_topics() {
    let mut s = session();
    ready(&mut s);

    for stream in [Stream::Telemetry, Stream::Event] {
        let bytes = written(&s.publish(stream, b"x".to_vec(), NOW).expect("ready"));
        let text = String::from_utf8_lossy(&bytes).to_string();
        assert!(
            text.contains("canopy/yjj-home/up/"),
            "every publish is under this site's uplink"
        );
        assert!(!text.contains("/dev/"), "and never a device topic");
        assert!(!text.contains("/down/"), "nor the downlink");
    }
}

// --- the downlink --------------------------------------------------------

#[test]
fn a_command_on_the_downlink_is_handed_up() {
    let mut s = session();
    ready(&mut s);

    let actions = s.received(
        &publish_to("canopy/yjj-home/down/cmd", b"signed-bytes"),
        NOW,
    );
    let delivered: Vec<&[u8]> = actions
        .iter()
        .filter_map(|a| match a {
            Action::Command(bytes) => Some(bytes.as_slice()),
            _ => None,
        })
        .collect();
    assert_eq!(delivered, vec![b"signed-bytes".as_slice()]);
}

#[test]
fn a_publish_on_any_other_topic_is_not_treated_as_a_command() {
    let mut s = session();
    ready(&mut s);

    let actions = s.received(
        &publish_to("canopy/yjj-home/up/telemetry", b"not a command"),
        NOW,
    );
    assert!(
        !actions.iter().any(|a| matches!(a, Action::Command(_))),
        "only down/cmd carries commands"
    );
}

/// TCP is a byte stream, not a sequence of packets. A busy broker will
/// put the SUBACK and the first command in one segment, and the session
/// has to see both — `recv` takes one packet per call, so handing it the
/// buffer once processes the first and discards the rest.
#[test]
fn two_packets_in_one_read_are_both_seen() {
    let mut s = session();
    s.open(NOW);
    s.received(&connack(0), NOW);

    let mut both = suback();
    both.extend(publish_to("canopy/yjj-home/down/cmd", b"arrived together"));
    let actions = s.received(&both, NOW);

    assert_eq!(s.phase(), Phase::Ready, "the SUBACK was seen");
    let commands: Vec<&[u8]> = actions
        .iter()
        .filter_map(|a| match a {
            Action::Command(bytes) => Some(bytes.as_slice()),
            _ => None,
        })
        .collect();
    assert_eq!(
        commands,
        vec![b"arrived together".as_slice()],
        "and so was the command behind it"
    );
}

/// The other half: a packet split across two reads is buffered, not
/// dropped.
#[test]
fn a_packet_split_across_two_reads_is_rebuilt() {
    let mut s = session();
    s.open(NOW);
    s.received(&connack(0), NOW);
    s.received(&suback(), NOW);

    let whole = publish_to("canopy/yjj-home/down/cmd", b"in two halves");
    let (first, second) = whole.split_at(whole.len() / 2);

    let none_yet = s.received(first, NOW);
    assert!(!none_yet.iter().any(|a| matches!(a, Action::Command(_))));

    let actions = s.received(second, NOW);
    let commands: Vec<&[u8]> = actions
        .iter()
        .filter_map(|a| match a {
            Action::Command(bytes) => Some(bytes.as_slice()),
            _ => None,
        })
        .collect();
    assert_eq!(commands, vec![b"in two halves".as_slice()]);
}

// --- keepalive -----------------------------------------------------------

#[test]
fn a_ready_session_arms_the_keepalive() {
    let mut s = session();
    // Every action of the handshake, not just the last step's: the
    // library arms the timer when the connection is established, and
    // which step that lands on is its business, not the requirement's.
    let mut all = s.open(NOW);
    all.extend(s.received(&connack(0), NOW));
    all.extend(s.received(&suback(), NOW));
    assert_eq!(s.phase(), Phase::Ready);

    let ms = timer_set(&all, TimerKind::PingreqSend)
        .expect("something has to notice a link that has gone quiet");
    assert_eq!(
        ms,
        u64::from(KEEPALIVE_S) * 1_000,
        "and at the interval the CONNECT asked for"
    );
}

#[test]
fn the_keepalive_timer_sends_a_pingreq() {
    let mut s = session();
    ready(&mut s);

    let actions = s.timer_fired(TimerKind::PingreqSend, NOW);
    assert_eq!(written(&actions).first(), Some(&0xC0), "a PINGREQ");
}

/// A TCP connection to a broker that has gone away stays open and
/// writable for a long time. The missing PINGRESP is the only thing that
/// notices, which is why HUB-050's session has to.
#[test]
fn a_pingresp_that_never_comes_closes_the_session() {
    let mut s = session();
    ready(&mut s);
    s.timer_fired(TimerKind::PingreqSend, NOW);

    let actions = s.timer_fired(TimerKind::PingrespRecv, NOW);
    assert!(asked_to_close(&actions));
    assert_ne!(s.phase(), Phase::Ready, "and stops accepting publishes");
}

// --- reconnection --------------------------------------------------------

#[test]
fn the_first_reconnect_is_prompt_and_later_ones_back_off() {
    let mut s = session();
    s.open(NOW);
    s.closed(NOW);
    let first = s.reconnect_delay_ms();

    s.open(NOW);
    s.closed(NOW);
    let second = s.reconnect_delay_ms();

    assert!(first < second, "{first} then {second}");
    assert!(
        first <= 2_000,
        "a hub that drops one packet is back in seconds"
    );
}

#[test]
fn the_backoff_is_capped() {
    let mut s = session();
    for _ in 0..40 {
        s.open(NOW);
        s.closed(NOW);
    }
    assert_eq!(
        s.reconnect_delay_ms(),
        MAX_BACKOFF_MS,
        "a hub whose Canopy is gone for a week must keep trying, and not once a fortnight"
    );
}

#[test]
fn a_session_that_works_forgets_the_backoff() {
    let mut s = session();
    for _ in 0..5 {
        s.open(NOW);
        s.closed(NOW);
    }
    let after_failures = s.reconnect_delay_ms();

    s.open(NOW);
    ready(&mut s);
    s.closed(NOW);

    assert!(
        s.reconnect_delay_ms() < after_failures,
        "an outage that ended should not leave the next one waiting minutes"
    );
}

#[test]
fn a_closed_session_reopens_from_the_beginning() {
    let mut s = session();
    ready(&mut s);
    s.closed(NOW);
    assert_eq!(s.phase(), Phase::Closed);

    let bytes = written(&s.open(NOW));
    assert_eq!(bytes.first(), Some(&0x10), "a fresh CONNECT");
    assert_eq!(s.phase(), Phase::Connecting);
}

// --- fixtures: the broker's side of the wire -----------------------------

/// Drives a session to [`Phase::Ready`], returning the last actions.
fn ready(s: &mut Session) -> Vec<Action> {
    s.open(NOW);
    s.received(&connack(0), NOW);
    let actions = s.received(&suback(), NOW);
    assert_eq!(s.phase(), Phase::Ready, "the fixture must actually connect");
    actions
}

fn connack(reason: u8) -> Vec<u8> {
    // CONNACK: no session present, the reason, no properties.
    vec![0x20, 0x03, 0x00, reason, 0x00]
}

/// SUBACK for packet id 1, granting both subscriptions at QoS 1.
fn suback() -> Vec<u8> {
    vec![0x90, 0x05, 0x00, 0x01, 0x00, 0x01, 0x01]
}

/// The downlink granted, the weather refused.
fn suback_partly_refused() -> Vec<u8> {
    vec![0x90, 0x05, 0x00, 0x01, 0x00, 0x01, 0x87]
}

/// SUBACK refusing both.
fn suback_refused() -> Vec<u8> {
    vec![0x90, 0x05, 0x00, 0x01, 0x00, 0x87, 0x87]
}

fn publish_to(topic: &str, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    let len = u16::try_from(topic.len()).expect("a short topic");
    body.extend_from_slice(&len.to_be_bytes());
    body.extend_from_slice(topic.as_bytes());
    body.push(0x00); // no properties
    body.extend_from_slice(payload);

    let mut packet = vec![0x30]; // PUBLISH, QoS 0
    let mut n = body.len();
    loop {
        let mut byte = u8::try_from(n % 128).unwrap_or(0);
        n /= 128;
        if n > 0 {
            byte |= 0x80;
        }
        packet.push(byte);
        if n == 0 {
            break;
        }
    }
    packet.extend_from_slice(&body);
    packet
}
