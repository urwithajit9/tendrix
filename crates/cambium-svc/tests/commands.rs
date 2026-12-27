//! Each `CambiumCommand`, end to end (P1-T09 Done-when, HUB-023).
//!
//! The one these tests exist to protect: **"water now" is a request to
//! Heartwood, not an action.** It must appear on `hub/cmd` as an `OpenValve`
//! with `source: User`, so every limit applies to a person exactly as to
//! automation (SAF-033). A shortcut here would undo SAF-001 from the inside —
//! Vein stops Cambium reaching a Stem, but nothing stops Cambium deciding to
//! try.

// Test-harness helpers: `allow-expect-in-tests` and friends only cover `#[test]`
// functions, not the helpers they call.
#![allow(clippy::expect_used, clippy::panic)]

use std::time::Duration;

use prost::Message as _;
use tendrix_cambium::{Cambium, SiteConfig};
use tendrix_cambium_svc::commands::SiteCommand;
use tendrix_cambium_svc::quiet::{NotificationQueue, QuietHours};
use tendrix_cambium_svc::service::{Service, Settled};
use tendrix_cambium_svc::store::Store;
use tendrix_genome::v1;
use tendrix_hub_common::bus::{Bus, BusConfig, Inbox, Incoming, Qos};
use tendrix_hub_common::Topics;
use tendrix_seed::decide::Decision;
use tendrix_seed::msg::{Command, CommandSource};
use tendrix_seed::time::Ts;
use tendrix_seed::zone::{Mode, ZoneConfig};
use tendrix_seed::{Almanac, ValveId, ZoneId};

mod broker;

const PATIENCE: Duration = Duration::from_secs(10);
const SITE: &str = "home-1";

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

async fn service(dir: &std::path::Path, topics: &Topics) -> Service {
    let zones = vec![
        ZoneConfig::new(ZoneId(1), "Basil", "basil", ValveId(1)).with_mode(Mode::Ask),
        ZoneConfig::new(ZoneId(2), "Tomato", "tomato", ValveId(2)),
    ];
    let cambium = Cambium::new(SiteConfig::default(), Almanac::builtin(), zones).expect("cambium");
    let store = Store::open(&dir.join("cambium.db")).await.expect("store");
    Service::new(
        cambium,
        store,
        NotificationQueue::new(QuietHours::none(), 0),
        topics.clone(),
    )
}

/// Heartwood's side of the bus.
async fn heartwood(port: u16, topics: &Topics) -> Inbox {
    bus(port, "heartwood-watch")
        .await
        .subscribe(&topics.hub_cmd(), Qos::AtLeastOnce)
        .await
        .expect("subscribe")
}

async fn next_command(inbox: &mut Inbox) -> Command {
    let msg = tokio::time::timeout(PATIENCE, inbox.recv())
        .await
        .expect("a command should reach Heartwood")
        .expect("bus open");
    msg.command().expect("decode")
}

// ---------------------------------------------------------------------------

/// PRD-011 and SAF-033 in one test.
#[tokio::test(flavor = "multi_thread")]
async fn water_now_asks_heartwood_rather_than_acting() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let mut hw = heartwood(port, &topics).await;
    let b = bus(port, "cambium").await;
    let mut svc = service(dir.path(), &topics).await;

    svc.apply(
        &b,
        Ts(1_000),
        SiteCommand::WaterNow {
            zone: ZoneId(1),
            duration_s: 300,
        },
    )
    .await
    .expect("water now");

    match next_command(&mut hw).await {
        Command::OpenValve {
            valve,
            duration_s,
            source,
        } => {
            assert_eq!(valve, ValveId(1), "the wrong valve");
            assert_eq!(duration_s, 300);
            assert_eq!(
                source,
                CommandSource::User,
                "a manual run must be attributed to the person (audit, spec 07 §7.4)"
            );
        }
        other => panic!("expected an OpenValve, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn setting_a_mode_persists_and_publishes_the_zone() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let watcher = bus(port, "app").await;
    let mut states = watcher
        .subscribe(&topics.any_zone_state(), Qos::AtLeastOnce)
        .await
        .expect("subscribe");

    let b = bus(port, "cambium-2").await;
    let mut svc = service(dir.path(), &topics).await;
    svc.apply(
        &b,
        Ts(0),
        SiteCommand::SetMode {
            zone: ZoneId(1),
            mode: Mode::Auto,
        },
    )
    .await
    .expect("set mode");

    let msg = tokio::time::timeout(PATIENCE, states.recv())
        .await
        .expect("zone state should be published")
        .expect("bus open");
    assert_eq!(topics.zone_in(&msg.topic), Some(ZoneId(1)));

    let stored = svc.store.zones().await.expect("zones");
    let one = stored.iter().find(|z| z.id == ZoneId(1)).expect("zone 1");
    assert_eq!(one.mode, Mode::Auto, "the mode was not persisted");
}

#[tokio::test(flavor = "multi_thread")]
async fn approving_records_it_for_the_zone() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let b = bus(port, "cambium-3").await;
    let mut svc = service(dir.path(), &topics).await;

    svc.apply(&b, Ts(1_000), SiteCommand::Approve { zone: ZoneId(1) })
        .await
        .expect("approve");
    assert!(svc
        .store
        .is_approved(ZoneId(1), Ts(1_000))
        .await
        .expect("check"));
    assert!(
        !svc.store
            .is_approved(ZoneId(2), Ts(1_000))
            .await
            .expect("check"),
        "approving one zone approved another"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_zone_config_is_stored() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let b = bus(port, "cambium-4").await;
    let mut svc = service(dir.path(), &topics).await;

    let cfg = ZoneConfig::new(ZoneId(1), "Renamed basil", "basil", ValveId(1)).outdoor();
    svc.apply(&b, Ts(0), SiteCommand::SetZoneConfig(Box::new(cfg)))
        .await
        .expect("set config");

    let stored = svc.store.zones().await.expect("zones");
    let one = stored.iter().find(|z| z.id == ZoneId(1)).expect("zone 1");
    assert_eq!(one.name, "Renamed basil");
    assert!(one.outdoor);
    let running = svc
        .cambium
        .zone_configs()
        .find(|z| z.id == ZoneId(1))
        .expect("zone 1");
    assert_eq!(
        running.name, "Renamed basil",
        "stored but not running until a restart"
    );
}

/// Stored first and checked at the next start, a bad config would stop
/// Cambium starting at all. It is refused before it reaches the store.
#[tokio::test(flavor = "multi_thread")]
async fn a_config_cambium_refuses_is_not_stored() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let b = bus(port, "cambium-4b").await;
    let mut svc = service(dir.path(), &topics).await;
    let good = ZoneConfig::new(ZoneId(1), "Basil", "basil", ValveId(1)).with_mode(Mode::Ask);
    svc.apply(&b, Ts(0), SiteCommand::SetZoneConfig(Box::new(good)))
        .await
        .expect("set config");

    let bad = ZoneConfig::new(ZoneId(1), "Basil", "no_such_plant", ValveId(1));
    svc.apply(&b, Ts(1), SiteCommand::SetZoneConfig(Box::new(bad)))
        .await
        .expect("a refused config is not a store failure");

    let stored = svc.store.zones().await.expect("zones");
    let one = stored.iter().find(|z| z.id == ZoneId(1)).expect("zone 1");
    assert_eq!(one.profile_key, "basil", "the refused config was stored");
    let zones = svc.store.zones().await.expect("zones");
    Cambium::new(SiteConfig::default(), Almanac::builtin(), zones)
        .expect("what is stored must still start Cambium");
}

/// PRD-016: the site's own range decides now and after a restart, and one
/// that makes no sense changes neither.
#[tokio::test(flavor = "multi_thread")]
async fn a_sites_own_profile_decides_and_survives_a_restart() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let b = bus(port, "cambium-4c").await;
    let mut svc = service(dir.path(), &topics).await;
    let decision = |c: &mut Cambium| {
        c.record_moisture(ZoneId(1), 35.0, Ts(1_000));
        let out = c.tick(Ts(1_000), &Default::default());
        let one = out.decisions.into_iter().find(|(z, _)| *z == ZoneId(1));
        one.expect("zone 1").1
    };
    assert!(
        matches!(decision(&mut svc.cambium), Decision::Hold { .. }),
        "35 % is enough for the built-in basil"
    );

    let mut basil = Almanac::builtin().get("basil").expect("basil").clone();
    basil.moisture_low = 40.0;
    basil.moisture_high = 60.0;
    let settled = svc
        .apply(&b, Ts(0), SiteCommand::SetProfile(Box::new(basil.clone())))
        .await
        .expect("set profile");
    assert_eq!(settled, Settled::Done);
    assert!(
        matches!(decision(&mut svc.cambium), Decision::Suggest { .. }),
        "stored but not used until a restart"
    );

    let mut bad = basil.clone();
    bad.moisture_low = 90.0;
    let settled = svc
        .apply(&b, Ts(1), SiteCommand::SetProfile(Box::new(bad)))
        .await
        .expect("a refused profile is not a store failure");
    assert_eq!(settled, Settled::Refused("invalid"));

    let restarted = Store::open(&dir.path().join("cambium.db"))
        .await
        .expect("store")
        .almanac()
        .await
        .expect("what is stored must still load");
    assert_eq!(restarted.get("basil"), Some(&basil));
    assert_eq!(
        restarted.get("tomato"),
        Almanac::builtin().get("tomato"),
        "another plant changed too"
    );
}

/// PRD-012: Hold stops watering now, and does it the only way Cambium can —
/// by asking Heartwood to close everything.
#[tokio::test(flavor = "multi_thread")]
async fn hold_closes_everything_and_blocks_new_requests() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let mut hw = heartwood(port, &topics).await;
    let b = bus(port, "cambium-5").await;
    let mut svc = service(dir.path(), &topics).await;

    svc.apply(&b, Ts(1_000), SiteCommand::Hold { until: None })
        .await
        .expect("hold");
    assert_eq!(
        next_command(&mut hw).await,
        Command::CloseAll,
        "hold must stop what is running"
    );
    assert!(svc.is_held(Ts(1_000)), "the site is not on hold");
    assert!(
        svc.is_held(Ts(1_000_000)),
        "a hold with no end time must not expire on its own"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_timed_hold_expires_and_resume_clears_it() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let b = bus(port, "cambium-6").await;
    let mut svc = service(dir.path(), &topics).await;

    svc.apply(
        &b,
        Ts(1_000),
        SiteCommand::Hold {
            until: Some(Ts(2_000)),
        },
    )
    .await
    .expect("hold");
    assert!(svc.is_held(Ts(1_500)));
    assert!(!svc.is_held(Ts(2_000)), "a timed hold did not expire");

    svc.apply(&b, Ts(1_500), SiteCommand::Resume)
        .await
        .expect("resume");
    assert!(!svc.is_held(Ts(1_500)), "resume did not clear the hold");
}

/// A hold a person set before leaving must survive a reboot (PRD-012).
#[tokio::test(flavor = "multi_thread")]
async fn hold_and_away_survive_a_restart() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let b = bus(port, "cambium-7").await;
    {
        let mut svc = service(dir.path(), &topics).await;
        svc.apply(&b, Ts(0), SiteCommand::Hold { until: None })
            .await
            .expect("hold");
        svc.apply(&b, Ts(0), SiteCommand::SetAway { away: true })
            .await
            .expect("away");
    }
    let mut svc = service(dir.path(), &topics).await;
    svc.load_switches().await.expect("load");
    assert!(
        svc.is_held(Ts(10_000)),
        "the hub resumed watering because it rebooted"
    );
}

/// HUB-027: an outlook older than six hours is unknown, so no rain skip and no
/// heat boost. Six days of wrong forecasts is what DEC-020 came from; acting on
/// a stale one is the same mistake with less excuse.
///
/// Aged from the `at` Canopy stamped on it, **not** from when this process
/// happened to receive it. `hub/weather` is retained, so a Cambium that
/// restarts is handed whatever is sitting there — and timing from receipt
/// meant a week-old forecast from a Canopy that had gone quiet was read as
/// current, for ever.
#[tokio::test(flavor = "multi_thread")]
async fn a_stale_weather_outlook_is_treated_as_unknown() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let _b = bus(port, "cambium-8").await;
    let mut svc = service(dir.path(), &topics).await;

    let outlook = tendrix_seed::decide::WeatherOutlook {
        rain_next_12h_mm: 8.0,
        max_temp_next_24h_c: Some(33.0),
    };
    let _ = svc.absorb(Ts(1_000), &weather_msg(&topics, &outlook, Ts(1_000)));

    let fresh = svc.weather_now(Ts(1_000 + 3_600));
    assert_eq!(fresh, outlook, "a fresh outlook was discarded");

    let stale = svc.weather_now(Ts(1_000 + 7 * 3_600));
    assert_eq!(
        stale,
        tendrix_seed::decide::WeatherOutlook::default(),
        "a seven-hour-old outlook is still being used"
    );
}

/// The retained message, and the whole reason the timestamp has to travel.
///
/// Cambium restarts and the broker hands it the outlook that was retained
/// hours ago. Timed from receipt it is brand new; timed from `at` it is what
/// it is.
#[tokio::test(flavor = "multi_thread")]
async fn a_retained_outlook_does_not_become_fresh_by_being_redelivered() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let _b = bus(port, "cambium-8b").await;
    let mut svc = service(dir.path(), &topics).await;

    let outlook = tendrix_seed::decide::WeatherOutlook {
        rain_next_12h_mm: 8.0,
        max_temp_next_24h_c: Some(33.0),
    };
    let forecast_at = Ts(100_000);
    let restarted_at = Ts(100_000 + 7 * 3_600);

    // Received now, forecast seven hours ago.
    let _ = svc.absorb(restarted_at, &weather_msg(&topics, &outlook, forecast_at));

    assert_eq!(
        svc.weather_now(restarted_at),
        tendrix_seed::decide::WeatherOutlook::default(),
        "a seven-hour-old forecast is unknown the moment it arrives, \
         however recently it was delivered"
    );
}

/// An outlook that states no time cannot be aged, and HUB-027 is about age.
#[tokio::test(flavor = "multi_thread")]
async fn an_outlook_with_no_timestamp_is_not_used() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let _b = bus(port, "cambium-8c").await;
    let mut svc = service(dir.path(), &topics).await;

    let msg = tendrix_hub_common::bus::Incoming {
        topic: topics.weather(),
        payload: v1::WeatherOutlook {
            at: 0,
            rain_next_12h_mm: 8.0,
            max_temp_next_24h_c: Some(33.0),
        }
        .encode_to_vec(),
    };
    let _ = svc.absorb(Ts(1_000), &msg);

    assert_eq!(
        svc.weather_now(Ts(1_000)),
        tendrix_seed::decide::WeatherOutlook::default(),
        "an outlook that cannot be shown to be fresh is unknown"
    );
}

/// A forecast dated ahead of the hub's clock never ages, because age
/// saturates at zero. If it says rain, nothing is watered until the clock
/// catches up.
#[tokio::test(flavor = "multi_thread")]
async fn an_outlook_from_the_future_is_not_used() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let _b = bus(port, "cambium-8d").await;
    let mut svc = service(dir.path(), &topics).await;

    let outlook = tendrix_seed::decide::WeatherOutlook {
        rain_next_12h_mm: 8.0,
        max_temp_next_24h_c: Some(33.0),
    };
    let now = Ts(100_000);

    // A little skew is ordinary and accepted.
    let _ = svc.absorb(now, &weather_msg(&topics, &outlook, Ts(100_000 + 60)));
    assert_eq!(svc.weather_now(now), outlook, "a minute of skew is fine");

    // A day ahead is a wrong clock, and the shape that does lasting damage.
    let mut svc = service(dir.path(), &topics).await;
    let _ = svc.absorb(now, &weather_msg(&topics, &outlook, Ts(100_000 + 86_400)));
    assert_eq!(
        svc.weather_now(now),
        tendrix_seed::decide::WeatherOutlook::default(),
        "a forecast from tomorrow would hold watering for a day"
    );
}

/// An outlook on `hub/weather`, stamped with when it was forecast.
fn weather_msg(
    topics: &Topics,
    outlook: &tendrix_seed::decide::WeatherOutlook,
    at: Ts,
) -> tendrix_hub_common::bus::Incoming {
    tendrix_hub_common::bus::Incoming {
        topic: topics.weather(),
        payload: v1::WeatherOutlook {
            at: at.0,
            rain_next_12h_mm: outlook.rain_next_12h_mm,
            max_temp_next_24h_c: outlook.max_temp_next_24h_c,
        }
        .encode_to_vec(),
    }
}

/// HUB-021: a new soil reading ticks immediately rather than waiting up to a
/// minute. A zone crossing its trigger should not wait for the clock.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_soil_reading_asks_for_an_immediate_tick() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let _b = bus(port, "cambium-9").await;
    let mut svc = service(dir.path(), &topics).await;

    let telemetry = v1::Telemetry {
        at: 1_000,
        device_id: "root-1".to_owned(),
        battery_mv: 3_000,
        rssi_dbm: -60,
        reading: Some(v1::telemetry::Reading::Soil(v1::SoilReading {
            sensor: Some(v1::SensorId { value: 1 }),
            moisture_pct: 21.0,
            soil_temp_c: None,
            ec_ms_cm: None,
        })),
    };
    let msg = tendrix_hub_common::bus::Incoming {
        topic: topics.device_telemetry("root-1"),
        payload: telemetry.encode_to_vec(),
    };
    assert!(
        svc.absorb(Ts(1_000), &msg),
        "a soil reading should ask for an immediate tick (HUB-021)"
    );

    // And a reading for a sensor with no zone must not.
    let mut other = telemetry.clone();
    other.reading = Some(v1::telemetry::Reading::Soil(v1::SoilReading {
        sensor: Some(v1::SensorId { value: 99 }),
        moisture_pct: 21.0,
        soil_temp_c: None,
        ec_ms_cm: None,
    }));
    let msg = tendrix_hub_common::bus::Incoming {
        topic: topics.device_telemetry("root-99"),
        payload: other.encode_to_vec(),
    };
    assert!(
        !svc.absorb(Ts(1_000), &msg),
        "a reading for an unknown zone triggered a tick"
    );
}

/// SAF-009: Heartwood closes everything if these stop.
#[tokio::test(flavor = "multi_thread")]
async fn a_heartbeat_reaches_heartwood() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let watcher = bus(port, "heartwood-hb").await;
    let mut beats = watcher
        .subscribe(&topics.cambium_heartbeat(), Qos::AtLeastOnce)
        .await
        .expect("subscribe");

    let b = bus(port, "cambium-10").await;
    let svc = service(dir.path(), &topics).await;
    svc.heartbeat(&b, Ts(1_000)).await;

    let msg = tokio::time::timeout(PATIENCE, beats.recv())
        .await
        .expect("a heartbeat should arrive")
        .expect("bus open");
    let hb = v1::Heartbeat::decode(msg.payload.as_slice()).expect("decode");
    assert_eq!(hb.service, "cambium");
    assert_eq!(hb.at, 1_000);
}

/// While on hold, decisions still run — the app should still show a dry zone —
/// but Heartwood is not asked to water.
#[tokio::test(flavor = "multi_thread")]
async fn a_held_site_does_not_ask_heartwood_to_water() {
    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let mut hw = heartwood(port, &topics).await;
    let b = bus(port, "cambium-11").await;
    let mut svc = service(dir.path(), &topics).await;

    svc.apply(&b, Ts(1_000), SiteCommand::Hold { until: None })
        .await
        .expect("hold");
    assert_eq!(next_command(&mut hw).await, Command::CloseAll);

    // A very dry zone in Auto mode would normally be watered.
    svc.cambium.set_mode(ZoneId(2), Mode::Auto);
    svc.cambium.record_moisture(ZoneId(2), 5.0, Ts(1_000));
    svc.tick(&b, Ts(1_100)).await.expect("tick");

    let quiet = tokio::time::timeout(Duration::from_millis(600), hw.recv()).await;
    assert!(
        quiet.is_err(),
        "the site is on hold but Heartwood was asked to water: {quiet:?}"
    );
}

/// HUB-025 says *one* summary. Publishing the held notifications individually
/// would wake someone with a burst of pushes at 07:00 — the exact thing quiet
/// hours exist to avoid — so this checks the wire, not just the queue.
#[tokio::test(flavor = "multi_thread")]
async fn the_quiet_hours_summary_is_a_single_message() {
    use tendrix_cambium::Notification;
    use tendrix_cambium_svc::quiet::QuietHours;

    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");

    let watcher = bus(port, "pollen").await;
    let mut notes = watcher
        .subscribe(&topics.notify(), Qos::AtLeastOnce)
        .await
        .expect("subscribe");

    let b = bus(port, "cambium-summary").await;
    let mut svc = service(dir.path(), &topics).await;
    svc.notifications = NotificationQueue::new(QuietHours::default_hours(), 0);

    // Healthy readings for both zones, so the 07:00 tick produces nothing of
    // its own — a fresh notification at 07:00 is not "held" and is correctly
    // sent on its own, which would just obscure what this test is about.
    let night = Ts(23 * 3_600);
    for zone in 1..=2_u16 {
        svc.cambium.record_moisture(ZoneId(zone), 40.0, night);
    }

    // Three routine notifications at 23:00, then the clock reaches 07:00.
    for zone in 1..=3_u16 {
        svc.notify_for_test(
            &b,
            night,
            Notification::ZoneDry {
                zone: ZoneId(zone),
                pct: 20.0,
            },
        )
        .await;
    }
    let quiet = tokio::time::timeout(Duration::from_millis(400), notes.recv()).await;
    assert!(quiet.is_err(), "something was published during the night");

    svc.tick(&b, Ts(24 * 3_600 + 7 * 3_600))
        .await
        .expect("tick");

    // The 07:00 tick legitimately produces notifications of its own — the
    // night-old readings are stale by then — so collect everything published
    // and check the held ones arrived as exactly one summary and not
    // individually.
    let mut summaries = Vec::new();
    let mut loose_zone_dry = 0;
    while let Ok(Some(msg)) = tokio::time::timeout(Duration::from_millis(500), notes.recv()).await {
        match v1::Notification::decode(msg.payload.as_slice())
            .expect("decode")
            .kind
        {
            Some(v1::notification::Kind::Summary(s)) => summaries.push(s),
            Some(v1::notification::Kind::ZoneDry(_)) => loose_zone_dry += 1,
            _ => {}
        }
    }

    assert_eq!(
        summaries.len(),
        1,
        "expected exactly one summary, got {}",
        summaries.len()
    );
    assert_eq!(
        summaries[0].items.len(),
        3,
        "the summary lost notifications"
    );
    assert_eq!(
        loose_zone_dry, 0,
        "a held notification was also sent on its own"
    );
}

// ---------------------------------------------------------------------------
// Decoding what arrives on `hub/cambium/cmd` (added with P1-T12)
// ---------------------------------------------------------------------------

/// `command_from` is the validation boundary for everything outside the hub:
/// hub-api, Pollen and Graft all write this topic. What it accepts, Cambium
/// acts on — so what it rejects matters more than what it accepts.
#[test]
fn only_a_valid_command_on_the_command_topic_is_decoded() {
    use tendrix_cambium_svc::service::command_from;
    use tendrix_hub_common::bus::Incoming;

    let topics = Topics::new("home-1").expect("site");
    let msg = |topic: String, payload: Vec<u8>| Incoming { topic, payload };

    let good = v1::CambiumCommand {
        at: 100,
        command_id: String::new(),
        kind: Some(v1::cambium_command::Kind::WaterNow(
            v1::cambium_command::WaterNow {
                zone: Some(v1::ZoneId { value: 1 }),
                duration_s: 300,
            },
        )),
    };
    assert_eq!(
        command_from(&topics, &msg(topics.cambium_cmd(), good.encode_to_vec())),
        Some(SiteCommand::WaterNow {
            zone: ZoneId(1),
            duration_s: 300,
        })
    );

    // The same message on another topic is not a command. Without this check a
    // service that subscribed with a wildcard would act on its own output.
    assert_eq!(
        command_from(&topics, &msg(topics.hub_action(), good.encode_to_vec())),
        None,
        "a command was taken from a topic it did not arrive on"
    );

    // Undecodable bytes.
    assert_eq!(
        command_from(&topics, &msg(topics.cambium_cmd(), vec![0xff; 8])),
        None
    );

    // Decodable but not valid: an hour-long manual run (PRD-011 allows 1–15
    // minutes). Dropped here rather than clamped, so nobody is quietly given
    // something they did not ask for.
    let too_long = v1::CambiumCommand {
        at: 100,
        command_id: String::new(),
        kind: Some(v1::cambium_command::Kind::WaterNow(
            v1::cambium_command::WaterNow {
                zone: Some(v1::ZoneId { value: 1 }),
                duration_s: 3_600,
            },
        )),
    };
    assert_eq!(
        command_from(
            &topics,
            &msg(topics.cambium_cmd(), too_long.encode_to_vec())
        ),
        None,
        "an out-of-range manual run was accepted"
    );
}

/// CLD-031: each request is answered under its own id, and only by the
/// service that knows. "Water now" is Heartwood's to answer, so Cambium passes
/// the id on and says nothing itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_is_answered_by_whoever_settles_it() {
    use v1::cambium_command::{Approve, Kind, SetMode, WaterNow};

    let port = broker::start().await;
    let topics = Topics::new(SITE).expect("site");
    let dir = tempfile::tempdir().expect("tempdir");
    let mut svc = service(dir.path(), &topics).await;
    let mut hw = heartwood(port, &topics).await;
    let mut outcomes = bus(port, "pollen")
        .await
        .subscribe(&topics.outcome(), Qos::AtLeastOnce)
        .await
        .expect("subscribe");
    let b = bus(port, "cambium").await;

    let zone = |value| Some(v1::ZoneId { value });
    let water = |z, duration_s| {
        Kind::WaterNow(WaterNow {
            zone: zone(z),
            duration_s,
        })
    };
    let mode = |z| {
        Kind::SetMode(SetMode {
            zone: zone(z),
            mode: v1::Mode::Auto as i32,
        })
    };
    // A zone configuration does not decode as a `Command`, so its id is the
    // one most easily lost.
    let mut unknown_plant = ZoneConfig::new(ZoneId(1), "Basil", "basil", ValveId(1));
    unknown_plant.profile_key = "no_such_plant".into();

    for (id, kind) in [
        ("water", water(1, 300)),
        ("water-unknown", water(9, 300)),
        ("water-too-long", water(1, 3_600)),
        ("mode", mode(1)),
        ("mode-unknown", mode(9)),
        ("approve-unknown", Kind::Approve(Approve { zone: zone(9) })),
        (
            "config-bad",
            Kind::SetZoneConfig(v1::ZoneConfig::from(unknown_plant)),
        ),
    ] {
        let msg = Incoming {
            topic: topics.cambium_cmd(),
            payload: v1::CambiumCommand {
                at: 0,
                command_id: id.to_owned(),
                kind: Some(kind),
            }
            .encode_to_vec(),
        };
        assert!(svc.receive(&b, Ts(1_000), &msg).await.expect("receive"));
    }

    let asked = tokio::time::timeout(PATIENCE, hw.recv())
        .await
        .expect("Heartwood is asked")
        .expect("bus open");
    assert_eq!(
        asked.command_id(),
        "water",
        "the id travels with the command"
    );

    let mut got = Vec::new();
    for _ in 0..6 {
        let msg = tokio::time::timeout(PATIENCE, outcomes.recv())
            .await
            .expect("an outcome")
            .expect("bus open");
        let o = v1::CommandOutcome::decode(msg.payload.as_slice()).expect("decode");
        got.push((o.command_id, o.ok, o.reason.unwrap_or_default()));
    }
    let refused = |id: &str, why: &str| (id.to_owned(), false, why.to_owned());
    assert_eq!(
        got,
        [
            refused("water-unknown", "unknown_zone"),
            refused("water-too-long", "invalid"),
            ("mode".to_owned(), true, String::new()),
            refused("mode-unknown", "unknown_zone"),
            refused("approve-unknown", "unknown_zone"),
            refused("config-bad", "invalid"),
        ]
    );
}
