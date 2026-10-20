//! The weather outlook, per site (P3-T09, CLD-004, HUB-027).
//!
//! Two decisions, and the second is the one with teeth. Reading
//! Open-Meteo's answer is arithmetic. Deciding *whether to publish* is
//! not: `down/weather` is retained, so whatever is published stays on
//! the topic until it is replaced, and a hub stamps nothing itself —
//! HUB-027 ages the forecast by the `at` inside the message.
//!
//! So a forecast republished with a fresh timestamp every hour would be
//! permanently young even if Open-Meteo had been down for a week, and
//! "no rain expected" would hold watering for ever. The Done-when says
//! an outage keeps the last value *with its timestamp*, and that is why.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use tendrix_canopy_workers::weather::{self, Outlook};

/// Open-Meteo's shape: hourly arrays, starting at the current hour.
fn forecast(rain: &[f64], temp: &[f64]) -> String {
    let times: Vec<String> = (0..rain.len())
        .map(|h| format!("\"2026-10-21T{:02}:00\"", h % 24))
        .collect();
    format!(
        "{{\"hourly\":{{\"time\":[{}],\"precipitation\":[{}],\"temperature_2m\":[{}]}}}}",
        times.join(","),
        rain.iter()
            .map(f64::to_string)
            .collect::<Vec<_>>()
            .join(","),
        temp.iter()
            .map(f64::to_string)
            .collect::<Vec<_>>()
            .join(","),
    )
}

const AT: u64 = 1_792_000_000;

// --- CLD-004: what the outlook is ----------------------------------------

#[test]
fn rain_is_the_next_twelve_hours_and_no_more() {
    // One millimetre an hour for a day. The first twelve count.
    let body = forecast(&[1.0; 24], &[20.0; 24]);
    let o = weather::parse(&body, AT).expect("a forecast");

    assert!(
        (o.rain_next_12h_mm - 12.0).abs() < 0.001,
        "got {}",
        o.rain_next_12h_mm
    );
}

#[test]
fn the_maximum_temperature_is_the_next_twenty_four_hours() {
    let mut temp = vec![10.0; 48];
    temp[23] = 31.0; // inside the window
    temp[30] = 40.0; // outside it, and must not win
    let o = weather::parse(&forecast(&[0.0; 48], &temp), AT).expect("a forecast");

    assert_eq!(o.max_temp_next_24h_c, Some(31.0));
}

/// A short answer is used for what it covers rather than refused. Half a
/// day of forecast is worth more than none, and the alternative is a hub
/// with no outlook at all.
#[test]
fn a_forecast_shorter_than_the_window_is_still_used() {
    let o = weather::parse(&forecast(&[2.0; 6], &[25.0; 6]), AT).expect("a short forecast");

    assert!((o.rain_next_12h_mm - 12.0).abs() < 0.001);
    assert_eq!(o.max_temp_next_24h_c, Some(25.0));
}

#[test]
fn the_outlook_is_stamped_with_when_it_was_fetched() {
    let o = weather::parse(&forecast(&[0.0; 24], &[20.0; 24]), AT).expect("a forecast");
    assert_eq!(o.at, AT);
}

// --- what is refused ------------------------------------------------------

#[test]
fn an_answer_that_is_not_a_forecast_is_refused() {
    for body in [
        "",
        "not json",
        "{}",
        "{\"hourly\":{}}",
        "{\"error\":true,\"reason\":\"No data\"}",
    ] {
        assert!(
            weather::parse(body, AT).is_none(),
            "accepted {body:?} as a forecast"
        );
    }
}

/// An answer with times but no measurements is not a forecast of zero
/// rain — it is an answer we cannot read, and publishing "no rain" from
/// it would stop a rain skip that should have happened.
#[test]
fn an_answer_with_no_precipitation_is_refused_rather_than_read_as_dry() {
    let body = "{\"hourly\":{\"time\":[\"2026-10-21T00:00\"],\"temperature_2m\":[20.0]}}";
    assert!(weather::parse(body, AT).is_none());
}

// --- the Done-when: an outage keeps the last value, with its timestamp ----

/// Nothing is published when the fetch fails, so the retained message
/// stays exactly as it was — the same bytes and the same `at`.
///
/// Republishing the cached outlook with a new timestamp would be the
/// HUB-027 bug one layer up: a week-old forecast that never ages, and
/// a "rain expected" that holds watering for ever.
#[test]
fn an_outage_publishes_nothing() {
    let mut held = weather::Cache::default();
    let site = "7c21aa10-0000-4000-8000-000000000001";

    let first = held
        .absorb(site, weather::parse(&forecast(&[3.0; 12], &[22.0; 24]), AT))
        .expect("the first forecast is worth publishing");
    assert_eq!(first.at, AT);

    // Open-Meteo is down an hour later: `parse` gave nothing.
    assert!(
        held.absorb(site, None).is_none(),
        "an outage must not put anything on a retained topic"
    );
    // And what is held is still the original, with its original time.
    assert_eq!(held.latest(site).map(|o| o.at), Some(AT));
}

/// A forecast identical to the one already published is not republished
/// either. On a retained topic that is a write per site per hour that
/// changes nothing, and every one of them would reset the age a hub
/// reads.
#[test]
fn an_unchanged_forecast_is_not_republished() {
    let mut held = weather::Cache::default();
    let site = "a-site";
    let body = forecast(&[3.0; 12], &[22.0; 24]);

    held.absorb(site, weather::parse(&body, AT))
        .expect("the first one");
    assert!(
        held.absorb(site, weather::parse(&body, AT + 3_600))
            .is_none(),
        "the same numbers an hour later are not news"
    );
    assert_eq!(
        held.latest(site).map(|o| o.at),
        Some(AT),
        "and the held timestamp is still when the forecast last changed"
    );
}

#[test]
fn a_changed_forecast_is_published_with_the_new_time() {
    let mut held = weather::Cache::default();
    let site = "a-site";
    held.absorb(site, weather::parse(&forecast(&[0.0; 12], &[22.0; 24]), AT))
        .expect("the first one");

    let next = held
        .absorb(
            site,
            weather::parse(&forecast(&[8.0; 12], &[22.0; 24]), AT + 3_600),
        )
        .expect("rain is news");
    assert_eq!(next.at, AT + 3_600);
    assert!((next.rain_next_12h_mm - 96.0).abs() < 0.01);
}

#[test]
fn each_site_is_held_separately() {
    let mut held = weather::Cache::default();
    held.absorb(
        "seoul",
        weather::parse(&forecast(&[9.0; 12], &[28.0; 24]), AT),
    )
    .expect("seoul");
    held.absorb(
        "london",
        weather::parse(&forecast(&[1.0; 12], &[14.0; 24]), AT),
    )
    .expect("london");

    assert_eq!(
        held.latest("seoul").and_then(|o| o.max_temp_next_24h_c),
        Some(28.0)
    );
    assert_eq!(
        held.latest("london").and_then(|o| o.max_temp_next_24h_c),
        Some(14.0)
    );
    assert_eq!(held.latest("paris"), None);
}

// --- where it goes --------------------------------------------------------

#[test]
fn the_topic_is_the_sites_own_downlink() {
    assert_eq!(
        weather::topic("7c21aa10-0000-4000-8000-000000000001"),
        "canopy/7c21aa10-0000-4000-8000-000000000001/down/weather"
    );
}

#[test]
fn the_outlook_encodes_as_the_message_a_hub_decodes() {
    use prost::Message as _;
    let o = Outlook {
        at: AT,
        rain_next_12h_mm: 4.5,
        max_temp_next_24h_c: Some(29.0),
    };
    let wire = tendrix_genome::v1::WeatherOutlook::decode(o.encode().as_slice()).expect("decode");

    assert_eq!(wire.at, AT);
    assert!((wire.rain_next_12h_mm - 4.5).abs() < 0.001);
    assert_eq!(wire.max_temp_next_24h_c, Some(29.0));
}

/// A publish that fails must not be recorded as published.
///
/// The cache is what stops an unchanged forecast being republished, so
/// an entry left behind after a failed publish means the next sweep
/// sees "no change" and sends nothing — and the hub has no outlook at
/// all until the weather does something different.
#[test]
fn a_failed_publish_is_retried_next_sweep() {
    let mut held = weather::Cache::default();
    let site = "a-site";
    let body = forecast(&[3.0; 12], &[22.0; 24]);

    held.absorb(site, weather::parse(&body, AT))
        .expect("worth publishing");
    // The broker refused it, so the sweep forgets it.
    held.forget(site);

    assert!(
        held.absorb(site, weather::parse(&body, AT + 3_600))
            .is_some(),
        "the same forecast is published again after a failed attempt"
    );
}

#[test]
fn the_url_asks_open_meteo_for_what_cld_004_needs() {
    let u = weather::url(37.5665, 126.9780);
    assert!(u.starts_with("https://api.open-meteo.com/"), "{u}");
    assert!(u.contains("precipitation"), "{u}");
    assert!(u.contains("temperature_2m"), "{u}");
    // Two days: the temperature window is twenty-four hours and the
    // answer starts at the current hour, so one day is sometimes short.
    assert!(u.contains("forecast_days=2"), "{u}");
    assert!(u.contains("37.5665") && u.contains("126.9780"), "{u}");
}

/// SEC-020: the location is sent at about a kilometre, not to the metre.
#[test]
fn the_location_is_not_sent_more_precisely_than_the_weather_needs() {
    let u = weather::url(37.566_535_9, 126.977_969_1);
    assert!(u.contains("37.5665") && !u.contains("37.56653"), "{u}");
}

// --- when a site is fetched ----------------------------------------------

/// A site created after the worker started must not wait an hour.
///
/// The first version swept every site on a one-hour timer, so a site
/// enrolled a minute after the sweep had no outlook for fifty-nine of
/// them — and a hub with no outlook waters as though the forecast were
/// unknown (HUB-027), ignoring rain it was told about. Found by the
/// smoke test, which creates its site after the stack is up.
#[test]
fn a_site_never_fetched_is_due_immediately() {
    let held = weather::Cache::default();
    assert!(
        held.due("brand-new", AT),
        "a site with no outlook is due now"
    );
}

#[test]
fn a_site_fetched_within_the_hour_is_not_due_again() {
    let mut held = weather::Cache::default();
    held.attempted("a-site", AT);

    assert!(!held.due("a-site", AT + 59 * 60));
    assert!(held.due("a-site", AT + 60 * 60), "an hour later it is");
}

/// CLD-004 says cached hourly, and Open-Meteo has a fair-use policy
/// rather than an API key. An outage must not turn into a request a
/// minute for every site.
#[test]
fn a_failed_fetch_does_not_retry_before_the_next_hour() {
    let mut held = weather::Cache::default();
    // The sweep records the attempt whether or not it succeeded.
    held.attempted("a-site", AT);
    assert!(held.absorb("a-site", None).is_none());

    assert!(
        !held.due("a-site", AT + 10 * 60),
        "ten minutes after a failure is too soon to ask again"
    );
    assert!(held.due("a-site", AT + 60 * 60));
}
