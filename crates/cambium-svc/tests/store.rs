//! `cambium.db`: zones, state and approvals (P1-T09, HUB-026).
//!
//! The expiry is the part with teeth. An approval is a person saying "yes,
//! water that zone" — PRD's Ask mode (F3). If it outlived the moment, a hub
//! that came back a week later would water on a week-old tap, which is the
//! opposite of what Ask mode promises.

// Test-harness helpers: `allow-expect-in-tests` and friends only cover `#[test]`
// functions, not the helpers they call.
#![allow(clippy::expect_used, clippy::panic)]

use tendrix_cambium_svc::store::{Store, APPROVAL_TTL_S};
use tendrix_seed::time::{Ts, HOUR};
use tendrix_seed::zone::{Mode, MoistureReading, ZoneConfig, ZoneState};
use tendrix_seed::{ValveId, ZoneId};

async fn store() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let s = Store::open(&dir.path().join("cambium.db"))
        .await
        .expect("open");
    (s, dir)
}

fn zone(id: u16, name: &str) -> ZoneConfig {
    ZoneConfig::new(ZoneId(id), name, "basil", ValveId(id))
}

#[tokio::test]
async fn a_zone_survives_a_restart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("cambium.db");
    {
        let s = Store::open(&path).await.expect("open");
        s.save_zone(&zone(1, "Basil pot").outdoor().with_mode(Mode::Ask))
            .await
            .expect("save");
    }
    let s = Store::open(&path).await.expect("reopen");
    let zones = s.zones().await.expect("load");
    assert_eq!(zones.len(), 1);
    assert_eq!(zones[0].name, "Basil pot");
    assert_eq!(zones[0].mode, Mode::Ask);
    assert!(zones[0].outdoor, "the outdoor flag was lost");
    assert!(!zones[0].windows.is_empty(), "the windows were lost");
}

#[tokio::test]
async fn saving_a_zone_again_replaces_it() {
    let (s, _dir) = store().await;
    s.save_zone(&zone(1, "Original")).await.expect("save");
    s.save_zone(&zone(1, "Renamed").with_mode(Mode::Watch))
        .await
        .expect("save again");
    let zones = s.zones().await.expect("load");
    assert_eq!(zones.len(), 1, "a second row was created");
    assert_eq!(zones[0].name, "Renamed");
    assert_eq!(zones[0].mode, Mode::Watch);
}

#[tokio::test]
async fn a_zone_can_be_removed() {
    let (s, _dir) = store().await;
    s.save_zone(&zone(1, "One")).await.expect("save");
    s.save_zone(&zone(2, "Two")).await.expect("save");
    s.delete_zone(ZoneId(1)).await.expect("delete");
    let zones = s.zones().await.expect("load");
    assert_eq!(zones.len(), 1);
    assert_eq!(zones[0].id, ZoneId(2));
}

/// The daily watering counter lives here. Losing it across a restart would let
/// a zone exceed its budget, which is Seed's half of the daily limit.
#[tokio::test]
async fn zone_state_survives_a_restart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("cambium.db");
    let state = ZoneState {
        moisture: Some(MoistureReading {
            pct: 28.5,
            at: Ts(1_000),
        }),
        watering_now: false,
        last_watering_end: Some(Ts(900)),
        in_cycle: true,
        approved: false,
        day: 20_370,
        watered_today_s: 11 * 60,
        last_fallback: None,
    };
    {
        let s = Store::open(&path).await.expect("open");
        s.save_state(ZoneId(1), &state).await.expect("save");
    }
    let s = Store::open(&path).await.expect("reopen");
    let got = s.state(ZoneId(1)).await.expect("load").expect("present");
    assert_eq!(got, state, "zone state changed across a restart");
}

// ---------------------------------------------------------------------------
// HUB-026 — approvals expire after 12 hours
// ---------------------------------------------------------------------------

#[test]
fn the_approval_lifetime_is_the_one_the_spec_gives() {
    assert_eq!(APPROVAL_TTL_S, 12 * HOUR, "HUB-026");
}

#[tokio::test]
async fn a_fresh_approval_is_valid() {
    let (s, _dir) = store().await;
    s.approve(ZoneId(1), Ts(1_000)).await.expect("approve");
    assert!(s
        .is_approved(ZoneId(1), Ts(1_000 + HOUR))
        .await
        .expect("check"));
}

/// Twelve hours later the person's "yes" no longer stands.
#[tokio::test]
async fn an_approval_expires_after_twelve_hours() {
    let (s, _dir) = store().await;
    s.approve(ZoneId(1), Ts(1_000)).await.expect("approve");

    assert!(
        s.is_approved(ZoneId(1), Ts(1_000 + APPROVAL_TTL_S - 1))
            .await
            .expect("check"),
        "expired a moment early"
    );
    assert!(
        !s.is_approved(ZoneId(1), Ts(1_000 + APPROVAL_TTL_S))
            .await
            .expect("check"),
        "a 12-hour-old approval is still being honoured"
    );
    assert!(
        !s.is_approved(ZoneId(1), Ts(1_000 + 7 * 24 * HOUR))
            .await
            .expect("check"),
        "a week-old approval is still being honoured"
    );
}

/// Approving one zone must not water another.
#[tokio::test]
async fn an_approval_applies_to_one_zone_only() {
    let (s, _dir) = store().await;
    s.approve(ZoneId(1), Ts(0)).await.expect("approve");
    assert!(s.is_approved(ZoneId(1), Ts(0)).await.expect("check"));
    assert!(!s.is_approved(ZoneId(2), Ts(0)).await.expect("check"));
}

/// Once used, an approval is spent: Ask mode asks again next time.
#[tokio::test]
async fn consuming_an_approval_clears_it() {
    let (s, _dir) = store().await;
    s.approve(ZoneId(1), Ts(0)).await.expect("approve");
    s.consume_approval(ZoneId(1)).await.expect("consume");
    assert!(
        !s.is_approved(ZoneId(1), Ts(0)).await.expect("check"),
        "an approval was reusable"
    );
}

/// An approval given before a restart still counts, if it is still fresh —
/// otherwise a hub restart silently cancels a person's answer.
#[tokio::test]
async fn an_approval_survives_a_restart_while_it_is_fresh() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("cambium.db");
    {
        let s = Store::open(&path).await.expect("open");
        s.approve(ZoneId(1), Ts(1_000)).await.expect("approve");
    }
    let s = Store::open(&path).await.expect("reopen");
    assert!(s
        .is_approved(ZoneId(1), Ts(1_000 + HOUR))
        .await
        .expect("check"));
    assert!(!s
        .is_approved(ZoneId(1), Ts(1_000 + APPROVAL_TTL_S))
        .await
        .expect("check"));
}

/// Expired rows should not accumulate forever.
#[tokio::test]
async fn expired_approvals_are_swept_away() {
    let (s, _dir) = store().await;
    for n in 1..=5 {
        s.approve(ZoneId(n), Ts(0)).await.expect("approve");
    }
    let removed = s
        .sweep_approvals(Ts(APPROVAL_TTL_S + 1))
        .await
        .expect("sweep");
    assert_eq!(removed, 5);
    assert!(!s.is_approved(ZoneId(1), Ts(0)).await.expect("check"));
}

// ---------------------------------------------------------------------------
// Site-wide switches
// ---------------------------------------------------------------------------

/// Hold and Away are site-wide and must outlive a restart: a person who put the
/// site on hold before leaving should not come home to a hub that resumed
/// watering because it rebooted (PRD-012).
#[tokio::test]
async fn hold_and_away_survive_a_restart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("cambium.db");
    {
        let s = Store::open(&path).await.expect("open");
        s.set_hold(Some(Ts(5_000))).await.expect("hold");
        s.set_away(true).await.expect("away");
    }
    let s = Store::open(&path).await.expect("reopen");
    assert_eq!(s.hold().await.expect("hold"), Some(Ts(5_000)));
    assert!(s.away().await.expect("away"));

    s.set_hold(None).await.expect("resume");
    assert_eq!(s.hold().await.expect("hold"), None);
}
