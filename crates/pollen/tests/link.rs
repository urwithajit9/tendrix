//! The loop that joins the session to a socket (P3-T08, HUB-050…055).
//!
//! Everything else in Pollen decides; this one acts. It reads bytes,
//! hands them to [`Session`], carries out the [`Action`]s that come
//! back, asks [`Uplink`] what to publish, tops up the backlog from Rings
//! and confirms it, and when the connection dies it waits and starts
//! again.
//!
//! Driven here over `tokio::io::duplex` with a fake broker on the other
//! end, so the awkward sequences — a broker that hangs up mid-session, a
//! command arriving while a replay is draining, a publish that is never
//! confirmed — are tests rather than a story about what should happen.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::time::Duration;

use prost::Message as _;

use tendrix_genome::v1 as pb;
use tendrix_pollen::link::{Link, Outcome};
use tendrix_pollen::uplink::Uplink;
use tendrix_rings::{Reading, ReadingKind, Rings};
use tendrix_seed::time::Ts;
use tendrix_seed::SensorId;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

const SITE: &str = "yjj-home";
const T0: Ts = Ts(1_792_000_000);

async fn rings() -> (Rings, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = Rings::open(&dir.path().join("rings.db"))
        .await
        .expect("open");
    (db, dir)
}

fn reading(sensor: u16, at: Ts) -> Reading {
    Reading {
        sensor: SensorId(sensor),
        kind: ReadingKind::Moisture,
        at,
        value: 31.5,
    }
}

/// The broker's side of the wire: reads what the hub sends and answers.
struct FakeBroker {
    io: tokio::io::DuplexStream,
}

impl FakeBroker {
    /// Reads one packet's worth of bytes, with a deadline so a test that
    /// is wrong fails rather than hangs.
    async fn read(&mut self) -> Vec<u8> {
        let mut buf = vec![0u8; 4096];
        let n = tokio::time::timeout(Duration::from_secs(2), self.io.read(&mut buf))
            .await
            .expect("the hub should have sent something")
            .expect("a readable socket");
        buf.truncate(n);
        buf
    }

    async fn write(&mut self, bytes: &[u8]) {
        self.io.write_all(bytes).await.expect("writable");
        self.io.flush().await.expect("flushable");
    }

    /// Completes the handshake the hub opens with.
    async fn accept(&mut self) {
        let connect = self.read().await;
        assert_eq!(connect.first(), Some(&0x10), "a CONNECT");
        self.write(&[0x20, 0x03, 0x00, 0x00, 0x00]).await;

        let subscribe = self.read().await;
        assert_eq!(subscribe.first(), Some(&0x82), "a SUBSCRIBE");
        self.write(&[0x90, 0x05, 0x00, 0x01, 0x00, 0x01, 0x01])
            .await;
    }

    fn hang_up(self) {
        drop(self.io);
    }
}

fn pair() -> (tokio::io::DuplexStream, FakeBroker) {
    let (hub, broker) = tokio::io::duplex(64 * 1024);
    (hub, FakeBroker { io: broker })
}

// --- the handshake, end to end -------------------------------------------

#[tokio::test]
async fn the_link_connects_and_subscribes() {
    let (db, _dir) = rings().await;
    let (hub_io, mut broker) = pair();
    let mut link = Link::new(SITE, "hub-3f9a").expect("a link");

    let running = tokio::spawn(async move {
        let mut up = Uplink::new();
        link.run(hub_io, &db, &mut up).await
    });

    broker.accept().await;
    broker.hang_up();

    let outcome = running.await.expect("the task").expect("a clean end");
    assert_eq!(outcome, Outcome::Disconnected);
}

/// A broker that refuses the certificate ends the connection, and says
/// so differently from one that simply went away.
///
/// Both are retried — a revoked certificate can be reissued, and a hub
/// that gave up permanently would need a site visit — but a hub looping
/// on `Refused` is a hub nobody has enrolled, which is worth reading
/// differently in a log from a flaky link.
#[tokio::test]
async fn a_refused_certificate_ends_the_connection() {
    let (db, _dir) = rings().await;
    let (hub_io, mut broker) = pair();
    let mut link = Link::new(SITE, "hub-3f9a").expect("a link");

    let serving = tokio::spawn(async move {
        let connect = broker.read().await;
        assert_eq!(connect.first(), Some(&0x10));
        // 0x87, Not authorized.
        broker.write(&[0x20, 0x03, 0x00, 0x87, 0x00]).await;
        // Deliberately held open far longer than the deadline below.
        // The hub must leave on its own: a link that merely records the
        // refusal and keeps reading would pass a test whose broker
        // hangs up for it.
        tokio::time::sleep(Duration::from_secs(30)).await;
    });

    let mut up = Uplink::new();
    let outcome = tokio::time::timeout(Duration::from_secs(1), link.run(hub_io, &db, &mut up))
        .await
        .expect("the link must leave a refused connection, not wait it out")
        .expect("no error");

    assert_eq!(outcome, Outcome::Refused);
    serving.abort();
}

/// And the backoff grows, so a hub whose Canopy is down does not spin.
#[tokio::test]
async fn repeated_failures_lengthen_the_wait() {
    let (db, _dir) = rings().await;
    let mut link = Link::new(SITE, "hub-3f9a").expect("a link");
    let mut up = Uplink::new();

    let (hub_io, broker) = pair();
    broker.hang_up();
    link.run(hub_io, &db, &mut up).await.expect("run");
    let first = link.reconnect_delay();

    let (hub_io, broker) = pair();
    broker.hang_up();
    link.run(hub_io, &db, &mut up).await.expect("run");

    assert!(
        link.reconnect_delay() > first,
        "{:?} then {:?}",
        first,
        link.reconnect_delay()
    );
}

// --- uplink --------------------------------------------------------------

#[tokio::test]
async fn a_backlog_in_rings_reaches_the_broker() {
    let (db, _dir) = rings().await;
    for n in 0..3 {
        db.record_reading(reading(1, T0 + n)).await.expect("record");
    }

    let (hub_io, mut broker) = pair();
    let mut link = Link::new(SITE, "hub-3f9a").expect("a link");
    let handle = tokio::spawn(async move {
        let mut up = Uplink::new();
        let r = link.run(hub_io, &db, &mut up).await;
        (r, db)
    });

    broker.accept().await;
    let publish = broker.read().await;
    assert_eq!(publish.first().map(|b| b & 0xF0), Some(0x30), "a PUBLISH");
    let text = String::from_utf8_lossy(&publish).to_string();
    assert!(
        text.contains("canopy/yjj-home/up/telemetry"),
        "to this site's uplink: {text}"
    );

    broker.hang_up();
    let (_, db) = handle.await.expect("the task");

    // QoS 0: handed to the socket is as confirmed as it gets, so the
    // cursor has moved and the backlog is drained.
    assert!(
        db.pending_readings("canopy", 10)
            .await
            .expect("pending")
            .is_empty(),
        "the readings that went are not offered again"
    );
}

/// The cursor must not move for readings that never left. A link that
/// dies before publishing has to offer them again, or a restart at the
/// wrong moment loses a day of history.
#[tokio::test]
async fn a_backlog_that_never_went_is_still_pending() {
    let (db, _dir) = rings().await;
    for n in 0..3 {
        db.record_reading(reading(1, T0 + n)).await.expect("record");
    }

    let (hub_io, broker) = pair();
    let mut link = Link::new(SITE, "hub-3f9a").expect("a link");
    let handle = tokio::spawn(async move {
        let mut up = Uplink::new();
        let r = link.run(hub_io, &db, &mut up).await;
        (r, db)
    });

    // The broker never answers the CONNECT; the connection just dies.
    broker.hang_up();
    let (_, db) = handle.await.expect("the task");

    assert_eq!(
        db.pending_readings("canopy", 10)
            .await
            .expect("pending")
            .len(),
        3,
        "nothing was published, so nothing is uploaded"
    );
    assert_eq!(db.reading_cursor("canopy").await.expect("cursor"), None);
}

/// A batch queued on a connection that then died must go out on the
/// next one.
///
/// `Replay` will not read a second batch while one is unconfirmed, and
/// the confirmation for a batch handed to a dead socket is never
/// coming — so without releasing it on disconnect the hub reconnects
/// successfully, reports itself healthy, and uploads nothing ever
/// again. Rings keeps the readings throughout, which is what makes this
/// a silent stall rather than a loss, and why no check on the data can
/// see it.
#[tokio::test]
async fn a_batch_queued_on_a_dead_connection_goes_out_on_the_next() {
    let (db, _dir) = rings().await;
    for n in 0..3 {
        db.record_reading(reading(1, T0 + n)).await.expect("record");
    }
    let mut link = Link::new(SITE, "hub-3f9a").expect("a link");
    let mut up = Uplink::new();

    // First connection: the broker reads the CONNECT and dies, so the
    // batch is queued and in flight but nothing is published.
    let (hub_io, mut broker) = pair();
    let first = tokio::spawn(async move {
        let connect = broker.read().await;
        assert_eq!(connect.first(), Some(&0x10));
        broker.hang_up();
    });
    link.run(hub_io, &db, &mut up).await.expect("first run");
    first.await.expect("the broker task");

    assert_eq!(
        db.pending_readings("canopy", 10)
            .await
            .expect("pending")
            .len(),
        3,
        "nothing was uploaded"
    );

    // Second connection, same Link. The readings must arrive.
    let (hub_io, mut broker) = pair();
    let second = tokio::spawn(async move {
        broker.accept().await;
        let publish = broker.read().await;
        broker.hang_up();
        publish
    });
    let mut up = Uplink::new();
    link.run(hub_io, &db, &mut up).await.expect("second run");

    let publish = second.await.expect("the broker task");
    let text = String::from_utf8_lossy(&publish).to_string();
    assert!(
        text.contains("canopy/yjj-home/up/telemetry"),
        "the backlog went out on the second connection: {text}"
    );
    assert!(
        db.pending_readings("canopy", 10)
            .await
            .expect("pending")
            .is_empty(),
        "and is not still owed"
    );
}

// --- downlink ------------------------------------------------------------

#[tokio::test]
async fn a_command_from_the_broker_comes_back_out() {
    let (db, _dir) = rings().await;
    let (hub_io, mut broker) = pair();
    let mut link = Link::new(SITE, "hub-3f9a").expect("a link");

    let handle = tokio::spawn(async move {
        let mut up = Uplink::new();
        let r = link.run(hub_io, &db, &mut up).await;
        (r, link)
    });

    broker.accept().await;
    broker
        .write(&publish_to("canopy/yjj-home/down/cmd", b"a signed command"))
        .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    broker.hang_up();

    let (_, link) = handle.await.expect("the task");
    assert_eq!(
        link.commands(),
        vec![b"a signed command".to_vec()],
        "straight through to the verifier, unexamined"
    );
}

/// HUB-054, end to end on the hub side: an outlook arrives from Canopy
/// and comes back out for `hub/weather`.
#[tokio::test]
async fn an_outlook_from_canopy_comes_back_out_for_the_local_broker() {
    let (db, _dir) = rings().await;
    let (hub_io, mut broker) = pair();
    let mut link = Link::new(SITE, "hub-3f9a").expect("a link");

    let now_s = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970")
        .as_secs();
    let outlook = pb::WeatherOutlook {
        at: now_s,
        rain_next_12h_mm: 8.0,
        max_temp_next_24h_c: Some(31.0),
    }
    .encode_to_vec();

    let handle = tokio::spawn({
        let outlook = outlook.clone();
        async move {
            let mut up = Uplink::new();
            let _ = link.run(hub_io, &db, &mut up).await;
            let _ = outlook;
            link
        }
    });

    broker.accept().await;
    broker
        .write(&publish_to("canopy/yjj-home/down/weather", &outlook))
        .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    broker.hang_up();

    let mut link = handle.await.expect("the task");
    assert_eq!(
        link.take_outlooks(),
        vec![outlook],
        "passed through byte for byte, for hub/weather"
    );
    assert_eq!(link.outlook().map(|o| o.at), Some(now_s));
    assert!(
        link.take_outlooks().is_empty(),
        "and taken once, not handed out again"
    );
}

/// A stale outlook must not reach `hub/weather`. Cambium stamps a
/// retained message with its own receive time, so one that is already
/// past its six hours would never expire once it got there.
#[tokio::test]
async fn a_stale_outlook_does_not_reach_the_local_broker() {
    let (db, _dir) = rings().await;
    let (hub_io, mut broker) = pair();
    let mut link = Link::new(SITE, "hub-3f9a").expect("a link");

    let now_s = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970")
        .as_secs();
    let old = pb::WeatherOutlook {
        at: now_s - 7 * 60 * 60,
        rain_next_12h_mm: 8.0,
        max_temp_next_24h_c: None,
    }
    .encode_to_vec();

    let handle = tokio::spawn(async move {
        let mut up = Uplink::new();
        let _ = link.run(hub_io, &db, &mut up).await;
        link
    });

    broker.accept().await;
    broker
        .write(&publish_to("canopy/yjj-home/down/weather", &old))
        .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    broker.hang_up();

    let mut link = handle.await.expect("the task");
    assert!(link.take_outlooks().is_empty());
    assert_eq!(link.outlook(), None, "and nothing is held");
}

// --- events --------------------------------------------------------------

#[tokio::test]
async fn an_event_queued_before_the_handshake_still_goes() {
    let (db, _dir) = rings().await;
    let (hub_io, mut broker) = pair();
    let mut link = Link::new(SITE, "hub-3f9a").expect("a link");

    let handle = tokio::spawn(async move {
        let mut up = Uplink::new();
        up.event(pb::CloudEvent {
            event: Some(pb::cloud_event::Event::Notification(pb::Notification {
                at: T0.0,
                kind: Some(pb::notification::Kind::ZoneDry(pb::notification::ZoneDry {
                    zone: Some(pb::ZoneId { value: 2 }),
                    pct: 11.0,
                })),
            })),
        });
        link.run(hub_io, &db, &mut up).await
    });

    broker.accept().await;
    let publish = broker.read().await;
    let text = String::from_utf8_lossy(&publish).to_string();
    assert!(
        text.contains("canopy/yjj-home/up/event"),
        "an alarm raised while offline is not lost: {text}"
    );

    broker.hang_up();
    let _ = handle.await.expect("the task");
}

// --- fixtures -------------------------------------------------------------

fn publish_to(topic: &str, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    let len = u16::try_from(topic.len()).expect("short");
    body.extend_from_slice(&len.to_be_bytes());
    body.extend_from_slice(topic.as_bytes());
    body.push(0x00);
    body.extend_from_slice(payload);

    let mut packet = vec![0x30];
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
