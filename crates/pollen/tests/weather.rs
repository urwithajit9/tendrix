//! The weather outlook on its way from Canopy to Cambium (P3-T08,
//! HUB-054, HUB-027).
//!
//! Canopy publishes a retained `WeatherOutlook` on
//! `canopy/<site>/down/weather`; the hub republishes it on `hub/weather`,
//! retained, where Cambium reads it. Three lines of plumbing and one
//! decision that matters: **what not to pass on.**
//!
//! The outlook is the only input to Tendrix that can stop watering
//! happening at all. `RainExpected` is a hold, so an outlook that says
//! rain and never expires is a garden that is never watered — and
//! "never expires" is what a timestamp in the future means. DEC-020 came
//! from six days of wrong forecasts; this is the same mistake with a
//! clock instead of a forecaster.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use prost::Message as _;
use tendrix_genome::v1 as pb;
use tendrix_pollen::weather::{Refused, Weather, MAX_AGE_S, MAX_SKEW_S};

const NOW: u64 = 1_792_000_000;

fn outlook(at: u64, rain_mm: f32) -> Vec<u8> {
    pb::WeatherOutlook {
        at,
        rain_next_12h_mm: rain_mm,
        max_temp_next_24h_c: Some(31.0),
    }
    .encode_to_vec()
}

fn decode(bytes: &[u8]) -> pb::WeatherOutlook {
    pb::WeatherOutlook::decode(bytes).expect("an outlook we just passed through")
}

// --- HUB-054 -------------------------------------------------------------

#[test]
fn a_fresh_outlook_is_passed_on() {
    let mut w = Weather::default();
    let republish = w.accept(&outlook(NOW, 8.0), NOW).expect("a fresh outlook");

    let got = decode(&republish);
    assert_eq!(got.at, NOW);
    assert!((got.rain_next_12h_mm - 8.0).abs() < f32::EPSILON);
}

/// The republished bytes are the ones that arrived.
///
/// Not re-encoded from a decoded struct: `at` is what Cambium's
/// staleness rule reads, and a field this build does not know about is
/// one a later Cambium might. Passing the payload through verbatim
/// cannot drop either.
#[test]
fn the_outlook_is_republished_byte_for_byte() {
    let mut w = Weather::default();
    let raw = outlook(NOW, 8.0);

    assert_eq!(w.accept(&raw, NOW).expect("accepted"), raw);
}

#[test]
fn what_is_held_is_the_newest_accepted() {
    let mut w = Weather::default();
    assert_eq!(w.latest(), None, "nothing until Canopy says something");

    w.accept(&outlook(NOW, 8.0), NOW).expect("first");
    assert_eq!(w.latest().map(|o| o.at), Some(NOW));

    w.accept(&outlook(NOW + 3_600, 0.0), NOW + 3_600)
        .expect("an hour later");
    assert_eq!(w.latest().map(|o| o.at), Some(NOW + 3_600));
}

// --- what is not passed on ----------------------------------------------

#[test]
fn something_that_is_not_an_outlook_is_refused() {
    let mut w = Weather::default();
    assert_eq!(
        w.accept(b"\xff\xff\xff not protobuf", NOW),
        Err(Refused::Malformed)
    );
}

/// An outlook already past its usefulness must not be republished.
///
/// Cambium times staleness from when *it* received the message, so a
/// retained one is stamped fresh every time Cambium restarts. A stale
/// outlook that reaches `hub/weather` therefore does not expire — it
/// becomes permanent, and the one that says rain stops watering for
/// good.
#[test]
fn an_outlook_that_is_already_stale_is_refused() {
    let mut w = Weather::default();

    let just_inside = NOW - MAX_AGE_S;
    assert!(
        w.accept(&outlook(just_inside, 8.0), NOW).is_ok(),
        "exactly six hours old is still usable"
    );

    let mut w = Weather::default();
    assert_eq!(
        w.accept(&outlook(NOW - MAX_AGE_S - 1, 8.0), NOW),
        Err(Refused::Stale)
    );
}

/// The one that never expires.
///
/// A forecast stamped in the future stays "fresh" for as long as the
/// clock takes to catch up. If it says rain, nothing is watered until
/// then. A hub whose own clock is behind would otherwise do this to
/// itself.
#[test]
fn an_outlook_from_the_future_is_refused() {
    let mut w = Weather::default();

    assert!(
        w.accept(&outlook(NOW + MAX_SKEW_S, 8.0), NOW).is_ok(),
        "a little skew between two clocks is ordinary"
    );

    let mut w = Weather::default();
    assert_eq!(
        w.accept(&outlook(NOW + MAX_SKEW_S + 1, 8.0), NOW),
        Err(Refused::FromTheFuture)
    );
}

/// Reconnecting re-delivers the retained message. Republishing it would
/// churn `hub/weather` for nothing, and on a flapping link that is a
/// retained-message write per reconnect.
#[test]
fn the_same_outlook_arriving_again_is_not_republished() {
    let mut w = Weather::default();
    let raw = outlook(NOW, 8.0);
    w.accept(&raw, NOW).expect("the first time");

    assert_eq!(w.accept(&raw, NOW), Err(Refused::NotNewer));
}

#[test]
fn an_older_outlook_does_not_replace_a_newer_one() {
    let mut w = Weather::default();
    w.accept(&outlook(NOW, 0.0), NOW).expect("the newer one");

    assert_eq!(
        w.accept(&outlook(NOW - 60, 8.0), NOW),
        Err(Refused::NotNewer),
        "a late delivery must not undo the forecast that replaced it"
    );
    assert_eq!(w.latest().map(|o| o.at), Some(NOW));
}

#[test]
fn a_refusal_says_which_so_a_log_line_can_tell_them_apart() {
    // They mean very different things: `stale` is a Canopy that has
    // stopped publishing, `from_the_future` is a clock wrong somewhere,
    // `malformed` is a version mismatch, `not_newer` is ordinary.
    let names: Vec<&str> = [
        Refused::Malformed,
        Refused::Stale,
        Refused::FromTheFuture,
        Refused::NotNewer,
    ]
    .iter()
    .map(|r| r.name())
    .collect();

    assert_eq!(
        names,
        vec!["malformed", "stale", "from_the_future", "not_newer"]
    );
}

// --- the topic ------------------------------------------------------------

#[test]
fn the_local_topic_is_the_one_cambium_subscribes_to() {
    assert_eq!(tendrix_pollen::weather::LOCAL_TOPIC, "hub/weather");
}
